//! Фоновый цикл: следит за активным окном и по правилам включает и выключает запись в OBS.

use crate::config::{Config, Preset};
use crate::obs::{self, Obs};
use crate::segments;
use crate::win::{self, Fg};
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::json;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const NO_WINDOW: u32 = 0x0800_0000;
/// Сколько раз подряд пробовать пробную запись.
pub const VERIFY_LIMIT: u32 = 8;

pub enum Cmd {
    Split(mpsc::Sender<Result<(), String>>),
    /// Запись экрана по кнопке: включить или выключить и левый верхний угол выбранного монитора.
    Manual(bool, Option<(i32, i32)>),
    Reload,
    /// Забыть прошлые неудачи и сделать пробную запись заново.
    Recheck,
    Quit(mpsc::Sender<()>),
}

/// Отрезки записи, когда игра не была на переднем плане (миллисекунды Unix).
#[derive(Default)]
pub struct Activity {
    /// Сеансы записи: начало, конец и название пресета (игры).
    pub sessions: Vec<(i64, i64, String)>,
    /// Текущий сеанс записи: начало и название.
    pub open_session: Option<(i64, String)>,
    /// Смены активного окна игры во время записи: момент и заголовок окна.
    pub switches: Vec<(i64, String)>,
    pub inactive: Vec<(i64, i64)>,
    /// Начало текущего незакрытого отрезка.
    pub open: Option<i64>,
}

fn switches_path() -> std::path::PathBuf {
    crate::config::path().with_file_name("switches.json")
}

