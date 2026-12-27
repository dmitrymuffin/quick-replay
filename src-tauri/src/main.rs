#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod diag;
mod engine;
mod obs;
mod segments;
mod setup;
mod tools;
mod win;

use config::Config;
use engine::{now_ms, Activity, Cmd, Status};
use segments::Segment;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const ACT_REPLAY: u8 = 1;
const ACT_SAVE: u8 = 2;
const ACT_MARK: u8 = 3;

struct AppState {
    cfg: Arc<Mutex<Config>>,
    status: Arc<Mutex<Status>>,
    activity: Arc<Mutex<Activity>>,
    tx: Mutex<mpsc::Sender<Cmd>>,
    probe: segments::ProbeCache,
    /// Метки, поставленные горячей клавишей (миллисекунды Unix).
    marks: Mutex<Vec<i64>>,
    /// Момент, на который окно должно показать повтор.
    pending_replay: Mutex<Option<i64>>,
    hotkeys: Mutex<Vec<(Shortcut, u8)>>,
    hotkey_err: Mutex<Option<String>>,
    /// Результат последней проверки ffmpeg и её время.
    ffmpeg_ok: Mutex<Option<(bool, Instant)>>,
    /// Ход установки OBS и ffmpeg.
    setup: setup::Shared,
}

impl AppState {
    fn send(&self, cmd: Cmd) {
        let _ = self.tx.lock().unwrap().send(cmd);
    }
    fn segments(&self) -> Vec<Segment> {
        let dir = self.cfg.lock().unwrap().cache_dir.clone();
        let recording = self.status.lock().unwrap().recording;
        let known = self.probe.lock().unwrap().len();
        // Сеансы записи нужны, чтобы понять, какие сегменты шли подряд.
        let sessions: Vec<(i64, i64)> = {
            let a = self.activity.lock().unwrap();
            let mut v: Vec<(i64, i64)> = a.sessions.iter().map(|s| (s.0, s.1)).collect();
            if let Some((start, _)) = &a.open_session {
                v.push((*start, now_ms()));
            }
            v
        };
        let list = segments::list(&dir, &self.probe, recording, &sessions);
        // Измеренные длительности сохраняются, чтобы после перезапуска таймлайн строился сразу.
        if self.probe.lock().unwrap().len() != known {
            segments::save_probe_cache(&self.probe, &list);
        }
        list
    }
    /// Название игры, которая писалась в этот момент, для имени файла клипа.
    fn game_at(&self, ms: i64) -> String {
        let a = self.activity.lock().unwrap();
        let open = a.open_session.as_ref().filter(|(start, _)| ms >= *start - 2500).map(|(_, n)| n.clone());
        let name = open
            .or_else(|| a.sessions.iter().rev().find(|s| ms >= s.0 - 2500 && ms <= s.1 + 2500).map(|s| s.2.clone()))
            .unwrap_or_default();
        // В имени файла нельзя использовать часть знаков.
        let clean: String = name.chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c)).collect();
        let clean = clean.trim();
        if clean.is_empty() || clean == "Запись" || clean == "Вручную" {
            "Clip".into()
        } else {
            clean.to_string()
        }
    }
    /// Просит OBS закрыть текущий файл записи и ждёт ответа.
    fn split(&self) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.send(Cmd::Split(tx));
        rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "OBS не ответил".to_string())?
    }
}

fn marks_path() -> std::path::PathBuf {
    config::path().with_file_name("marks.json")
}

