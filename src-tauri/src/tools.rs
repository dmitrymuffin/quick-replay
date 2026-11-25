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