fn load_switches() -> Vec<(i64, String)> {
    std::fs::read_to_string(switches_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn sessions_path() -> std::path::PathBuf {
    crate::config::path().with_file_name("sessions.json")
}

/// Сеансы записи из файла. Если файла ещё нет, они восстанавливаются по журналу событий.
fn load_sessions() -> Vec<(i64, i64, String)> {
    if let Ok(text) = std::fs::read_to_string(sessions_path()) {
        return serde_json::from_str(&text).unwrap_or_default();
    }
    use chrono::TimeZone;
    let Ok(log) = std::fs::read_to_string(crate::config::path().with_file_name("log.txt")) else {
        return vec![];
    };
    let mut out = vec![];
    let mut open: Option<(i64, String)> = None;
    for line in log.lines() {
        let (Some(stamp), Some(msg)) = (line.get(..23), line.get(24..)) else { continue };
        let Ok(t) = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S%.3f") else { continue };
        let Some(ms) = chrono::Local.from_local_datetime(&t).earliest().map(|d| d.timestamp_millis()) else {
            continue;
        };
        let started = msg.strip_prefix("запись начата: ").map(|r| r.split(", кодировщик").next().unwrap_or(r).to_string());
        let ended = msg.starts_with("запись остановлена")
            || msg.starts_with("остановка записи запрошена")
            || msg.starts_with("OBS не отвечает");
        if started.is_some() || ended {
            if let Some((s, name)) = open.take() {
                if name != "Проверка" && ms - s > 1500 {
                    out.push((s, ms, name));
                }
            }
        }
        if let Some(name) = started {
            open = Some((ms, name));
        }
    }
    out
}

pub fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

#[derive(Clone, Serialize, Default)]
pub struct Status {
    /// Последний момент записи, когда игра была на переднем плане.
    pub last_game_ms: Option<i64>,
    pub recording: bool,
    pub manual: bool,
    pub preset: Option<String>,
    pub fg_exe: String,
    pub obs: bool,
    /// Найден ли установленный OBS Studio.
    pub obs_installed: bool,
    /// OBS найден, но слишком старый: его версия.
    pub obs_old: Option<u32>,
    /// Доступны ли ffmpeg и ffprobe (заполняется при выдаче статуса окну).
    pub ffmpeg: bool,
    /// Кодировщик, который будет использован для записи.
    pub encoder: String,
    pub error: Option<String>,
    /// Из-за чего запись не получилась в последний раз. Держится до первой удачной.
    pub problem: Option<String>,
    pub verify_tries: u32,
    /// Запись по кнопке запрошена, OBS ещё запускается.
    pub starting: bool,
}

#[derive(Clone, PartialEq, Debug)]
enum Target {
    Display(i32, i32),
    Fixed(usize),
    Game(isize, String),
}

fn target_for(p: &Preset, fg: &Fg) -> Target {
    if p.source == "game" {
        Target::Game(fg.hwnd, obs::window_string(&fg.title, &fg.class, &fg.exe))
    } else if p.monitor == "fixed" {
        Target::Fixed(p.fixed_monitor)
    } else {
        Target::Display(fg.mon.0, fg.mon.1)
    }
}

fn apply_target(o: &mut Obs, t: &Target) -> Result<()> {
    match t {
        Target::Display(x, y) => obs::show_display(o, Some((*x, *y)), 0),
        Target::Fixed(i) => obs::show_display(o, None, *i),
        Target::Game(_, w) => obs::show_game(o, w),
    }
}

struct Engine {
    activity: Arc<Mutex<Activity>>,
    last_game_ms: Option<i64>,
    /// Папка установки OBS, None — не найден.
    obs_dir: Option<std::path::PathBuf>,
    /// Версия найденного, но слишком старого OBS.
    obs_old: Option<u32>,
    /// Кодировщик, под который настроен OBS: "nvenc", "amf", "qsv" или "x264".
    encoder: &'static str,
    /// OBS запущен этой программой (в трее), а не пользователем.
    we_launched: bool,
    /// Копия настроек на текущий проход цикла: нужна при запуске OBS.
    cfg_snapshot: Config,
    encoder_pref: String,
    /// Время запуска движка и учёт попыток пробной записи.
    started: Instant,
    verify_tries: u32,
    verify_after: Option<Instant>,
    /// С какого момента наш OBS висит на диалоге и когда это проверялось.
    stuck_since: Option<Instant>,
    last_stuck_check: Option<Instant>,
    /// Остановка записи запрошена, OBS ещё дописывает файл.
    stopping: Option<Instant>,
    last_poll: Option<Instant>,
    last_reconcile: Option<Instant>,
    /// Счётчики кадров OBS с прошлого замера: (выброшено, всего).
    stats: Option<(u64, u64)>,
    last_stats: Option<Instant>,
    overload_hits: u8,
    last_scan: Option<Instant>,
    obs: Option<Obs>,
    setup_ok: bool,
    setup_fail: Option<(Instant, String)>,
    last_connect: Option<Instant>,
    last_launch: Option<Instant>,
    recording: bool,
    manual: bool,
    /// После ручной остановки автозапуск ждёт, пока игра уйдёт с переднего плана.
    hold: bool,
    preset: Option<String>,
    target: Option<Target>,
    cand: Option<(Target, Instant)>,
    active_since: Option<Instant>,
    inactive_since: Option<Instant>,
    retry_at: Option<Instant>,
    /// Сколько раз подряд OBS принял команду старта, но запись не началась.
    start_fails: u32,
    /// Битрейт, с которым OBS настроен сейчас. У игры он может быть свой.
    applied_bitrate: u32,
    /// До какого момента новых попыток записи не делать и почему.
    blocked: Option<(Instant, String)>,
    /// Последняя причина неудачи. true — не удался сам старт записи, false — подготовка OBS.
    problem: Option<(bool, String)>,
    connect_err: String,
    /// Когда в последний раз прятали открепленные панели OBS.
    last_panel_hide: Option<Instant>,
    /// Другая игра из списка вышла на передний план на том же мониторе: название и с какого момента.
    game_cand: Option<(String, Instant)>,
    /// Заголовок окна игры, которое было активным в прошлый раз.
    last_title: String,
    manual_pending: Option<Instant>,
    /// Монитор, выбранный для записи по кнопке.
    manual_mon: Option<(i32, i32)>,
    idle_since: Option<Instant>,
    last_evict: Option<Instant>,
    error: Option<String>,
}

pub fn obs_running() -> bool {
    Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq obs64.exe", "/NH"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("obs64.exe"))
        .unwrap_or(false)
}

impl Engine {
    /// Подключается к OBS. Если он не запущен и launch = true, запускает его свёрнутым в трей.
    fn ensure_obs(&mut self, launch: bool) -> Result<()> {
        if self.obs.as_ref().map(|o| o.broken).unwrap_or(false) {
            self.obs = None;
            self.setup_ok = false;
            self.we_launched = false;
        }
        if self.obs.is_some() {
            return Ok(());
        }
        let now = Instant::now();
        if let Some(t) = self.last_connect {
            if now - t < Duration::from_secs(1) {
                return Err(anyhow!("{}", self.connect_err));
            }
        }
        self.last_connect = Some(now);
        match Obs::connect() {
            Ok(mut o) => {
                // Запись могла остаться от прошлого запуска приложения. Запись, которую
                // пользователь ведёт сам в своём профиле, своей не считаем и не трогаем.
                self.recording = obs::is_ours(&mut o) && o.recording().unwrap_or(false);
                if self.recording && self.preset.is_none() {
                    self.preset = Some("Запись".into());
                }
                self.obs = Some(o);
                Ok(())
            }
            Err(e) => {
                let Some(dir) = self.obs_dir.clone() else {
                    return Err(anyhow!("OBS Studio не установлен"));
                };
                let running = obs_running();
                if running && !obs::websocket_enabled() {
                    return Err(anyhow!(
                        "в OBS выключен websocket: закройте OBS, приложение включит его само"
                    ));
                }
                let may_launch = self.last_launch.map(|t| now - t > Duration::from_secs(45)).unwrap_or(true);
                if launch && may_launch && !running {
                    self.last_launch = Some(now);
                    // OBS не запущен: метки сеанса остались от выгрузки, а его настройки
                    // можно править, не боясь, что он их перезапишет.
                    obs::clear_sentinel();
                    obs::suppress_first_run();
                    let _ = obs::enable_websocket();
                    obs::patch_profile_encoder(crate::tools::choose_encoder(&self.cfg_snapshot), &self.cfg_snapshot);
                    let bin = dir.join("bin").join("64bit");
                    let run = Command::new(bin.join("obs64.exe")).current_dir(&bin).args(["--minimize-to-tray"]).spawn();
                    if let Err(x) = run {
                        self.connect_err = format!("не удалось запустить OBS: {x}");
                        self.problem = Some((false, self.connect_err.clone()));
                        return Err(anyhow!("{}", self.connect_err));
                    }
                    self.we_launched = true;
                    crate::tools::log("OBS запущен в трее");
                }
                // Первые полминуты после запуска OBS ещё загружается: это не ошибка.
                let since = self.last_launch.map(|t| t.elapsed().as_secs()).unwrap_or(u64::MAX);
                if self.we_launched && since < 30 {
                    self.connect_err = "OBS запускается".into();
                } else {
                    self.connect_err = format!("нет связи с OBS: {e}");
                    if running {
                        self.problem = Some((false, "OBS запущен, но не отвечает".into()));
                    }
                }
                Err(anyhow!("{}", self.connect_err))
            }
        }
    }

    /// Можно ли сейчас сделать пробную запись, никому не мешая: игра не на экране,
    /// запись не идёт, пользователь не работает в OBS, попытки не исчерпаны.
    fn should_verify(&self) -> bool {
        !self.recording
            && self.stopping.is_none()
            && self.obs_dir.is_some()
            && self.active_since.is_none()
            && self.manual_pending.is_none()
            && self.verify_tries < VERIFY_LIMIT
            && self.blocked.as_ref().map(|(t, _)| Instant::now() >= *t).unwrap_or(true)
            && self.started.elapsed() > Duration::from_secs(4)
            && self.verify_after.map(|t| Instant::now() >= t).unwrap_or(true)
            && !win::has_visible_window("obs64.exe")
    }

    /// Секундная пробная запись выбранным кодировщиком. Файл пробы сразу удаляется.
    /// Если кодировщик не завёлся, start() исключает его, и следующая попытка берёт другой.
    fn verify(&mut self, c: &Config) -> bool {
        self.verify_tries += 1;
        self.verify_after = Some(Instant::now() + Duration::from_secs(4));
        let began = std::time::SystemTime::now();
        let fg = win::foreground().unwrap_or_default();
        if let Err(e) = self.start(c, "Проверка", &Target::Display(fg.mon.0, fg.mon.1)) {
            crate::tools::log(&format!("проверка кодировщика {}: попытка {} не удалась: {e}", self.encoder, self.verify_tries));
            return false;
        }
        std::thread::sleep(Duration::from_millis(1200));
        self.stop();
        std::thread::sleep(Duration::from_millis(600));
        if let Ok(rd) = std::fs::read_dir(&c.cache_dir) {
            for f in rd.flatten() {
                let fresh = f.metadata().and_then(|m| m.created()).map(|t| t >= began).unwrap_or(false);
                if fresh && f.path().extension().and_then(|x| x.to_str()) == Some("mp4") {
                    let _ = std::fs::remove_file(f.path());
                }
            }
        }
        true
    }

    /// Принудительно завершает OBS, запущенный этой программой, и убирает метки сбоя.
    fn kill_our_obs(&mut self, reason: &str) {
        crate::tools::log(&format!("перезапуск OBS: {reason} (кодировщик {})", self.encoder));
        obs::log_tail(12);
        self.obs = None;
        self.setup_ok = false;
        self.setup_fail = None;
        self.we_launched = false;
        self.last_launch = None;
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "obs64.exe"])
            .creation_flags(NO_WINDOW)
            .output();
        std::thread::sleep(Duration::from_millis(1500));
        obs::clear_sentinel();
    }

    fn ensure_setup(&mut self, c: &Config, launch: bool) -> Result<()> {
        self.ensure_obs(launch)?;
        // У следующей игры другое качество: OBS нужно настроить заново.
        if self.setup_ok && !self.recording && self.applied_bitrate != c.bitrate_kbps {
            self.setup_ok = false;
        }
        if !self.setup_ok {
            // Неудачную настройку не повторяем чаще раза в 4 секунды.
            let now = Instant::now();
            if let Some((t, msg)) = &self.setup_fail {
                if now - *t < Duration::from_secs(4) {
                    return Err(anyhow!("{msg}"));
                }
            }
            self.encoder = crate::tools::choose_encoder(c);
            match obs::setup(self.obs.as_mut().unwrap(), c, self.encoder) {
                Ok(()) => {
                    self.setup_ok = true;
                    self.setup_fail = None;
                    if matches!(self.problem, Some((false, _))) {
                        self.problem = None;
                    }
                    self.applied_bitrate = c.bitrate_kbps;
                    crate::tools::log(&format!("OBS настроен: кодировщик {}, {} кбит/с", self.encoder, c.bitrate_kbps));
                }
                Err(e) if self.we_launched && self.obs.as_ref().map(|o| o.broken).unwrap_or(false) => {
                    // OBS перестал отвечать посреди настройки: обычно это модальный диалог
                    // о кодировщике, которого нет. Исключаем кодировщик и перезапускаем OBS.
                    let failed = self.encoder;
                    crate::tools::mark_encoder_failed(failed);
                    self.problem = Some((false, "OBS перестал отвечать во время настройки".into()));
                    self.kill_our_obs("OBS перестал отвечать во время настройки");
                    obs::patch_profile_encoder(crate::tools::choose_encoder(c), c);
                    return Err(anyhow!("кодировщик {failed} не запустился ({e}), пробую следующий"));
                }
                Err(e) => {
                    self.setup_fail = Some((now, e.to_string()));
                    self.problem = Some((false, e.to_string()));
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn start(&mut self, c: &Config, name: &str, t: &Target) -> Result<()> {
        // После отказа, который сам не пройдёт, следующая попытка делается не сразу.
        if let Some((until, why)) = &self.blocked {
            if Instant::now() < *until {
                return Err(anyhow!("{why}"));
            }
            self.blocked = None;
        }
        // Прошлая запись ещё дописывается: новую начинать рано.
        if self.stopping.is_some() {
            self.last_poll = None;
            if self.poll_stopping() {
                return Err(anyhow!("OBS ещё дописывает прошлую запись"));
            }
        }
        self.ensure_setup(c, true)?;
        let o = self.obs.as_mut().unwrap();
        apply_target(o, t)?;
        // Источнику захвата нужно мгновение, чтобы выдать первый кадр.
        std::thread::sleep(Duration::from_millis(300));
        if let Err(e) = o.call("StartRecord", json!({})) {
            let _ = obs::idle(o);
            return Err(e);
        }
        // OBS подтверждает команду сразу, а сама запись начинается чуть позже. Под нагрузкой
        // это занимает секунды, поэтому ждём до 8 секунд. Одна неудача ничего не значит:
        // кодировщик считается нерабочим только после трёх подряд.
        let asked = Instant::now();
        let mut active = false;
        while asked.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(300));
            if o.recording().unwrap_or(true) {
                active = true;
                break;
            }
        }
        if !active && obs::cannot_open_file() {
            // Дело не в кодировщике: OBS не смог создать файл. Перезапуск OBS тут не поможет.
            crate::tools::log(&format!("OBS не может создать файл в папке записи {}", c.cache_dir));
            obs::log_tail(3);
            let _ = obs::idle(o);
            self.start_fails = 0;
            let why = format!("OBS не может писать в папку записи ({}). Выбери другую в настройках", c.cache_dir);
            return Err(self.block(20, why));
        }
        if !active {
            self.start_fails += 1;
            crate::tools::log(&format!(
                "OBS принял команду, но запись не началась за 8 с (кодировщик {}, попытка {} из 3)",
                self.encoder, self.start_fails
            ));
            obs::log_tail(12);
            if self.start_fails < 3 {
                let _ = obs::idle(o);
                return Err(anyhow!("OBS не начал запись, повторяю"));
            }
            self.start_fails = 0;
            let failed = self.encoder;
            let why = match obs::complaint() {
                Some(line) => format!("OBS не начинает запись. OBS пишет: {line}"),
                None => "OBS не начинает запись и не пишет почему".to_string(),
            };
            crate::tools::log(&why);
            crate::tools::mark_encoder_failed(failed);
            self.setup_ok = false;
            if self.we_launched {
                // OBS, запущенный нами в трее, показывает о сбое невидимый диалог: перезапускаем его.
                self.kill_our_obs("запись не началась три раза подряд");
                obs::patch_profile_encoder(crate::tools::choose_encoder(c), c);
            } else {
                let _ = obs::idle(o);
            }
            if failed == "x264" {
                // Запасных вариантов не осталось: не дёргаем OBS по кругу, ждём минуту.
                return Err(self.block(60, why));
            }
            self.problem = Some((true, why));
            return Err(anyhow!("кодировщик {failed} не запустился, пробую следующий"));
        }
        self.problem = None;
        self.start_fails = 0;
        crate::tools::log(&format!("запись начата: {name}, кодировщик {}", self.encoder));
        self.recording = true;
        self.last_title.clear();
        self.open_session(name);
        self.preset = Some(name.to_string());
        self.target = Some(t.clone());
        self.cand = None;
        self.inactive_since = None;
        self.stats = None;
        self.overload_hits = 0;
        Ok(())
    }

    /// Запоминает причину неудачи и откладывает следующую попытку.
    fn block(&mut self, secs: u64, why: String) -> anyhow::Error {
        self.blocked = Some((Instant::now() + Duration::from_secs(secs), why.clone()));
        self.problem = Some((true, why.clone()));
        anyhow!("{why}")
    }

    /// Просит OBS остановить запись. Остановка идёт не мгновенно: OBS дописывает кадры,
    /// которые ещё в кодировщике, и под нагрузкой это занимает до минуты. Пока она не
    /// закончится, новая запись не начинается (см. poll_stopping).
    fn stop(&mut self) {
        if let Some(o) = self.obs.as_mut() {
            match o.call("StopRecord", json!({})) {
                Ok(_) => crate::tools::log("остановка записи запрошена"),
                Err(e) => {
                    crate::tools::log(&format!("остановка записи: OBS ответил ошибкой: {e}"));
                    self.error = Some(e.to_string());
                }
            }
            self.stopping = Some(Instant::now());
        }
        self.close_session();
        self.close_inactive(now_ms());
        self.recording = false;
        self.manual = false;
        self.preset = None;
        self.target = None;
        self.cand = None;
        self.active_since = None;
        self.inactive_since = None;
    }

    /// Ждёт, пока OBS действительно закончит запись. Возвращает true, пока остановка идёт.
    fn poll_stopping(&mut self) -> bool {
        let Some(since) = self.stopping else { return false };
        if self.last_poll.map(|t| t.elapsed() < Duration::from_millis(400)).unwrap_or(false) {
            return true;
        }
        self.last_poll = Some(Instant::now());
        let active = match self.obs.as_mut() {
            Some(o) if !o.broken => o.recording().unwrap_or(false),
            _ => false,
        };
        if active && since.elapsed() < Duration::from_secs(180) {
            return true;
        }
        if active {
            // OBS не смог остановиться за три минуты: такой процесс уже не спасти.
            crate::tools::log("OBS не остановил запись за 3 минуты");
            if self.we_launched {
                self.kill_our_obs("OBS не остановил запись");
            }
        } else {
            crate::tools::log(&format!("запись остановлена (OBS дописывал {:.1} с)", since.elapsed().as_secs_f64()));
            if let Some(o) = self.obs.as_mut() {
                if !o.broken {
                    let _ = obs::idle(o);
                    // Окно OBS открыто, значит им пользуются: возвращаем профиль пользователя.
                    if win::has_visible_window("obs64.exe") {
                        let _ = obs::restore_user(o);
                        self.setup_ok = false;
                    }
                }
            }
        }
        self.stopping = None;
        false
    }

    /// Раз в 5 секунд сверяет своё представление с OBS: если в нашем профиле идёт запись,
    /// о которой движок не знает (команда остановки потерялась), берёт её под управление.
    fn reconcile(&mut self) {
        if self.recording || !self.setup_ok {
            return;
        }
        if self.last_reconcile.map(|t| t.elapsed() < Duration::from_secs(5)).unwrap_or(false) {
            return;
        }
        self.last_reconcile = Some(Instant::now());
        if let Some(o) = self.obs.as_mut() {
            if !o.broken && obs::is_ours(o) && o.recording().unwrap_or(false) {
                crate::tools::log("в OBS идёт запись, о которой движок не знал: взята под управление");
                self.recording = true;
                self.open_session("Запись");
                self.preset = Some("Запись".into());
                self.inactive_since = None;
                self.stats = None;
                self.overload_hits = 0;
            }
        }
    }

    /// Раз в 10 секунд смотрит, сколько кадров OBS выбросил из-за того, что кодировщик не
    /// успевает. Два окна подряд с потерями больше 5% означают перегрузку: возвращает true.
    fn encoder_overloaded(&mut self) -> bool {
        if !self.recording {
            return false;
        }
        if self.last_stats.map(|t| t.elapsed() < Duration::from_secs(10)).unwrap_or(false) {
            return false;
        }
        self.last_stats = Some(Instant::now());
        let Some(o) = self.obs.as_mut() else { return false };
        let Ok(v) = o.call("GetStats", json!({})) else { return false };
        let skipped = v["outputSkippedFrames"].as_u64().unwrap_or(0);
        let total = v["outputTotalFrames"].as_u64().unwrap_or(0);
        if let Some((s0, t0)) = self.stats.replace((skipped, total)) {
            let (ds, dt) = (skipped.saturating_sub(s0), total.saturating_sub(t0));
            if dt > 100 && ds as f64 / dt as f64 > 0.05 {
                self.overload_hits += 1;
                crate::tools::log(&format!(
                    "кодировщик {} не успевает: потеряно {ds} из {dt} кадров за 10 с",
                    self.encoder
                ));
            } else {
                self.overload_hits = 0;
            }
        }
        if self.overload_hits >= 2 {
            self.overload_hits = 0;
            return true;
        }
        false
    }

    /// Отмечает начало сеанса записи для игры с этим названием.
    fn open_session(&mut self, name: &str) {
        self.close_session();
        if name != "Проверка" {
            self.activity.lock().unwrap().open_session = Some((now_ms(), name.to_string()));
        }
    }

    /// Закрывает текущий сеанс записи и сохраняет список на диск.
    fn close_session(&mut self) {
        let mut a = self.activity.lock().unwrap();
        let Some((start, name)) = a.open_session.take() else { return };
        let end = now_ms();
        if end - start > 1500 {
            a.sessions.push((start, end, name));
        }
        // Старше двух недель не храним: кэш записи столько не живёт.
        let oldest = end - 14 * 24 * 3_600_000;
        a.sessions.retain(|s| s.1 >= oldest);
        a.switches.retain(|s| s.0 >= oldest);
        let _ = std::fs::write(sessions_path(), serde_json::to_string(&a.sessions).unwrap_or_default());
        let _ = std::fs::write(switches_path(), serde_json::to_string(&a.switches).unwrap_or_default());
    }

    fn close_inactive(&mut self, end: i64) {
        let mut a = self.activity.lock().unwrap();
        if let Some(start) = a.open.take() {
            if end - start > 300 {
                a.inactive.push((start, end));
                let n = a.inactive.len();
                if n > 500 {
                    a.inactive.drain(..n - 500);
                }
            }
        }
    }

    /// Ведёт момент ухода из игры и отрезки записи без игры на переднем плане.
    fn track_activity(&mut self, in_game: bool) {
        if !self.recording {
            return;
        }
        let now = now_ms();
        if in_game || self.manual {
            self.last_game_ms = Some(now);
            self.close_inactive(now);
        } else {
            let mut a = self.activity.lock().unwrap();
            if a.open.is_none() {
                a.open = Some(self.last_game_ms.unwrap_or(now));
            }
        }
    }

    fn tick(&mut self, c: &Config) {
        let now = Instant::now();
        let fg = win::foreground().unwrap_or_default();
        // OBS, запущенный нами в трее, иногда показывает открепленные панели поверх рабочего
        // стола. Пока его главное окно не открыто, прячем их.
        if self.we_launched && self.last_panel_hide.map(|t| now - t > Duration::from_secs(2)).unwrap_or(true) {
            self.last_panel_hide = Some(now);
            let n = win::hide_floating_panels("obs64.exe");
            if n > 0 {
                crate::tools::log(&format!("спрятаны открепленные панели OBS: {n}"));
            }
        }
        if self.poll_stopping() {
            return;
        }
        self.reconcile();

        let matched = c
            .presets
            .iter()
            .find(|p| p.enabled && !fg.exe.is_empty() && p.exe.iter().any(|e| *e == fg.exe))
            // Игра на мониторе, с которого писать запрещено, считается неактивной.
            .filter(|_| !c.monitors_off.iter().any(|m| *m == fg.mon_id));
        // Дальше действуют настройки с качеством этой игры, если оно у неё своё.
        let own;
        let c = match matched.map(|p| p.bitrate_kbps).filter(|b| *b > 0) {
            Some(b) => {
                own = Config { bitrate_kbps: b, ..c.clone() };
                &own
            }
            None => c,
        };
        {
            let mut main = obs::MAIN_MONITOR.lock().unwrap();
            if *main != c.main_monitor {
                *main = c.main_monitor.clone();
            }
        }

        // Пока игры на переднем плане нет, OBS не трогаем: он может быть занят пользователем.
        // Запуск OBS и переключение на наш профиль начинаются, когда игра из пресета
        // вышла на передний план, то есть ещё до конца задержки старта.
        if self.obs_dir.is_none() && self.last_scan.map(|t| now - t > Duration::from_secs(10)).unwrap_or(true) {
            self.last_scan = Some(now);
            let (dir, old) = obs::usable_dir(&c.obs_dir);
            self.obs_dir = dir;
            self.obs_old = old;
        }
        // OBS, запущенный нами в трее, не принимает команды и при этом показывает окно:
        // значит, он застрял на диалоге при старте (например, о кодировщике, которого нет).
        // Через 10 секунд перезапускаем его со следующим кодировщиком.
        if self.we_launched && !self.setup_ok && !self.recording {
            if self.last_stuck_check.map(|t| now - t > Duration::from_secs(3)).unwrap_or(true) {
                self.last_stuck_check = Some(now);
                if win::has_visible_window("obs64.exe") {
                    let since = *self.stuck_since.get_or_insert(now);
                    if now - since > Duration::from_secs(10) {
                        self.stuck_since = None;
                        let failed = crate::tools::choose_encoder(c);
                        self.encoder = failed;
                        crate::tools::mark_encoder_failed(failed);
                        let shown = win::window_titles("obs64.exe").join("», «");
                        crate::tools::log(&format!("OBS показывает окно «{shown}»"));
                        self.problem = Some((false, format!("OBS при запуске показал окно «{shown}» и ждёт ответа")));
                        self.kill_our_obs("OBS висит на диалоге при запуске");
                        obs::patch_profile_encoder(crate::tools::choose_encoder(c), c);
                    }
                } else {
                    self.stuck_since = None;
                }
            }
        } else {
            self.stuck_since = None;
        }
        crate::tools::set_obs_dir(self.obs_dir.clone());
        self.cfg_snapshot = c.clone();
        if self.recording {
            match self.ensure_obs(false) {
                Ok(()) => self.error = None,
                Err(e) => self.error = Some(e.to_string()),
            }
        } else if matched.is_some() {
            match self.ensure_setup(c, true) {
                Ok(()) => self.error = None,
                Err(e) => self.error = Some(e.to_string()),
            }
        } else {
            let _ = self.ensure_obs(false);
            self.error = None;
        }
        let friend = c.friends.iter().any(|f| *f == fg.exe);

        if let Some(p) = matched {
            self.inactive_since = None;
            let tgt = target_for(p, &fg);
            if !self.recording {
                if !self.hold {
                    let since = *self.active_since.get_or_insert(now);
                    let may_try = self.retry_at.map(|t| now >= t).unwrap_or(true);
                    if may_try && (now - since).as_secs_f64() >= c.start_delay_s {
                        match self.start(c, &p.name, &tgt) {
                            Ok(()) => self.retry_at = None,
                            Err(e) => {
                                // OBS может ещё запускаться: повтор через секунду.
                                self.error = Some(e.to_string());
                                self.retry_at = Some(now + Duration::from_secs(1));
                            }
                        }
                    }
                }
            // Запись по кнопке остаётся на выбранном экране, куда бы ни ушла игра.
            } else if !self.manual && self.target.as_ref() != Some(&tgt) {
                // Смена монитора или окна применяется, когда новое положение держится секунду.
                let stable = matches!(&self.cand, Some((t, since)) if *t == tgt && now - *since >= Duration::from_secs(1));
                if stable {
                    if let Some(o) = self.obs.as_mut() {
                        match apply_target(o, &tgt) {
                            Ok(()) => {
                                self.target = Some(tgt);
                                // Запись продолжается, но на экране уже другая игра.
                                if self.preset.as_deref() != Some(p.name.as_str()) {
                                    let name = p.name.clone();
                                    self.open_session(&name);
                                }
                                self.preset = Some(p.name.clone());
                            }
                            Err(e) => self.error = Some(e.to_string()),
                        }
                    }
                    self.cand = None;
                } else if !matches!(&self.cand, Some((t, _)) if *t == tgt) {
                    self.cand = Some((tgt, now));
                }
            } else {
                self.cand = None;
                // Монитор тот же, а игра другая: через две секунды отрезок получает её название.
                if self.preset.as_deref() == Some(p.name.as_str()) {
                    self.game_cand = None;
                } else if matches!(&self.game_cand, Some((n, since)) if *n == p.name && now - *since >= Duration::from_secs(2)) {
                    let name = p.name.clone();
                    self.open_session(&name);
                    self.preset = Some(name);
                    self.game_cand = None;
                } else if !matches!(&self.game_cand, Some((n, _)) if *n == p.name) {
                    self.game_cand = Some((p.name.clone(), now));
                }
            }
        } else {
            self.game_cand = None;
            self.active_since = None;
            self.cand = None;
            self.hold = false;
            if self.recording && !self.manual {
                if friend {
                    self.inactive_since = None;
                } else {
                    let since = *self.inactive_since.get_or_insert(now);
                    if (now - since).as_secs_f64() >= c.stop_delay_s {
                        self.stop();
                    }
                }
            }
        }

        // Смена окна внутри игры (например, другой клиент EVE) запоминается для таймлайна.
        if self.recording && matched.is_some() && !fg.title.is_empty() && fg.title != self.last_title {
            let ms = now_ms();
            let mut a = self.activity.lock().unwrap();
            // Заголовок, который меняется чаще раза в секунду (счётчик кадров), не копим.
            if a.switches.last().map(|s| ms - s.0 > 1000).unwrap_or(true) {
                a.switches.push((ms, fg.title.clone()));
                let n = a.switches.len();
                if n > 3000 {
                    a.switches.drain(..n - 3000);
                }
            }
            drop(a);
            self.last_title = fg.title.clone();
        }

        self.track_activity(matched.is_some());

        // Отложенная ручная запись: ждём до минуты, пока OBS запустится и настроится.
        if let Some(t) = self.manual_pending {
            if self.recording || now - t > Duration::from_secs(60) {
                self.manual_pending = None;
            } else {
                self.manual(c, true);
            }
        }

        // Долгий простой: OBS выгружается и вернётся вместе с игрой.
        if self.recording || matched.is_some() || self.manual_pending.is_some() {
            self.idle_since = None;
        } else {
            let since = *self.idle_since.get_or_insert(now);
            if c.obs_idle_close_min > 0.0
                && self.obs.is_some()
                && (now - since).as_secs_f64() >= c.obs_idle_close_min * 60.0
            {
                self.close_obs();
                self.idle_since = Some(now);
            }
        }

        if self.last_evict.map(|t| now - t > Duration::from_secs(30)).unwrap_or(true) {
            self.last_evict = Some(now);
            segments::evict(&c.cache_dir, c.max_cache_gb, c.max_cache_hours);
        }
    }

    /// Выгружает OBS, если он в нашем профиле, ничем не занят и его окно не открыто.
    /// Штатный сигнал закрытия OBS в трее игнорирует, поэтому процесс завершается принудительно.
    fn close_obs(&mut self) {
        let Some(o) = self.obs.as_mut() else { return };
        if !obs::can_close(o) || win::has_visible_window("obs64.exe") {
            return;
        }
        // Перед выгрузкой возвращаем профиль пользователя, чтобы OBS, открытый им вручную,
        // стартовал в привычном виде. OBS записывает выбор на диск сразу при переключении.
        let _ = obs::restore_user(o);
        self.obs = None;
        self.setup_ok = false;
        // После нашей выгрузки следующий запуск не должен ждать защитную паузу.
        self.last_launch = None;
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "obs64.exe"])
            .creation_flags(NO_WINDOW)
            .output();
        std::thread::sleep(Duration::from_millis(1500));
        obs::clear_sentinel();
    }

    fn manual(&mut self, c: &Config, on: bool) {
        if on && !self.recording {
            let mon = self.manual_mon.unwrap_or_else(|| win::foreground().unwrap_or_default().mon);
            let t = Target::Display(mon.0, mon.1);
            match self.start(c, "Вручную", &t) {
                Ok(()) => {
                    self.manual = true;
                    self.manual_pending = None;
                }
                Err(e) => {
                    // OBS мог быть выгружен и сейчас запускается: цикл повторит попытку.
                    self.error = Some(e.to_string());
                    self.manual_pending.get_or_insert(Instant::now());
                }
            }
        } else if !on {
            self.manual_pending = None;
        }
        if !on && self.recording {
            self.stop();
            self.hold = true;
        }
    }
}

