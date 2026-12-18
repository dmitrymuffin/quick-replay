//! ffmpeg и ffprobe: поиск установленных и докачка собственной копии.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const NO_WINDOW: u32 = 0x0800_0000;

/// Папка для собственной копии ffmpeg рядом с настройками программы.
pub fn dir() -> PathBuf {
    crate::config::path().with_file_name("bin")
}

/// Путь к утилите: собственная копия, а если её нет — имя для поиска в PATH.
pub fn path(name: &str) -> PathBuf {
    let own = dir().join(format!("{name}.exe"));
    if own.exists() {
        own
    } else {
        PathBuf::from(name)
    }
}

fn runs(name: &str) -> bool {
    Command::new(path(name))
        .arg("-version")
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Доступны ли обе утилиты.
pub fn available() -> bool {
    runs("ffmpeg") && runs("ffprobe")
}

/// Пишет строку в журнал событий рядом с настройками (log.txt). Журнал нужен, чтобы
/// разбираться, почему запись не началась на чужой машине. Когда он вырастает до 500 КБ,
/// старая часть остаётся в log.old.txt, а новая начинается заново.
pub fn log(msg: &str) {
    use std::io::Write;
    let p = crate::config::path().with_file_name("log.txt");
    if std::fs::metadata(&p).map(|m| m.len() > 500_000).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_file_name("log.old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
    }
}

/// Весь журнал: старая часть и новая.
pub fn read_log() -> String {
    let p = crate::config::path().with_file_name("log.txt");
    let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    read(p.with_file_name("log.old.txt")) + &read(p)
}

/// Создаёт папку, если её нет, и пробует записать в неё файл.
pub fn can_write(dir: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = std::path::Path::new(dir).join(".quick-replay-test");
    std::fs::write(&probe, b"1")?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Запасные места для папки, в порядке предпочтения: корень системного диска, затем
/// личная папка данных программ, куда писать можно всегда.
pub fn fallback_dirs(name: &str) -> Vec<String> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let mut out = vec![format!("{drive}\\Quick Replay\\{name}")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        out.push(format!("{local}\\Quick Replay\\{name}"));
    }
    out
}

/// Если в папку нельзя писать, возвращает первую запасную, в которую можно.
pub fn replacement(dir: &str, candidates: &[String]) -> Option<String> {
    if can_write(dir).is_ok() {
        return None;
    }
    candidates.iter().find(|d| can_write(d).is_ok()).cloned()
}

/// Папки, которые программа заменила сама: какая (cache или clips), откуда и куда.
static MOVED: std::sync::Mutex<Vec<(String, String, String)>> = std::sync::Mutex::new(Vec::new());

/// Запоминает замену папки. None убирает запись.
pub fn note_moved(key: &str, change: Option<(String, String)>) {
    let mut m = MOVED.lock().unwrap();
    m.retain(|x| x.0 != key);
    if let Some((from, to)) = change {
        m.push((key.to_string(), from, to));
    }
}

pub fn moved(key: &str) -> Option<(String, String)> {
    MOVED.lock().unwrap().iter().find(|x| x.0 == key).map(|x| (x.1.clone(), x.2.clone()))
}

/// Номер сборки Windows, например 10.0.26100.1.
pub fn windows_version() -> String {
    Command::new("cmd")
        .args(["/c", "ver"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let inner = text.split('[').nth(1).unwrap_or("").to_string();
            inner.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect()
        })
        .unwrap_or_default()
}

// ---------- кодировщики ----------
// Порядок предпочтения: аппаратные NVIDIA, AMD, Intel, затем программный на процессоре.

const HARDWARE: [(&str, &str, &str); 3] = [
    ("nvenc", "h264_nvenc", "nvidia"),
    ("amf", "h264_amf", "amd|radeon"),
    ("qsv", "h264_qsv", "intel"),
];

static OBS_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Сообщает папку установки OBS. Список кодировщиков после этого определяется заново.
pub fn set_obs_dir(dir: Option<PathBuf>) {
    let mut cur = OBS_DIR.lock().unwrap();
    if *cur != dir {
        *cur = dir;
        *PROBED.lock().unwrap() = None;
        *FACTS.lock().unwrap() = None;
    }
}

/// Спрашивает у самого OBS, какие аппаратные кодировщики он считает рабочими: запускает
/// его штатные утилиты проверки и возвращает их ответ в нижнем регистре. Это ровно тот ответ, по которому OBS включает кодировщики.
/// None — утилиты нет (OBS не установлен или другая версия).
fn obs_test(kind: &str) -> Option<String> {
    let dir = OBS_DIR.lock().unwrap().clone()?;
    let exe = dir.join("bin").join("64bit").join(format!("obs-{kind}-test.exe"));
    if !exe.exists() {
        return None;
    }
    let out = Command::new(&exe).current_dir(exe.parent()?).creation_flags(NO_WINDOW).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_lowercase())
}