fn load_marks() -> Vec<i64> {
    std::fs::read_to_string(marks_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Мониторы для настроек.
#[tauri::command(async)]
fn list_monitors() -> Vec<win::Mon> {
    let mut list = win::monitors();
    // Для проверки окна настроек на машине с одним монитором.
    if std::env::var("QUICK_REPLAY_FAKE_MONITOR").is_ok() {
        list.push(win::Mon { id: r"\\.\DISPLAY9".into(), x: 9999, y: 0, w: 1920, h: 1080, primary: false });
    }
    list
}

/// Ставит метку в выбранный момент или убирает её. Вызывается правой кнопкой по таймлайну.
#[tauri::command(async)]
fn set_mark(app: State<AppState>, ms: i64, add: bool) -> Vec<i64> {
    let mut m = app.marks.lock().unwrap();
    m.retain(|t| *t != ms);
    if add {
        m.push(ms);
        m.sort();
    }
    let _ = std::fs::write(marks_path(), serde_json::to_string(&*m).unwrap_or_default());
    m.clone()
}

#[derive(Serialize)]
struct Marks {
    /// Сеансы записи: начало, конец, название игры.
    sessions: Vec<(i64, i64, String)>,
    /// Смены активного окна игры: момент и заголовок.
    switches: Vec<(i64, String)>,
    inactive: Vec<(i64, i64)>,
    marks: Vec<i64>,
}

#[tauri::command(async)]
fn get_status(app: State<AppState>) -> Status {
    let mut s = app.status.lock().unwrap().clone();
    // Наличие ffmpeg проверяется редко: это запуск двух процессов.
    let mut ff = app.ffmpeg_ok.lock().unwrap();
    let stale = match *ff {
        None => true,
        Some((ok, at)) => !ok && at.elapsed() > Duration::from_secs(20),
    };
    if stale {
        *ff = Some((tools::available(), Instant::now()));
    }
    s.ffmpeg = ff.map(|(ok, _)| ok).unwrap_or(false);
    let fake = std::env::var("QUICK_REPLAY_FAKE_MISSING").unwrap_or_default();
    if !fake.is_empty() && app.setup.lock().unwrap().step != "Готово" {
        s.obs_installed &= !fake.contains("obs");
        s.ffmpeg &= !fake.contains("ffmpeg");
    }
    s
}

/// Проверяет, есть ли новая версия в релизах на GitHub. Возвращает её номер.
#[tauri::command]
async fn check_update(handle: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = handle.updater().map_err(|e| e.to_string())?;
    match updater.check().await {
        Ok(found) => Ok(found.map(|u| u.version.clone())),
        Err(e) => Err(e.to_string()),
    }
}

/// Скачивает и ставит новую версию, затем перезапускает программу.
#[tauri::command]
async fn install_update(handle: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    // Кнопку нажал пользователь: идущую запись останавливаем сами и ждём, пока OBS допишет файл.
    if handle.state::<AppState>().status.lock().unwrap().recording {
        handle.state::<AppState>().send(Cmd::Manual(false, None));
        let asked = Instant::now();
        while handle.state::<AppState>().status.lock().unwrap().recording {
            if asked.elapsed() > Duration::from_secs(20) {
                return Err("не удалось остановить запись, попробуй ещё раз".into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let updater = handle.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("новых версий нет".into());
    };
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    handle.restart()
}

#[tauri::command(async)]
fn get_config(app: State<AppState>) -> Config {
    app.cfg.lock().unwrap().clone()
}

#[tauri::command]
fn set_config(handle: AppHandle, app: State<AppState>, cfg: Config) -> Result<Config, String> {
    let mut cfg = config::normalize(cfg);
    // Эти поля заполняет движок. Окно могло открыть настройки до того, как они изменились,
    // поэтому при сохранении берём их из текущих настроек, а не из присланных.
    {
        let cur = app.cfg.lock().unwrap();
        cfg.verified_encoder = cur.verified_encoder.clone();
        cfg.overloaded = cur.overloaded.clone();
        cfg.overloaded_since_ms = cur.overloaded_since_ms;
    }
    config::save(&cfg).map_err(|e| e.to_string())?;
    *app.cfg.lock().unwrap() = cfg.clone();
    app.send(Cmd::Reload);
    apply_hotkeys(&handle);
    apply_autostart(cfg.autostart);
    Ok(cfg)
}

#[tauri::command(async)]
fn list_segments(app: State<AppState>) -> Vec<Segment> {
    app.segments()
}

/// Закрывает текущий файл записи, чтобы последние секунды появились на таймлайне.
#[tauri::command(async)]
fn split_now(app: State<AppState>) -> Result<(), String> {
    app.split()
}

#[tauri::command]
fn set_manual(app: State<AppState>, on: bool, x: Option<i32>, y: Option<i32>) {
    app.send(Cmd::Manual(on, x.zip(y)));
}

#[tauri::command(async)]
fn export_clip(app: State<AppState>, start_ms: i64, end_ms: i64, max_mb: Option<f64>) -> Result<String, String> {
    let clips = app.cfg.lock().unwrap().clips_dir.clone();
    // Для сжатия готового файла берётся самый быстрый из рабочих кодировщиков. Пометка о
    // перегрузке здесь не учитывается: она про запись в реальном времени рядом с игрой.
    let encoders: Vec<String> = tools::usable_encoders().into_iter().map(String::from).collect();
    // max_mb задан — клип сжимается под этот размер, иначе копируется как есть.
    let compress = max_mb.filter(|m| *m > 0.0).map(|max_mb| segments::Compress { max_mb, encoders: encoders.clone() });
    let name = app.game_at(start_ms);
    segments::export(&app.segments(), start_ms, end_ms, &clips, compress, &name).map_err(|e| e.to_string())
}

/// Сохранённые клипы для списка в окне.
#[tauri::command(async)]
fn list_clips(app: State<AppState>) -> Vec<segments::Clip> {
    let dir = app.cfg.lock().unwrap().clips_dir.clone();
    segments::clips(&dir, &app.probe)
}

/// Путь должен вести к клипу в папке клипов: окно не может открыть или удалить что-то ещё.
fn clip_path(app: &AppState, path: &str) -> Result<std::path::PathBuf, String> {
    let dir = std::path::PathBuf::from(app.cfg.lock().unwrap().clips_dir.clone());
    let p = std::path::PathBuf::from(path);
    let inside = p.parent().map(|d| d == dir).unwrap_or(false);
    if inside && p.extension().and_then(|x| x.to_str()) == Some("mp4") && p.is_file() {
        Ok(p)
    } else {
        Err("это не клип из папки клипов".into())
    }
}

/// Открывает клип в проигрывателе по умолчанию.
#[tauri::command(async)]
fn open_clip(app: State<AppState>, path: String) -> Result<(), String> {
    let p = clip_path(&app, &path)?;
    std::process::Command::new("cmd").args(["/c", "start", ""]).arg(p).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Отправляет клип в корзину Windows.
#[tauri::command(async)]
fn delete_clip(app: State<AppState>, path: String) -> Result<(), String> {
    let p = clip_path(&app, &path)?;
    if win::recycle(&p.to_string_lossy()) {
        Ok(())
    } else {
        Err("не удалось отправить клип в корзину".into())
    }
}

/// Неигровые отрезки записи и метки для таймлайна.
#[tauri::command(async)]
fn get_marks(app: State<AppState>) -> Marks {
    let a = app.activity.lock().unwrap();
    let mut inactive = a.inactive.clone();
    if let Some(start) = a.open {
        inactive.push((start, now_ms()));
    }
    let mut sessions = a.sessions.clone();
    if let Some((start, name)) = &a.open_session {
        sessions.push((*start, now_ms(), name.clone()));
    }
    Marks { sessions, switches: a.switches.clone(), inactive, marks: app.marks.lock().unwrap().clone() }
}

/// Отдаёт окну момент повтора, запрошенный горячей клавишей.
#[tauri::command(async)]
fn take_replay(app: State<AppState>) -> Option<i64> {
    app.pending_replay.lock().unwrap().take()
}

/// Ход подготовки для окна.
#[tauri::command(async)]
fn setup_status(app: State<AppState>) -> setup::Progress {
    app.setup.lock().unwrap().clone()
}

/// Ставит то, чего не хватает: OBS Studio и ffmpeg. Работает в фоне, окно следит за ходом
/// через setup_status. Повторный вызов во время работы ничего не делает.
#[tauri::command(async)]
fn setup_run(app: State<AppState>) {
    {
        let mut p = app.setup.lock().unwrap();
        if p.running {
            return;
        }
        *p = setup::Progress { running: true, step: "Начинаю".into(), ..Default::default() };
    }
    // Проверка окна программы: QUICK_REPLAY_FAKE_MISSING=obs,ffmpeg считает их отсутствующими,
    // при этом установщик OBS только скачивается и проверяется, но не запускается.
    let fake = std::env::var("QUICK_REPLAY_FAKE_MISSING").unwrap_or_default();
    let obs_dir = app.cfg.lock().unwrap().obs_dir.clone();
    let mut result: Result<(), anyhow::Error> = Ok(());
    if fake.contains("obs") {
        result = setup::download_obs(&app.setup).map(|f| {
            let _ = std::fs::remove_file(f);
        });
    } else if obs::usable_dir(&obs_dir).0.is_none() {
        result = setup::install_obs(&app.setup);
    }
    if result.is_ok() && (fake.contains("ffmpeg") || !tools::available()) {
        result = setup::install_ffmpeg(&app.setup);
    }
    *app.ffmpeg_ok.lock().unwrap() = None;
    app.send(Cmd::Reload);
    let mut p = app.setup.lock().unwrap();
    p.running = false;
    match result {
        Ok(()) => {
            p.step = "Готово".into();
            tools::log("подготовка: OBS и ffmpeg на месте");
        }
        Err(e) => {
            tools::log(&format!("подготовка не удалась: {e}"));
            p.error = Some(e.to_string());
        }
    }
}

/// Обычное окно выбора папки. Возвращает выбранный путь или ничего, если окно закрыли.
#[tauri::command(async)]
fn pick_folder(start: String) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();
    if std::path::Path::new(&start).is_dir() {
        dialog = dialog.set_directory(&start);
    }
    dialog.pick_folder().map(|p| p.to_string_lossy().into_owned())
}

/// Клавиши, которые не удалось занять: их уже держит другая программа. Для окна настроек.
#[tauri::command]
fn hotkey_problems(app: State<AppState>) -> Vec<String> {
    let e = app.hotkey_err.lock().unwrap().clone().unwrap_or_default();
    e.split('\n').filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Настройки открыты: глобальные клавиши отключены, повторная регистрация ждёт.
static HOTKEYS_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Отключает глобальные клавиши на время, пока открыты настройки, и включает обратно.
#[tauri::command]
fn pause_hotkeys(handle: AppHandle, on: bool) {
    HOTKEYS_PAUSED.store(on, std::sync::atomic::Ordering::Relaxed);
    if on {
        let _ = handle.global_shortcut().unregister_all();
    } else {
        apply_hotkeys(&handle);
    }
}

/// Запущенные программы для выбора игры в настройках: имя файла и заголовок окна.
#[tauri::command(async)]
fn list_programs() -> Vec<(String, String)> {
    const SKIP: [&str; 9] = [
        "explorer.exe", "obs64.exe", "applicationframehost.exe", "textinputhost.exe",
        "systemsettings.exe", "shellexperiencehost.exe", "searchhost.exe",
        "startmenuexperiencehost.exe", "lockapp.exe",
    ];
    let mut list: Vec<(String, String)> =
        win::open_programs().into_iter().filter(|(exe, _)| !SKIP.contains(&exe.as_str())).collect();
    list.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    list
}

/// Можно ли писать в папку. Для окна первого запуска.
#[tauri::command(async)]
fn folder_ok(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("папка не выбрана".into());
    }
    tools::can_write(path.trim()).map_err(|e| format!("сюда нельзя писать: {} ({e})", path.trim()))
}

/// Проверка по пунктам для окна настроек.
#[tauri::command(async)]
fn diagnose(app: State<AppState>) -> Vec<diag::Check> {
    let cfg = app.cfg.lock().unwrap().clone();
    let busy = hotkey_problems(app.clone());
    diag::checks(&cfg, Some(&get_status(app)), &busy)
}

/// Забывает прошлые неудачи и делает пробную запись заново.
#[tauri::command]
fn recheck(app: State<AppState>) {
    app.send(Cmd::Recheck);
}

/// Собирает отчёт для того, кто помогает разобраться, и показывает файл в проводнике.
#[tauri::command(async)]
fn make_report(app: State<AppState>) -> Result<(), String> {
    let cfg = app.cfg.lock().unwrap().clone();
    let busy = hotkey_problems(app.clone());
    let text = diag::report(&cfg, Some(&get_status(app)), &busy);
    let path = diag::report_path();
    // С меткой UTF-8 русский текст правильно открывается в любом редакторе.
    std::fs::write(&path, format!("\u{feff}{text}")).map_err(|e| e.to_string())?;
    reveal(path.to_string_lossy().into_owned());
    Ok(())
}

/// Ошибка в окне программы: попадает в общий журнал.
#[tauri::command(async)]
fn ui_error(text: String) {
    tools::log(&format!("ошибка окна: {}", text.chars().take(400).collect::<String>()));
}

#[tauri::command(async)]
fn reveal(path: String) {
    let p = std::path::Path::new(&path);
    let mut cmd = std::process::Command::new("explorer");
    if p.is_dir() {
        cmd.arg(p);
    } else {
        cmd.arg("/select,").arg(p);
    }
    let _ = cmd.spawn();
}

// ---------- окно ----------

fn create_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let conf = app.config().app.windows.first()?;
    tauri::WebviewWindowBuilder::from_config(app, conf)
        .ok()?
        .visible(false)
        .focused(false)
        .build()
        .ok()
}

/// Переносит окно на монитор, где нет игры, если такой монитор есть.
fn place_on_other_monitor(w: &tauri::WebviewWindow) {
    let Some(fg) = win::foreground() else { return };
    let Ok(Some(cur)) = w.current_monitor() else { return };
    if (cur.position().x, cur.position().y) != fg.mon {
        return;
    }
    let Ok(mons) = w.available_monitors() else { return };
    let Some(m) = mons.iter().find(|m| (m.position().x, m.position().y) != fg.mon) else { return };
    let _ = w.unmaximize();
    let size = w.outer_size().unwrap_or(PhysicalSize::new(1320, 860));
    let nw = size.width.min(m.size().width.saturating_sub(40));
    let nh = size.height.min(m.size().height.saturating_sub(80));
    let _ = w.set_size(PhysicalSize::new(nw, nh));
    let _ = w.set_position(PhysicalPosition::new(m.position().x + 20, m.position().y + 20));
}

/// Показывает окно. Если оно выгружено из памяти, создаёт заново.
/// Работает из отдельного потока: создание окна из обработчика событий на Windows зависает.
fn show_main(app: &AppHandle, activate: bool, other_monitor: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        let w = match app.get_webview_window("main") {
            Some(w) => w,
            None => match create_window(&app) {
                Some(w) => w,
                None => return,
            },
        };
        if other_monitor {
            place_on_other_monitor(&w);
        }
        let was_visible = w.is_visible().unwrap_or(true);
        if activate {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        } else if let Ok(h) = w.hwnd() {
            win::show_no_activate(h.0 as isize);
        }
        // Окно было скрыто и появилось: страница покажет последний момент игры.
        if !was_visible {
            let _ = app.emit("opened", ());
        }
    });
}

/// Держит окно прогретым на время записи и выгружает его после двух минут простоя.
fn window_keeper(app: AppHandle) {
    let mut hidden_idle = 0u32;
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let st = app.state::<AppState>();
        let warm = st.cfg.lock().unwrap().warm_window;
        let recording = st.status.lock().unwrap().recording;
        match app.get_webview_window("main") {
            None => {
                if warm && recording {
                    let _ = create_window(&app);
                }
                hidden_idle = 0;
            }
            Some(w) => {
                if !recording && !w.is_visible().unwrap_or(true) {
                    hidden_idle += 3;
                    if hidden_idle >= 120 {
                        let _ = w.destroy();
                        hidden_idle = 0;
                    }
                } else {
                    hidden_idle = 0;
                }
            }
        }
    }
}

// ---------- горячие клавиши ----------

/// Включает или выключает запуск вместе с Windows (запись в разделе Run текущего пользователя).
/// Сборка из папки разработки в автозапуск не прописывается.
fn apply_autostart(on: bool) {
    use std::os::windows::process::CommandExt;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.to_string_lossy().into_owned();
    if exe.to_lowercase().contains(r"\target\") {
        return;
    }
    let mut cmd = std::process::Command::new("reg");
    if on {
        cmd.args(["add", KEY, "/v", "QuickReplay", "/t", "REG_SZ", "/f", "/d"]).arg(format!("\"{exe}\" --tray"));
    } else {
        cmd.args(["delete", KEY, "/v", "QuickReplay", "/f"]);
    }
    let _ = cmd.creation_flags(0x0800_0000).output();
}

fn apply_hotkeys(app: &AppHandle) {
    register_hotkeys(app, 3);
}

/// Занимает глобальные клавиши. Клавиша бывает занята недолго, например прошлой копией
/// программы сразу после обновления, поэтому неудача повторяется ещё несколько раз.
fn register_hotkeys(app: &AppHandle, retries: u32) {
    let st = app.state::<AppState>();
    let c = st.cfg.lock().unwrap().clone();
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let mut map = vec![];
    let mut errs = vec![];
    for (text, act) in [(&c.hotkey_replay, ACT_REPLAY), (&c.hotkey_save, ACT_SAVE), (&c.hotkey_mark, ACT_MARK)] {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match text.parse::<Shortcut>() {
            Ok(sc) => match gs.register(sc) {
                Ok(()) => map.push((sc, act)),
                Err(_) => errs.push(text.to_string()),
            },
            Err(_) => errs.push(text.to_string()),
        }
    }
    *st.hotkeys.lock().unwrap() = map;
    if !errs.is_empty() {
        tools::log(&format!("клавиши заняты другой программой: {}", errs.join(", ")));
        if retries > 0 {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                if !HOTKEYS_PAUSED.load(std::sync::atomic::Ordering::Relaxed) {
                    register_hotkeys(&app, retries - 1);
                }
            });
        }
    }
    *st.hotkey_err.lock().unwrap() = if errs.is_empty() { None } else { Some(errs.join("\n")) };
}