/// Если в папку записи или клипов нельзя писать (её закрыла защита Windows, отключён диск),
/// переводит программу на запасную папку и запоминает это для раздела «Проверка».
fn fix_folders(cfg: &Arc<Mutex<Config>>) {
    let c = cfg.lock().unwrap().clone();
    let mut dirs = [("cache", c.cache_dir.clone()), ("clips", c.clips_dir.clone())];
    let mut changed = false;
    for (key, dir) in dirs.iter_mut() {
        match crate::tools::replacement(dir, &crate::tools::fallback_dirs(key)) {
            Some(to) => {
                crate::tools::log(&format!("в папку {dir} нельзя писать, вместо неё взята {to}"));
                crate::tools::note_moved(key, Some((dir.clone(), to.clone())));
                *dir = to;
                changed = true;
            }
            // Папку сменили на рабочую: прежняя замена больше не важна.
            None if crate::tools::moved(key).map(|(_, to)| to != *dir).unwrap_or(false) => {
                crate::tools::note_moved(key, None)
            }
            None => {}
        }
    }
    if changed {
        let mut g = cfg.lock().unwrap();
        g.cache_dir = dirs[0].1.clone();
        g.clips_dir = dirs[1].1.clone();
        let _ = crate::config::save(&g);
    }
}

