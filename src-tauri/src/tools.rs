//! ffmpeg и ffprobe: поиск установленных и докачка собственной копии.

use anyhow::{anyhow, bail, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const NO_WINDOW: u32 = 0x0800_0000;
/// Официальная сборка ffmpeg для Windows (минимальный набор) и её контрольная сумма.
const URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";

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
/// разбираться, почему запись не началась на чужой машине. Старше 200 КБ начинается заново.
pub fn log(msg: &str) {
    use std::io::Write;
    let p = crate::config::path().with_file_name("log.txt");
    if std::fs::metadata(&p).map(|m| m.len() > 200_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
    }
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
    }
}

/// Спрашивает у самого OBS, какие аппаратные кодировщики он считает рабочими: запускает
/// его штатные утилиты проверки. Это ровно тот ответ, по которому OBS включает кодировщики.
/// None — утилиты нет (OBS не установлен или другая версия).
fn obs_supports(kind: &str) -> Option<bool> {
    let dir = OBS_DIR.lock().unwrap().clone()?;
    let exe = dir.join("bin").join("64bit").join(format!("obs-{kind}-test.exe"));
    if !exe.exists() {
        return None;
    }
    let out = Command::new(&exe).current_dir(exe.parent()?).creation_flags(NO_WINDOW).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    Some(match kind {
        "nvenc" => text.contains("nvenc_supported=true"),
        "qsv" => text.contains("is_intel=true"),
        // Для AMD нужен адаптер, у которого одновременно is_amd и supports_avc.
        _ => text
            .split('[')
            .any(|section| section.contains("is_amd=true") && section.contains("supports_avc=true")),
    })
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

fn system_tool(name: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

fn sha256_file(p: &PathBuf) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Скачивает ffmpeg, сверяет контрольную сумму и распаковывает ffmpeg.exe и ffprobe.exe.
/// Использует curl и tar, которые входят в Windows 10 и новее.
pub fn install() -> Result<()> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let zip = d.join("ffmpeg.zip");
    let curl = |args: &[&str]| -> Result<std::process::Output> {
        Command::new(system_tool("curl.exe"))
            .args(["-L", "--fail", "--silent", "--show-error"])
            .args(args)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| anyhow!("не удалось запустить curl: {e}"))
    };

    let out = curl(&["-o", &zip.to_string_lossy(), URL])?;
    if !out.status.success() {
        bail!("загрузка не удалась: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let sum = curl(&[&format!("{URL}.sha256")])?;
    let expected = String::from_utf8_lossy(&sum.stdout).trim().to_lowercase();
    let actual = sha256_file(&zip)?;
    if !sum.status.success() || expected.len() != 64 || expected != actual {
        let _ = std::fs::remove_file(&zip);
        bail!("контрольная сумма загруженного файла не совпала");
    }

    let tar = Command::new(system_tool("tar.exe"))
        .args(["-xf", &zip.to_string_lossy(), "-C", &d.to_string_lossy()])
        .args(["--strip-components=2", "*/bin/ffmpeg.exe", "*/bin/ffprobe.exe"])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| anyhow!("не удалось запустить tar: {e}"))?;
    let _ = std::fs::remove_file(&zip);
    if !tar.status.success() || !available() {
        bail!("распаковка не удалась: {}", String::from_utf8_lossy(&tar.stderr).trim());
    }
    Ok(())
}
