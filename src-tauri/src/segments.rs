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
    /// Длительность видео в секундах.
    pub dur: f64,
    /// Сколько реального времени покрывает сегмент, в секундах. Обычно равно dur; больше,
    /// если кодировщик терял кадры и минута видео писалась дольше минуты.
    pub span: f64,
    pub size: u64,
}

/// Как сжимать клип при сохранении.
pub struct Compress {
    /// Предельный размер файла в мегабайтах.
    pub max_mb: f64,
    /// Кодировщики в порядке попыток: "nvenc", "amf", "qsv", "x264".
    pub encoders: Vec<String>,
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

/// Сохранённый клип для списка в окне.
#[derive(Serialize, Clone, Debug)]
pub struct Clip {
    pub path: String,
    /// Что писалось: название игры из имени файла.
    pub game: String,
    /// Момент, с которого начинается клип, мс Unix.
    pub start_ms: i64,
    pub dur: f64,
    pub size: u64,
}

/// Разбирает имя файла клипа "<игра> ГГГГ-ММ-ДД ЧЧ-ММ-СС[ (n)].mp4" на игру и момент начала.
fn parse_clip_name(stem: &str) -> Option<(String, i64)> {
    let b = stem.as_bytes();
    let is_date = |i: usize| {
        b.len() >= i + 19
            && b[i..i + 19].iter().enumerate().all(|(k, c)| match k {
                4 | 7 | 13 | 16 => *c == b'-',
                10 => *c == b' ',
                _ => c.is_ascii_digit(),
            })
    };
    let at = (0..b.len()).rev().find(|i| stem.is_char_boundary(*i) && is_date(*i))?;
    let ndt = NaiveDateTime::parse_from_str(&stem[at..at + 19], "%Y-%m-%d %H-%M-%S").ok()?;
    let ms = Local.from_local_datetime(&ndt).earliest()?.timestamp_millis();
    Some((stem[..at].trim().to_string(), ms))
}

/// Клипы в папке, новые сверху.
pub fn clips(dir: &str, cache: &ProbeCache) -> Vec<Clip> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("mp4") {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let modified = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let (game, start_ms) = parse_clip_name(&stem).unwrap_or((stem.clone(), modified));
        let key = path.to_string_lossy().into_owned();
        let known = cache.lock().unwrap().get(&key).copied();
        let dur = match known {
            Some((size, dur)) if size == md.len() => dur,
            _ => {
                let d = probe(&path).unwrap_or(0.0);
                if d > 0.0 {
                    cache.lock().unwrap().insert(key.clone(), (md.len(), d));
                }
                d
            }
        };
        out.push(Clip { path: key, game: if game == "Clip" { String::new() } else { game }, start_ms, dur, size: md.len() });
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.start_ms));
    out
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
/// `sessions` — сеансы записи (начало, конец): по ним видно, какие сегменты шли подряд.
pub fn list(dir: &str, cache: &ProbeCache, recording: bool, sessions: &[(i64, i64)]) -> Vec<Segment> {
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
            out.push(Segment { path: key, start_ms: e.start_ms, dur, span: dur, size: e.size });
        }
    }
    // Реальное время сегмента. Внутри одного сеанса записи файлы идут вплотную, поэтому
    // сегмент длится до начала следующего, а последний — до конца сеанса. Так потеря кадров
    // не превращается на таймлайне в ложные разрывы.
    let session_of = |ms: i64| sessions.iter().position(|(a, b)| ms >= a - 2500 && ms <= b + 2500);
    for i in 0..out.len() {
        let Some(k) = session_of(out[i].start_ms) else { continue };
        let end = match out.get(i + 1) {
            Some(next) if session_of(next.start_ms) == Some(k) => next.start_ms,
            _ => sessions[k].1,
        };
        let real = (end - out[i].start_ms) as f64 / 1000.0;
        // Правка применяется только в разумных пределах: до четырёх длительностей видео.
        if real > out[i].dur && real <= out[i].dur * 4.0 {
            out[i].span = real;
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

/// Параметры ffmpeg для кодировщика при сжатии клипа.
fn encoder_args(kind: &str) -> Vec<&'static str> {
    match kind {
        "nvenc" => vec!["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr"],
        "amf" => vec!["-c:v", "h264_amf", "-quality", "balanced", "-rc", "vbr_peak"],
        "qsv" => vec!["-c:v", "h264_qsv", "-preset", "medium"],
        _ => vec!["-c:v", "libx264", "-preset", "veryfast"],
    }
}

/// Вырезает отрезок [start_ms, end_ms] и возвращает путь к клипу. Без `compress` клип
/// копируется как есть, с ним — перекодируется так, чтобы уложиться в заданный размер.
pub fn export(
    segs: &[Segment],
    start_ms: i64,
    end_ms: i64,
    clips_dir: &str,
    compress: Option<Compress>,
    // Начало имени файла: название игры или "Clip".
    name: &str,
) -> Result<String> {
    if end_ms - start_ms < 500 {
        bail!("отрезок слишком короткий");
    }
    let end_of = |s: &Segment| s.start_ms + (s.span * 1000.0) as i64;
    let used: Vec<&Segment> = segs.iter().filter(|s| s.start_ms < end_ms && end_of(s) > start_ms).collect();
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
    // Момент реального времени переводится в положение внутри файла с учётом потерянных кадров.
    let mut seconds = 0.0;
    for s in &used {
        let at = |ms: i64| ((ms - s.start_ms) as f64 / 1000.0 * (s.dur / s.span)).clamp(0.0, s.dur);
        let (from, to) = (at(start_ms.max(s.start_ms)), at(end_ms.min(end_of(s))));
        seconds += (to - from).max(0.0);
        list.push_str(&format!("file '{}'\n", s.path.replace('\\', "/").replace('\'', "'\\''")));
        if start_ms > s.start_ms {
            list.push_str(&format!("inpoint {from:.3}\n"));
        }
        if end_ms < end_of(s) {
            list.push_str(&format!("outpoint {to:.3}\n"));
        }
    }
    std::fs::write(&list_path, list)?;
    let stamp = Local.timestamp_millis_opt(start_ms).single().unwrap_or_else(Local::now);
    let mut out = PathBuf::from(clips_dir).join(format!("{name} {}.mp4", stamp.format("%Y-%m-%d %H-%M-%S")));
    let mut n = 2;
    while out.exists() {
        out = PathBuf::from(clips_dir).join(format!("{name} {} ({n}).mp4", stamp.format("%Y-%m-%d %H-%M-%S")));
        n += 1;
    }

    let run = |video: &[String]| {
        Command::new(crate::tools::path("ffmpeg"))
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "concat", "-safe", "0", "-i"])
            .arg(&list_path)
            .args(video)
            .args(["-movflags", "+faststart"])
            .arg(&out)
            .creation_flags(NO_WINDOW)
            .output()
    };
    let res = match &compress {
        None => run(&["-c", "copy", "-avoid_negative_ts", "make_zero"].map(String::from)),
        Some(c) => {
            // Битрейт видео — то, что остаётся от размера после звука, с запасом 6%.
            const AUDIO_KBPS: f64 = 128.0;
            let kbps = (c.max_mb * 8192.0 * 0.94 / seconds.max(1.0) - AUDIO_KBPS).floor();
            if kbps < 300.0 {
                let _ = std::fs::remove_file(&list_path);
                bail!("отрезок слишком длинный для {} МБ: выбери размер больше или отрезок короче", c.max_mb);
            }
            // При малом битрейте картинка уменьшается, иначе она рассыплется на квадраты.
            let filter = if kbps < 1500.0 {
                Some("scale=-2:720,fps=30")
            } else if kbps < 5000.0 {
                Some("scale=-2:1080")
            } else {
                None
            };
            let args_for = |kind: &str| {
                let mut a: Vec<String> = encoder_args(kind).into_iter().map(String::from).collect();
                a.extend([
                    "-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{kbps}k"),
                    "-bufsize".into(), format!("{}k", kbps * 2.0), "-pix_fmt".into(), "yuv420p".into(),
                ]);
                if let Some(f) = filter {
                    a.extend(["-vf".into(), f.into()]);
                }
                a.extend(["-c:a".into(), "aac".into(), "-b:a".into(), format!("{AUDIO_KBPS}k")]);
                a
            };
            // Кодировщики пробуются по очереди: аппаратный может быть занят игрой или не
            // принять такой кадр, тогда берётся следующий, в конце — процессор.
            let mut last = run(&args_for(c.encoders.first().map(String::as_str).unwrap_or("x264")));
            for kind in c.encoders.iter().skip(1) {
                if matches!(&last, Ok(r) if r.status.success() && out.exists()) {
                    break;
                }
                let _ = std::fs::remove_file(&out);
                last = run(&args_for(kind));
            }
            last
        }
    };
    let _ = std::fs::remove_file(&list_path);
    let res = res.map_err(|e| anyhow!("не удалось запустить ffmpeg: {e}"))?;
    if !res.status.success() || !out.exists() {
        let _ = std::fs::remove_file(&out);
        bail!("ffmpeg: {}", String::from_utf8_lossy(&res.stderr).trim());
    }
    Ok(out.to_string_lossy().into_owned())
}