pub fn run(
    cfg: Arc<Mutex<Config>>,
    status: Arc<Mutex<Status>>,
    activity: Arc<Mutex<Activity>>,
    rx: mpsc::Receiver<Cmd>,
) {
    let mut e = Engine {
        activity,
        last_game_ms: None,
        obs_dir: None,
        obs_old: None,
        encoder: "",
        we_launched: false,
        cfg_snapshot: Config::default(),
        encoder_pref: "auto".into(),
        started: Instant::now(),
        verify_tries: 0,
        verify_after: None,
        stuck_since: None,
        last_stuck_check: None,
        stopping: None,
        last_poll: None,
        last_reconcile: None,
        stats: None,
        last_stats: None,
        overload_hits: 0,
        last_scan: None,
        obs: None,
        setup_ok: false,
        setup_fail: None,
        last_connect: None,
        last_launch: None,
        recording: false,
        manual: false,
        hold: false,
        preset: None,
        target: None,
        cand: None,
        active_since: None,
        inactive_since: None,
        retry_at: None,
        start_fails: 0,
        applied_bitrate: 0,
        blocked: None,
        problem: None,
        connect_err: "нет связи с OBS".into(),
        last_panel_hide: None,
        game_cand: None,
        last_title: String::new(),
        manual_pending: None,
        manual_mon: None,
        idle_since: None,
        last_evict: None,
        error: None,
    };
    e.activity.lock().unwrap().sessions = load_sessions();
    e.activity.lock().unwrap().switches = load_switches();
    fix_folders(&cfg);
    {
        let c = cfg.lock().unwrap().clone();
        let (dir, old) = obs::usable_dir(&c.obs_dir);
        if let Some(v) = old {
            crate::tools::log(&format!("найден OBS {v}, нужен {} или новее", obs::MIN_VERSION));
        }
        crate::tools::set_obs_dir(dir.clone());
        crate::tools::log_encoder_facts();
        crate::tools::log(&format!(
            "запуск {}: OBS {}, кодировщики {:?}, выбран {}, перегружены {:?}, ffmpeg {}",
            env!("CARGO_PKG_VERSION"),
            dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_else(|| "не найден".into()),
            crate::tools::usable_encoders(),
            crate::tools::choose_encoder(&c),
            c.overloaded,
            if crate::tools::available() { "есть" } else { "нет" }
        ));
    }
    // Какая ошибка записана в журнал последней: повторы каждую секунду там не нужны.
    let mut logged = String::new();
    loop {
        while let Ok(cmd) = rx.try_recv() {
            let c = cfg.lock().unwrap().clone();
            match cmd {
                Cmd::Split(reply) => {
                    let r = if !e.recording {
                        Ok(())
                    } else if let Some(o) = e.obs.as_mut() {
                        o.call("SplitRecordFile", json!({})).map(|_| ()).map_err(|x| x.to_string())
                    } else {
                        Err("нет связи с OBS".to_string())
                    };
                    let _ = reply.send(r);
                }
                Cmd::Manual(on, mon) => {
                    if on {
                        e.manual_mon = mon;
                        crate::tools::log("запись экрана по кнопке");
                    }
                    e.manual(&c, on)
                }
                Cmd::Reload => {
                    e.setup_ok = false;
                    e.setup_fail = None;
                    e.blocked = None;
                    fix_folders(&cfg);
                    let (dir, old) = obs::usable_dir(&c.obs_dir);
                    e.obs_dir = dir;
                    e.obs_old = old;
                }
                Cmd::Recheck => {
                    crate::tools::log("проверка записи по кнопке");
                    fix_folders(&cfg);
                    crate::tools::forget_encoders();
                    crate::tools::log_encoder_facts();
                    e.setup_ok = false;
                    e.setup_fail = None;
                    e.blocked = None;
                    e.problem = None;
                    e.start_fails = 0;
                    e.verify_tries = 0;
                    e.verify_after = None;
                    let mut g = cfg.lock().unwrap();
                    g.verified_encoder.clear();
                    let _ = crate::config::save(&g);
                }
                Cmd::Quit(reply) => {
                    if e.recording {
                        e.stop();
                    }
                    if e.setup_ok {
                        if let Some(o) = e.obs.as_mut() {
                            let _ = obs::restore_user(o);
                        }
                    }
                    let _ = reply.send(());
                    return;
                }
            }
        }
        // Настройки читаются после команд: команда могла их изменить.
        let c = cfg.lock().unwrap().clone();
        e.tick(&c);
        if let Some(err) = e.error.as_ref().filter(|x| **x != logged && *x != "OBS запускается") {
            crate::tools::log(&format!("ошибка: {err}"));
            logged = err.clone();
        }
        if e.recording {
            logged.clear();
        }

        // Пометка о перегрузке живёт неделю: потом кодировщику даётся ещё один шанс.
        if !c.overloaded.is_empty() && !e.recording {
            let now = now_ms();
            if c.overloaded_since_ms == 0 || now - c.overloaded_since_ms > 7 * 24 * 3_600_000 {
                let mut g = cfg.lock().unwrap();
                if g.overloaded_since_ms == 0 {
                    g.overloaded_since_ms = now;
                } else {
                    crate::tools::log(&format!("пометка о перегрузке снята: {:?}", g.overloaded));
                    g.overloaded.clear();
                    g.overloaded_since_ms = 0;
                    e.setup_ok = false;
                }
                let _ = crate::config::save(&g);
            }
        }

        // Кодировщик не успевает за игрой: запоминаем это и перезапускаем запись на другом
        // кодировщике (или на облегчённых настройках, если заменить нечем).
        if e.encoder_overloaded() {
            let kind = e.encoder.to_string();
            let mut g = cfg.lock().unwrap();
            if !g.overloaded.contains(&kind) {
                g.overloaded.push(kind.clone());
                g.overloaded_since_ms = now_ms();
                let _ = crate::config::save(&g);
                let next = crate::tools::choose_encoder(&g);
                crate::tools::log(&format!("кодировщик {kind} перегружен, запись перезапускается на {next}"));
                drop(g);
                e.setup_ok = false;
                e.stop();
            }
        }

        // Кодировщик проверяется заранее, а не в момент, когда началась игра: один раз
        // делается секундная пробная запись. Удачная обычная запись тоже считается проверкой.
        let chosen = crate::tools::choose_encoder(&c);
        if c.verified_encoder != chosen {
            let verified = if e.recording && e.encoder == chosen {
                true
            } else {
                e.should_verify() && e.verify(&c)
            };
            if verified {
                let mut g = cfg.lock().unwrap();
                crate::tools::log(&format!("кодировщик {} проверен записью", e.encoder));
                g.verified_encoder = e.encoder.to_string();
                let _ = crate::config::save(&g);
            }
        }
        // Всё, что требует обращений к системе, вычисляется до захвата блокировки статуса:
        // пока она занята, окно не может получить статус.
        let fg_exe = win::foreground().map(|f| f.exe).unwrap_or_default();
        let encoder = crate::tools::choose_encoder(&c).to_string();
        {
            let mut s = status.lock().unwrap();
            s.last_game_ms = e.last_game_ms;
            s.recording = e.recording;
            s.manual = e.manual;
            s.preset = e.preset.clone();
            s.fg_exe = fg_exe;
            s.obs = e.obs.is_some();
            s.obs_installed = e.obs_dir.is_some();
            s.obs_old = e.obs_old;
            s.encoder = encoder;
            s.error = e.error.clone();
            s.problem = e.problem.as_ref().map(|(_, p)| p.clone());
            s.verify_tries = e.verify_tries;
            s.starting = e.manual_pending.is_some();
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