fn run_hotkey(app: AppHandle, act: u8) {
    let st = app.state::<AppState>();
    let now = now_ms();
    let recording = st.status.lock().unwrap().recording;
    let c = st.cfg.lock().unwrap().clone();
    match act {
        ACT_REPLAY => {
            if recording {
                let _ = st.split();
            }
            *st.pending_replay.lock().unwrap() = Some(now);
            show_main(&app, !c.replay_no_focus, c.replay_other_monitor);
            let _ = app.emit("replay", now);
        }
        ACT_SAVE => {
            if recording {
                let _ = st.split();
            }
            // Ждём, пока закрытый файл появится в списке готовых.
            let t0 = Instant::now();
            let segs = loop {
                let segs = st.segments();
                let fresh = segs
                    .last()
                    .map(|s| s.start_ms + (s.dur * 1000.0) as i64 >= now - 700)
                    .unwrap_or(false);
                if fresh || !recording || t0.elapsed() > Duration::from_secs(5) {
                    break segs;
                }
                std::thread::sleep(Duration::from_millis(150));
            };
            let from = now - (c.save_last_s * 1000.0) as i64;
            let name = st.game_at(now - 1000);
            win::beep(segments::export(&segs, from, now, &c.clips_dir, None, &name).is_ok());
        }
        ACT_MARK => {
            let mut m = st.marks.lock().unwrap();
            m.push(now);
            let oldest = now - 7 * 24 * 3_600_000;
            m.retain(|t| *t >= oldest);
            let _ = std::fs::write(marks_path(), serde_json::to_string(&*m).unwrap_or_default());
            win::beep(true);
        }
        _ => {}
    }
}