fn obs_supports(kind: &str) -> Option<bool> {
    let text = obs_test(kind)?;
    Some(match kind {
        "nvenc" => text.contains("nvenc_supported=true"),
        "qsv" => text.contains("is_intel=true"),
        // Для AMD нужен адаптер, у которого одновременно is_amd и supports_avc.
        _ => text
            .split('[')
            .any(|section| section.contains("is_amd=true") && section.contains("supports_avc=true")),
    })
}

/// Что известно о видеокартах этой машины.
#[derive(Clone, Default)]
pub struct Facts {
    pub gpus: String,
    /// Считает ли сам OBS, что NVENC работает. None — проверить нечем.
    pub nvenc: Option<bool>,
    pub driver: String,
}

static FACTS: std::sync::Mutex<Option<Facts>> = std::sync::Mutex::new(None);

/// Сведения о видеокартах. Запоминаются: каждый сбор запускает несколько процессов.
pub fn facts() -> Facts {
    if let Some(f) = FACTS.lock().unwrap().clone() {
        return f;
    }
    let text = obs_test("nvenc");
    let f = Facts {
        gpus: gpu_names().lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", "),
        nvenc: text.as_ref().map(|t| t.contains("nvenc_supported=true")),
        driver: text
            .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("driver_ver=").map(String::from)))
            .unwrap_or_default(),
    };
    *FACTS.lock().unwrap() = Some(f.clone());
    f
}

/// Забывает всё, что было известно о кодировщиках: после обновления драйвера или OBS
/// ответы могли измениться.
pub fn forget_encoders() {
    *PROBED.lock().unwrap() = None;
    *FACTS.lock().unwrap() = None;
    FAILED.lock().unwrap().clear();
}

pub fn failed_encoders() -> Vec<String> {
    FAILED.lock().unwrap().clone()
}

/// Пишет в журнал, на чём основан выбор кодировщика: видеокарты и ответ собственной
/// проверки OBS (версия драйвера, поддержка NVENC и причина отказа, если она названа).
pub fn log_encoder_facts() {
    log(&format!("Windows {}, видеокарты: {}", windows_version(), facts().gpus));
    for (kind, _, _) in HARDWARE {
        let Some(text) = obs_test(kind) else { continue };
        // Только общая часть ответа: до описания отдельных кодеков.
        let mut facts: Vec<&str> = vec![];
        for (i, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
            if i > 0 && line.starts_with('[') && *kind == *"nvenc" || facts.len() >= 14 {
                break;
            }
            facts.push(line);
        }
        log(&format!("проверка OBS для {kind}: {}", if facts.is_empty() { "ответа нет".into() } else { facts.join(" ") }));
    }
}

