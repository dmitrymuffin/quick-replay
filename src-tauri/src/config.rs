use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub enabled: bool,
    /// Имена исполняемых файлов, по которым определяется игра.
    pub exe: Vec<String>,
    /// "display" — захват экрана, "game" — захват игры.
    pub source: String,
    /// "follow" — монитор активного окна, "fixed" — монитор с номером fixed_monitor.
    pub monitor: String,
    pub fixed_monitor: usize,
    /// Битрейт записи этой игры, кбит/с. 0 — общий из настроек.
    pub bitrate_kbps: u32,
}

impl Default for Preset {
    fn default() -> Self {
        Preset {
            name: String::new(),
            enabled: true,
            exe: vec![],
            source: "display".into(),
            monitor: "follow".into(),
            fixed_monitor: 0,
            bitrate_kbps: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub cache_dir: String,
    pub clips_dir: String,
    pub max_cache_gb: f64,
    pub max_cache_hours: f64,
    pub start_delay_s: f64,
    pub stop_delay_s: f64,
    pub segment_minutes: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub mute_mic: bool,
    /// Через сколько минут простоя выгружать OBS из памяти. 0 — не выгружать.
    pub obs_idle_close_min: f64,
    /// Папка установки OBS. Пусто — искать автоматически.
    pub obs_dir: String,
    /// Кодировщик: "auto", "nvenc", "amf", "qsv" или "x264".
    pub encoder: String,
    /// Запускать программу вместе с Windows (в трее).
    pub autostart: bool,
    /// Язык интерфейса: "auto", "ru" или "en".
    pub lang: String,
    /// Кодировщик, которым уже удалось записать на этой машине. Заполняет сама программа.
    pub verified_encoder: String,
    /// Кодировщики, которые на этой машине не успевали за игрой. Заполняет сама программа.
    pub overloaded: Vec<String>,
    /// Когда список перегруженных был заполнен (мс Unix). Через неделю он сбрасывается,
    /// чтобы разовая перегрузка не исключала кодировщик навсегда.
    pub overloaded_since_ms: i64,
    /// На сколько секунд назад от последнего момента игры ставить курсор повтора.
    pub rewind_s: f64,
    /// На сколько секунд перематывают кнопки и стрелки.
    pub skip_s: f64,
    /// Держать окно в памяти, пока идёт запись, чтобы повтор открывался мгновенно.
    pub warm_window: bool,
    /// Горячие клавиши. Пустая строка отключает действие.
    pub hotkey_replay: String,
    pub hotkey_save: String,
    pub hotkey_mark: String,
    /// Сколько секунд сохраняет клавиша быстрого клипа.
    pub save_last_s: f64,
    /// Повтор по клавише не забирает фокус у игры.
    pub replay_no_focus: bool,
    /// Повтор по клавише переносит окно на монитор без игры, если такой есть.
    pub replay_other_monitor: bool,
    /// Процессы, которые не прерывают запись, когда на них уходит фокус.
    pub friends: Vec<String>,
    /// Мониторы, с которых писать нельзя (имена в Windows). Пока игра на таком мониторе, записи нет.
    pub monitors_off: Vec<String>,
    /// Основной монитор: пишется, когда монитор игры определить не удалось. Пусто — основной в Windows.
    pub main_monitor: String,
    /// Человек уже выбрал папки записи и клипов. При первом запуске окно спрашивает о них.
    pub folders_chosen: bool,
    pub presets: Vec<Preset>,
}

fn videos_dir() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    PathBuf::from(home).join("Videos").join("Quick Replay")
}

impl Default for Config {
    fn default() -> Self {
        let base = videos_dir();
        Config {
            cache_dir: base.join("cache").to_string_lossy().into_owned(),
            clips_dir: base.join("clips").to_string_lossy().into_owned(),
            max_cache_gb: 50.0,
            max_cache_hours: 48.0,
            start_delay_s: 5.0,
            stop_delay_s: 180.0,
            segment_minutes: 1,
            fps: 60,
            bitrate_kbps: 16000,
            mute_mic: true,
            obs_idle_close_min: 5.0,
            obs_dir: String::new(),
            encoder: "auto".into(),
            autostart: true,
            lang: "auto".into(),
            verified_encoder: String::new(),
            overloaded: vec![],
            overloaded_since_ms: 0,
            rewind_s: 5.0,
            skip_s: 5.0,
            warm_window: true,
            hotkey_replay: "Ctrl+Shift+R".into(),
            hotkey_save: "Ctrl+Shift+S".into(),
            hotkey_mark: "Ctrl+Shift+M".into(),
            save_last_s: 30.0,
            replay_no_focus: true,
            replay_other_monitor: true,
            monitors_off: vec![],
            main_monitor: String::new(),
            folders_chosen: false,
            friends: vec!["eve-o preview.exe".into()],
            presets: vec![
                Preset {
                    name: "EVE Online".into(),
                    exe: vec!["exefile.exe".into()],
                    ..Default::default()
                },
                Preset {
                    name: "Deadlock".into(),
                    exe: vec!["deadlock.exe".into(), "project8.exe".into()],
                    ..Default::default()
                },
            ],
        }
    }
}

pub fn path() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata).join("quick-replay").join("config.json")
}

