//! Кэш сегментов записи: список, длительности, очистка и вырезка клипов.

use anyhow::{anyhow, bail, Result};
use chrono::{Local, NaiveDateTime, TimeZone};
use serde::Serialize;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Serialize, Clone, Debug)]
pub struct Segment {
    pub path: String,
    /// Начало сегмента, миллисекунды Unix.
    pub start_ms: i64,
    /// Длительность в секундах.
    pub dur: f64,
    pub size: u64,
}

/// Длительности уже измеренных файлов: путь -> (размер, секунды).
pub type ProbeCache = Mutex<HashMap<String, (u64, f64)>>;

fn probe_cache_path() -> PathBuf {
    crate::config::path().with_file_name("durations.json")
}

/// Длительности, измеренные в прошлые запуски.
pub fn load_probe_cache() -> HashMap<String, (u64, f64)> {
    std::fs::read_to_string(probe_cache_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Сохраняет длительности существующих сегментов; записи об удалённых файлах отбрасываются.
pub fn save_probe_cache(cache: &ProbeCache, existing: &[Segment]) {
    let mut c = cache.lock().unwrap();
    if c.len() > existing.len() + 50 {
        let alive: std::collections::HashSet<&str> = existing.iter().map(|s| s.path.as_str()).collect();
        c.retain(|k, _| alive.contains(k.as_str()));
    }
    let _ = std::fs::write(probe_cache_path(), serde_json::to_string(&*c).unwrap_or_default());
}

struct Entry {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    start_ms: i64,
}

fn start_from_name(p: &Path) -> Option<i64> {
    let stem = p.file_stem()?.to_str()?;
    let ndt = NaiveDateTime::parse_from_str(stem.get(..19)?, "%Y-%m-%d %H-%M-%S").ok()?;
    Some(Local.from_local_datetime(&ndt).earliest()?.timestamp_millis())
}

fn scan(dir: &str) -> Vec<Entry> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return v };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("mp4") {
            continue;
        }
        let (Ok(md), Some(named)) = (e.metadata(), start_from_name(&path)) else { continue };
        // Имя файла даёт начало с точностью до секунды, время создания файла — до миллисекунд.
        let created = md
            .created()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        let start_ms = match created {
            Some(c) if (c - named).abs() < 2500 => c,
            _ => named,
        };
        v.push(Entry {
            path,
            size: md.len(),
            modified: md.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            start_ms,
        });
    }
    v.sort_by_key(|e| e.start_ms);
    v
}

fn probe(path: &Path) -> Option<f64> {
    let out = Command::new(crate::tools::path("ffprobe"))
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    let d: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    (d > 0.0).then_some(d)
}

/// Готовые сегменты по порядку. Файл, который OBS ещё пишет, пропускается.
pub fn list(dir: &str, cache: &ProbeCache, recording: bool) -> Vec<Segment> {
    let mut entries = scan(dir);
    if recording {
        entries.pop();
    }
    let mut out = vec![];
    let last = entries.len().saturating_sub(1);
    for (i, e) in entries.into_iter().enumerate() {
        // После остановки записи последний файл OBS ещё мгновение дописывает.
        if !recording && i == last && e.modified.elapsed().map(|d| d.as_millis() < 400).unwrap_or(true) {
            continue;
        }
        let key = e.path.to_string_lossy().into_owned();
        let known = cache.lock().unwrap().get(&key).copied();
        let dur = match known {
            Some((size, dur)) if size == e.size => Some(dur),
            _ => {
                let d = probe(&e.path);
                if let Some(d) = d {
                    cache.lock().unwrap().insert(key.clone(), (e.size, d));
                }
                d
            }
        };
        if let Some(dur) = dur {
            out.push(Segment { path: key, start_ms: e.start_ms, dur, size: e.size });
        }
    }
    out
}

/// Удаляет самые старые сегменты сверх лимита по объёму и возрасту. Самый новый не трогает.
pub fn evict(dir: &str, max_gb: f64, max_hours: f64) {
    let entries = scan(dir);
    if entries.len() < 2 {
        return;
    }
    let limit = (max_gb * 1024.0 * 1024.0 * 1024.0) as u64;
    let oldest_ok = Local::now().timestamp_millis() - (max_hours * 3_600_000.0) as i64;
    let mut total: u64 = entries.iter().map(|e| e.size).sum();
    for e in &entries[..entries.len() - 1] {
        if total <= limit && e.start_ms >= oldest_ok {
            break;
        }
        if std::fs::remove_file(&e.path).is_ok() {
            total = total.saturating_sub(e.size);
        }
    }
}

/// Вырезает отрезок [start_ms, end_ms] без перекодирования и возвращает путь к клипу.
pub fn export(segs: &[Segment], start_ms: i64, end_ms: i64, clips_dir: &str) -> Result<String> {
    if end_ms - start_ms < 500 {
        bail!("отрезок слишком короткий");
    }
    let used: Vec<&Segment> = segs
        .iter()
        .filter(|s| s.start_ms < end_ms && s.start_ms + (s.dur * 1000.0) as i64 > start_ms)
        .collect();
    if used.is_empty() {
        bail!("в этом отрезке нет записи");
    }
    std::fs::create_dir_all(clips_dir)?;

    let list_path = std::env::temp_dir().join(format!(
        "quick-replay-{}-{}.txt",
        std::process::id(),
        Local::now().timestamp_millis()
    ));
    let mut list = String::new();
    // Границы задаются внутри файлов: разрывы между сессиями в клип не попадают.
    for s in &used {
        list.push_str(&format!("file '{}'\n", s.path.replace('\\', "/").replace('\'', "'\\''")));
        if start_ms > s.start_ms {
            list.push_str(&format!("inpoint {:.3}\n", (start_ms - s.start_ms) as f64 / 1000.0));
        }
        if end_ms < s.start_ms + (s.dur * 1000.0) as i64 {
            list.push_str(&format!("outpoint {:.3}\n", (end_ms - s.start_ms) as f64 / 1000.0));
        }
    }
    std::fs::write(&list_path, list)?;
    let stamp = Local.timestamp_millis_opt(start_ms).single().unwrap_or_else(Local::now);
    let mut out = PathBuf::from(clips_dir).join(format!("Clip {}.mp4", stamp.format("%Y-%m-%d %H-%M-%S")));
    let mut n = 2;
    while out.exists() {
        out = PathBuf::from(clips_dir).join(format!("Clip {} ({n}).mp4", stamp.format("%Y-%m-%d %H-%M-%S")));
        n += 1;
    }

    let res = Command::new(crate::tools::path("ffmpeg"))
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "concat", "-safe", "0", "-i"])
        .arg(&list_path)
        .args(["-c", "copy", "-avoid_negative_ts", "make_zero", "-movflags", "+faststart"])
        .arg(&out)
        .creation_flags(NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&list_path);
    let res = res.map_err(|e| anyhow!("не удалось запустить ffmpeg: {e}"))?;
    if !res.status.success() || !out.exists() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&res.stderr).trim());
    }
    Ok(out.to_string_lossy().into_owned())
}