static PROBED: std::sync::Mutex<Option<Vec<&'static str>>> = std::sync::Mutex::new(None);
static FAILED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Пробует закодировать три кадра этим кодировщиком: так проверяются и железо, и драйвер.
fn encodes(ff_name: &str) -> bool {
    Command::new(path("ffmpeg"))
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "color=c=black:s=1280x720:r=30", "-frames:v", "3"])
        .args(["-c:v", ff_name, "-f", "null", "-"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Названия видеокарт в системе, в нижнем регистре. Запасной способ, когда ffmpeg ещё нет.
fn gpu_names() -> String {
    Command::new("powershell")
        .args(["-NoProfile", "-Command", "(Get-CimInstance Win32_VideoController).Name"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase())
        .unwrap_or_default()
}

/// Кодировщики, которые работают на этой машине, по убыванию предпочтения.
/// Программный "x264" есть всегда и стоит последним.
pub fn usable_encoders() -> Vec<&'static str> {
    let mut cache = PROBED.lock().unwrap();
    if cache.is_none() {
        let mut found = vec![];
        // Для проверки страховки список можно задать вручную: QUICK_REPLAY_ENCODERS=qsv,nvenc
        if let Ok(forced) = std::env::var("QUICK_REPLAY_ENCODERS") {
            for name in forced.split(',') {
                if let Some((kind, _, _)) = HARDWARE.iter().find(|(k, _, _)| *k == name.trim()) {
                    found.push(*kind);
                }
            }
        } else {
            // По убыванию надёжности: ответ самого OBS, пробное кодирование через ffmpeg,
            // название видеокарты.
            let has_ffmpeg = runs("ffmpeg");
            let mut gpus: Option<String> = None;
            for (kind, ff_name, words) in HARDWARE {
                let ok = match obs_supports(kind) {
                    Some(ok) => ok,
                    None if has_ffmpeg => encodes(ff_name),
                    None => {
                        let g = gpus.get_or_insert_with(gpu_names);
                        words.split('|').any(|w| g.contains(w))
                    }
                };
                if ok {
                    found.push(kind);
                }
            }
        }
        *cache = Some(found);
    }
    let failed = FAILED.lock().unwrap();
    let mut list: Vec<&'static str> =
        cache.clone().unwrap_or_default().into_iter().filter(|k| !failed.iter().any(|f| f == k)).collect();
    list.push("x264");
    list
}

/// Кодировщик для записи: выбранный в настройках, если он доступен, иначе лучший из найденных.
/// Аппаратные кодировщики, которые на этой машине уже не успевали за игрой, пропускаются;
/// если не успевали все, берётся первый, и для него включаются облегчённые настройки.
pub fn choose_encoder(c: &crate::config::Config) -> &'static str {
    let list = usable_encoders();
    if let Some(k) = list.iter().copied().find(|k| *k == c.encoder) {
        return k;
    }
    let hardware: Vec<&'static str> = list.iter().copied().filter(|k| *k != "x264").collect();
    hardware
        .iter()
        .copied()
        .find(|k| !c.overloaded.iter().any(|o| o == k))
        .or(hardware.first().copied())
        .unwrap_or("x264")
}

/// Запоминает до перезапуска программы, что кодировщик не запустился в OBS.
pub fn mark_encoder_failed(kind: &str) {
    let mut f = FAILED.lock().unwrap();
    if kind != "x264" && !f.iter().any(|k| k == kind) {
        f.push(kind.to_string());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unwritable_folder_gets_replacement() {
        let base = std::env::temp_dir().join(format!("qr-test-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        // Файл на месте папки: создать в нём папку нельзя.
        std::fs::write(base.join("file"), b"x").unwrap();
        let bad = base.join("file").join("cache").to_string_lossy().into_owned();
        let good = base.join("spare").to_string_lossy().into_owned();
        assert_eq!(super::replacement(&bad, &[bad.clone(), good.clone()]), Some(good.clone()));
        assert_eq!(super::replacement(&good, &[bad.clone()]), None);
        assert_eq!(super::replacement(&bad, &[bad.clone()]), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
