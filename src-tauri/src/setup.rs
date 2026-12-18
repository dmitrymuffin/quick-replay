//! Подготовка при первом запуске: скачивание и установка OBS Studio и ffmpeg
//! с отчётом о ходе для окна программы.

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NO_WINDOW: u32 = 0x0800_0000;
const FFMPEG_URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
const FFMPEG_RELEASE_API: &str = "https://api.github.com/repos/GyanD/codexffmpeg/releases/latest";
const OBS_RELEASE_API: &str = "https://api.github.com/repos/obsproject/obs-studio/releases/latest";

/// Ход подготовки, который показывает окно.
#[derive(Clone, Serialize, Default)]
pub struct Progress {
    /// Что происходит сейчас, одной короткой фразой.
    pub step: String,
    pub done: u64,
    pub total: u64,
    pub running: bool,
    pub error: Option<String>,
}

pub type Shared = Arc<Mutex<Progress>>;

fn system_tool(name: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

fn curl(args: &[&str]) -> Result<std::process::Output> {
    Command::new(system_tool("curl.exe"))
        .args(["-L", "--fail", "--silent", "--show-error"])
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| anyhow!("не удалось запустить curl: {e}"))
}

fn sha256_file(p: &Path) -> Result<String> {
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

fn set(p: &Shared, step: &str, total: u64) {
    let mut g = p.lock().unwrap();
    g.step = step.to_string();
    g.done = 0;
    g.total = total;
}

/// Размер файла по адресу (после всех переадресаций). 0, если сервер его не сообщает.
fn remote_size(url: &str) -> u64 {
    let Ok(out) = Command::new(system_tool("curl.exe"))
        .args(["-sIL", "--max-time", "25", url])
        .creation_flags(NO_WINDOW)
        .output()
    else {
        return 0;
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<u64>().ok()))
        .last()
        .unwrap_or(0)
}

/// Скачивает файл. Ход считается по размеру файла на диске, пока curl его дописывает.
fn download(url: &str, dest: &Path, p: &Shared) -> Result<()> {
    let _ = std::fs::remove_file(dest);
    let mut child = Command::new(system_tool("curl.exe"))
        // Если соединение не устанавливается или скорость минуту держится ниже 1 КБ/с,
        // curl прекращает попытку, а не висит бесконечно.
        .args(["-L", "--fail", "--silent", "--show-error", "--retry", "2"])
        .args(["--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60", "-o"])
        .arg(dest)
        .arg(url)
        .creation_flags(NO_WINDOW)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("не удалось запустить curl: {e}"))?;
    loop {
        if let Some(status) = child.try_wait()? {
            if let Ok(md) = std::fs::metadata(dest) {
                p.lock().unwrap().done = md.len();
            }
            if !status.success() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                let _ = std::fs::remove_file(dest);
                let err = err.trim();
                // Номера ошибок curl: 23 — не записать файл, остальные перечисленные — связь.
                if err.contains("(23)") {
                    bail!("не хватает места на диске или нельзя писать в папку загрузки ({err})");
                }
                if ["(6)", "(7)", "(28)", "(35)", "(56)", "(60)"].iter().any(|c| err.contains(c)) {
                    bail!("нет связи с сервером загрузки. Проверь интернет, VPN и антивирус ({err})");
                }
                bail!("загрузка не удалась: {err}");
            }
            return Ok(());
        }
        if let Ok(md) = std::fs::metadata(dest) {
            p.lock().unwrap().done = md.len();
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Скачивает ffmpeg, сверяет контрольную сумму и распаковывает ffmpeg.exe и ffprobe.exe
/// в папку рядом с настройками. Нужны curl и tar, которые входят в Windows 10 и новее.
pub fn install_ffmpeg(p: &Shared) -> Result<()> {
    let dir = crate::tools::dir();
    std::fs::create_dir_all(&dir)?;
    let zip = dir.join("ffmpeg.zip");
    // Та же сборка лежит в двух местах. GitHub отдаёт её в десятки раз быстрее, чем сайт
    // автора, поэтому он первый; сайт остаётся запасным.
    let expected = match release_asset(FFMPEG_RELEASE_API, |n| n.ends_with("essentials_build.zip")) {
        Ok((url, size, Some(digest))) => {
            set(p, "Скачиваю ffmpeg", size);
            download(&url, &zip, p)?;
            digest
        }
        _ => {
            set(p, "Скачиваю ffmpeg", remote_size(FFMPEG_URL));
            download(FFMPEG_URL, &zip, p)?;
            let sum = curl(&["--max-time", "30", &format!("{FFMPEG_URL}.sha256")])?;
            String::from_utf8_lossy(&sum.stdout).trim().to_lowercase()
        }
    };

    set(p, "Проверяю ffmpeg", 0);
    if expected.len() != 64 || expected != sha256_file(&zip)? {
        let _ = std::fs::remove_file(&zip);
        bail!("контрольная сумма ffmpeg не совпала");
    }

    set(p, "Распаковываю ffmpeg", 0);
    let tar = Command::new(system_tool("tar.exe"))
        .args(["-xf", &zip.to_string_lossy(), "-C", &dir.to_string_lossy()])
        .args(["--strip-components=2", "*/bin/ffmpeg.exe", "*/bin/ffprobe.exe"])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| anyhow!("не удалось запустить tar: {e}"))?;
    let _ = std::fs::remove_file(&zip);
    if !tar.status.success() || !crate::tools::available() {
        bail!("не удалось распаковать ffmpeg: {}", String::from_utf8_lossy(&tar.stderr).trim());
    }
    Ok(())
}