/// Переносит настройки из папки прежнего названия программы (obs-replay).
fn migrate_old() {
    let new = path();
    if new.exists() {
        return;
    }
    let (Some(new_dir), Ok(appdata)) = (new.parent(), std::env::var("APPDATA")) else { return };
    let old_dir = PathBuf::from(appdata).join("obs-replay");
    if !old_dir.join("config.json").exists() || std::fs::create_dir_all(new_dir).is_err() {
        return;
    }
    for f in ["config.json", "marks.json", "obs_user.json"] {
        let _ = std::fs::copy(old_dir.join(f), new_dir.join(f));
    }
}

pub fn load() -> Config {
    migrate_old();
    let text = std::fs::read_to_string(path()).ok();
    let mut cfg = text.as_ref().and_then(|s| serde_json::from_str::<Config>(s).ok()).unwrap_or_default();
    // Настройки от прежней версии: папки там уже есть, переспрашивать о них незачем.
    if text.map(|s| !s.contains("\"folders_chosen\"")).unwrap_or(false) {
        cfg.folders_chosen = true;
    }
    // Для проверки окна первого запуска.
    if std::env::var("QUICK_REPLAY_FIRST_RUN").is_ok() {
        cfg.folders_chosen = false;
    }
    normalize(cfg)
}

pub fn normalize(mut c: Config) -> Config {
    let lower = |v: &mut Vec<String>| {
        *v = v
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    };
    lower(&mut c.friends);
    for p in &mut c.presets {
        lower(&mut p.exe);
        // У EVE в списке программ виден лаунчер, а сама игра идёт в другом файле. С одним
        // лаунчером запись начиналась в нём и кончалась через три минуты после входа в игру.
        if p.exe.iter().any(|e| e == "eve-online.exe") && !p.exe.iter().any(|e| e == "exefile.exe") {
            p.exe.push("exefile.exe".into());
        }
    }
    // Прямо в корень диска не пишем: OBS часто не может создать там файл, а чистка старых
    // записей не должна работать среди чужих файлов. Вместо корня берётся подпапка.
    let own = |dir: &mut String, name: &str| {
        let t = dir.trim().trim_end_matches(['\\', '/']);
        if t.len() == 2 && t.ends_with(':') {
            *dir = format!("{t}\\Quick Replay\\{name}");
        }
    };
    own(&mut c.cache_dir, "cache");
    own(&mut c.clips_dir, "clips");
    c.segment_minutes = c.segment_minutes.clamp(1, 30);
    c.fps = c.fps.clamp(15, 240);
    c.bitrate_kbps = c.bitrate_kbps.clamp(1000, 150_000);
    c.max_cache_gb = c.max_cache_gb.max(1.0);
    // Прежнее значение по умолчанию (12 часов) в окне настроек больше не показывается,
    // поэтому заменяется на новое: записи хранятся двое суток или до лимита по месту.
    if c.max_cache_hours == 12.0 {
        c.max_cache_hours = 48.0;
    }
    c.max_cache_hours = c.max_cache_hours.max(0.1);
    c.obs_idle_close_min = c.obs_idle_close_min.max(0.0);
    c.rewind_s = c.rewind_s.clamp(0.0, 600.0);
    c.skip_s = c.skip_s.clamp(0.1, 3600.0);
    c.save_last_s = c.save_last_s.clamp(2.0, 3600.0);
    c.start_delay_s = c.start_delay_s.max(0.0);
    // Прежнее значение по умолчанию (20 секунд) рвало запись при каждом коротком выходе из
    // игры. Оно заменяется новым: запись продолжается три минуты после ухода.
    if c.stop_delay_s == 20.0 {
        c.stop_delay_s = 180.0;
    }
    c.stop_delay_s = c.stop_delay_s.max(1.0);
    c
}

pub fn save(c: &Config) -> anyhow::Result<()> {
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, serde_json::to_string_pretty(c)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eve_launcher_brings_the_game_file() {
        let launcher = Preset { exe: vec!["EVE-Online.exe".into()], ..Default::default() };
        let c = normalize(Config { presets: vec![launcher], ..Config::default() });
        assert_eq!(c.presets[0].exe, ["eve-online.exe", "exefile.exe"]);
        let again = normalize(c);
        assert_eq!(again.presets[0].exe.len(), 2);
    }

    #[test]
    fn drive_root_becomes_own_folder() {
        let c = normalize(Config { cache_dir: "D:\\".into(), clips_dir: "E:".into(), ..Config::default() });
        assert_eq!(c.cache_dir, "D:\\Quick Replay\\cache");
        assert_eq!(c.clips_dir, "E:\\Quick Replay\\clips");
        let c = normalize(Config { cache_dir: "D:/".into(), clips_dir: "D:\\Video\\Clips".into(), ..Config::default() });
        assert_eq!(c.cache_dir, "D:\\Quick Replay\\cache");
        assert_eq!(c.clips_dir, "D:\\Video\\Clips");
    }
}