fn main() {
    // Вырезка клипа из командной строки: quick-replay --export <начало_мс> <конец_мс>
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--export") {
        let c = config::load();
        let segs = segments::list(&c.cache_dir, &Mutex::new(HashMap::new()), false, &[]);
        let num = |i: usize| args.get(i).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        match segments::export(&segs, num(2), num(3), &c.clips_dir, None, "Clip") {
            Ok(p) => println!("{p}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Диагностика окружения: quick-replay --diag
    if args.get(1).map(String::as_str) == Some("--diag") {
        let c = config::load();
        tools::set_obs_dir(obs::usable_dir(&c.obs_dir).0);
        println!("{}", diag::report(&c, None, &[]));
        return;
    }

    // Любой внутренний сбой оставляет след в журнале.
    std::panic::set_hook(Box::new(|info| tools::log(&format!("ВНУТРЕННИЙ СБОЙ: {info}"))));

    let cfg = Arc::new(Mutex::new(config::load()));
    let status = Arc::new(Mutex::new(Status::default()));
    let activity = Arc::new(Mutex::new(Activity::default()));
    let (tx, rx) = mpsc::channel();
    // Движок запускается из setup: туда доходит только первый экземпляр программы.
    // Повторный запуск завершается раньше и не поднимает второй движок рядом с первым.
    let engine_parts = (cfg.clone(), status.clone(), activity.clone(), rx);

    tauri::Builder::default()
        // Повторный запуск не создаёт второй экземпляр, а открывает окно уже работающего.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app, true, false)))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            cfg,
            status,
            activity,
            tx: Mutex::new(tx),
            probe: Mutex::new(segments::load_probe_cache()),
            marks: Mutex::new(load_marks()),
            pending_replay: Mutex::new(None),
            hotkeys: Mutex::new(vec![]),
            hotkey_err: Mutex::new(None),
            ffmpeg_ok: Mutex::new(None),
            setup: Arc::new(Mutex::new(setup::Progress::default())),
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_config,
            set_config,
            list_segments,
            split_now,
            set_manual,
            export_clip,
            get_marks,
            take_replay,
            setup_status,
            setup_run,
            pick_folder,
            list_programs,
            diagnose,
            folder_ok,
            recheck,
            make_report,
            ui_error,
            list_clips,
            set_mark,
            list_monitors,
            open_clip,
            delete_clip,
            pause_hotkeys,
            hotkey_problems,
            check_update,
            install_update,
            reveal
        ])
        .setup(|app| {
            // Меню в трее на языке интерфейса. Смена языка в настройках доходит сюда после перезапуска.
            let lang = config::load().lang;
            let ru = lang == "ru" || (lang != "en" && win::system_russian());
            let (open, exit) = if ru { ("Открыть", "Выход") } else { ("Open", "Quit") };
            let show = MenuItem::with_id(app, "show", open, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", exit, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Quick Replay for OBS")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "show" => show_main(app, true, false),
                    "quit" => {
                        let (tx, rx) = mpsc::channel();
                        app.state::<AppState>().send(Cmd::Quit(tx));
                        let _ = rx.recv_timeout(Duration::from_secs(5));
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        show_main(tray.app_handle(), true, false);
                    }
                })
                .build(app)?;

            app.handle().plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(|app, shortcut, event| {
                        if event.state() != ShortcutState::Pressed {
                            return;
                        }
                        let act = app
                            .state::<AppState>()
                            .hotkeys
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|(s, _)| s == shortcut)
                            .map(|(_, a)| *a);
                        if let Some(act) = act {
                            let app = app.clone();
                            std::thread::spawn(move || run_hotkey(app, act));
                        }
                    })
                    .build(),
            )?;
            apply_hotkeys(app.handle());
            apply_autostart(app.state::<AppState>().cfg.lock().unwrap().autostart);

            let (e_cfg, e_status, e_activity, e_rx) = engine_parts;
            std::thread::spawn(move || {
                let st = e_status.clone();
                let run = std::panic::AssertUnwindSafe(|| engine::run(e_cfg, e_status, e_activity, e_rx));
                if std::panic::catch_unwind(run).is_err() {
                    let mut s = st.lock().unwrap_or_else(|p| p.into_inner());
                    s.recording = false;
                    s.error = Some("внутренний сбой, записи нет: закрой программу через трей и запусти снова".into());
                    s.problem = s.error.clone();
                }
            });

            let handle = app.handle().clone();
            std::thread::spawn(move || window_keeper(handle));

            // С ключом --tray приложение стартует без окна, только значок в трее.
            if !std::env::args().any(|a| a == "--tray") {
                show_main(app.handle(), true, false);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Пока идёт запись, закрытое окно остаётся в памяти, чтобы повтор открывался мгновенно.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let st = window.state::<AppState>();
                // Этот обработчик работает в главном потоке окна и не должен ничего ждать:
                // если блокировка занята, окно просто закрывается.
                let warm = st.cfg.try_lock().map(|c| c.warm_window).unwrap_or(false);
                let recording = st.status.try_lock().map(|s| s.recording).unwrap_or(false);
                if warm && recording {
                    let _ = window.hide();
                    // Скрытое окно останавливает воспроизведение и опросы.
                    let _ = window.emit("window-hidden", ());
                    api.prevent_close();
                }
            }
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            let log = config::path().with_file_name("log.txt");
            tools::log(&format!("программа не запустилась: {e}"));
            win::error_box(&format!("Программа не запустилась: {e}\n\nЖурнал: {}", log.display()));
            std::process::exit(1);
        })
        .run(|_app, event| {
            // Закрытие окна выгружает интерфейс, а слежение и запись продолжаются в трее.
            if let RunEvent::ExitRequested { api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