/// Файл из последнего релиза на GitHub: адрес, размер и контрольная сумма.
/// `pick` выбирает нужный файл по имени.
fn release_asset(api: &str, pick: impl Fn(&str) -> bool) -> Result<(String, u64, Option<String>)> {
    let out = curl(&["--max-time", "25", api])?;
    if !out.status.success() {
        bail!("GitHub не ответил. Проверь интернет, VPN и антивирус");
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| pick(x["name"].as_str().unwrap_or(""))))
        .ok_or_else(|| anyhow!("в релизе нет нужного файла"))?;
    let url = asset["browser_download_url"].as_str().ok_or_else(|| anyhow!("нет адреса файла"))?;
    let digest = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|s| s.to_lowercase());
    Ok((url.to_string(), asset["size"].as_u64().unwrap_or(0), digest))
}

/// Скачивает официальный установщик OBS и сверяет контрольную сумму. Возвращает путь к файлу.
pub fn download_obs(p: &Shared) -> Result<PathBuf> {
    set(p, "Ищу последнюю версию OBS", 0);
    let (url, size, digest) =
        release_asset(OBS_RELEASE_API, |n| n.contains("Windows-x64") && n.ends_with("Installer.exe"))
            .map_err(|e| anyhow!("не удалось узнать последнюю версию OBS: {e}"))?;
    let file = std::env::temp_dir().join("quick-replay-obs-installer.exe");
    set(p, "Скачиваю OBS Studio", size);
    download(&url, &file, p)?;
    if let Some(expected) = digest {
        set(p, "Проверяю OBS Studio", 0);
        if sha256_file(&file)? != expected {
            let _ = std::fs::remove_file(&file);
            bail!("контрольная сумма установщика OBS не совпала");
        }
    }
    Ok(file)
}

/// Скачивает и ставит OBS. Установка идёт без окон, но Windows спросит разрешение:
/// OBS ставится в Program Files.
pub fn install_obs(p: &Shared) -> Result<()> {
    // Поверх работающего OBS установщик не ставит. Сами его не закрываем: в нём может идти чужая запись.
    if crate::engine::obs_running() {
        bail!("OBS сейчас открыт. Закрой его (значок в трее → «Выход») и нажми «Повторить»");
    }
    let file = download_obs(p)?;
    set(p, "Устанавливаю OBS Studio — разрешите в окне Windows", 0);
    // Повышение прав делается через PowerShell: он показывает запрос Windows и ждёт конца установки.
    let script = format!(
        "$p = Start-Process -FilePath '{}' -ArgumentList '/S' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
        file.to_string_lossy().replace('\'', "''")
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| anyhow!("не удалось запустить установку OBS: {e}"))?;
    let _ = std::fs::remove_file(&file);
    if crate::obs::usable_dir("").0.is_none() {
        if out.status.success() {
            bail!("установка OBS завершилась, но программа не найдена");
        }
        crate::tools::log(&format!(
            "установщик OBS: код {:?}, {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
        bail!("установка OBS отменена или не удалась. Повтори или поставь OBS с сайта obsproject.com");
    }
    Ok(())
}
