//! Минимальный синхронный клиент obs-websocket v5 и настройка OBS под приложение.

use crate::config::Config;
use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

pub const PROFILE: &str = "Quick Replay";
/// Папка профиля на диске: OBS заменяет пробелы в имени на подчёркивания.
const PROFILE_DIR: &str = "Quick_Replay";
pub const COLLECTION: &str = "Quick Replay";
pub const SCENE_DISPLAY: &str = "Replay Display";
pub const SCENE_GAME: &str = "Replay Game";
/// Пустая сцена для простоя: источники захвата на ней не работают и не грузят систему.
pub const SCENE_IDLE: &str = "Replay Idle";
pub const IN_MONITOR: &str = "Replay Monitor";
pub const IN_GAME: &str = "Replay Game Capture";
pub const IN_AUDIO: &str = "Replay Desktop Audio";
pub const IN_MIC: &str = "Replay Mic";

pub struct Obs {
    ws: WebSocket<TcpStream>,
    n: u64,
    /// Соединение потеряно, клиент нужно пересоздать.
    pub broken: bool,
}

fn b64(d: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(d)
}

fn obs_dir() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata).join("obs-studio")
}

/// Папка, куда установлен OBS (в ней лежит bin\64bit\obs64.exe).
/// Порядок поиска: путь из настроек, запись установщика в реестре, стандартная папка.
pub fn install_dir(custom: &str) -> Option<PathBuf> {
    let has_exe = |p: &PathBuf| p.join("bin").join("64bit").join("obs64.exe").exists();
    let mut candidates: Vec<PathBuf> = vec![];
    if !custom.trim().is_empty() {
        candidates.push(PathBuf::from(custom.trim()));
    }
    for wow32 in [true, false] {
        if let Some(p) = crate::win::reg_default("SOFTWARE\\OBS Studio", wow32) {
            candidates.push(PathBuf::from(p));
        }
    }
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    candidates.push(PathBuf::from(pf).join("obs-studio"));
    candidates.into_iter().find(has_exe)
}

/// С какой версии OBS работает программа. Запись идёт в формате и кодировщиком NVIDIA,
/// которые есть только с 31-й; более старый OBS программа предлагает обновить.
pub const MIN_VERSION: u32 = 31;

/// Старший номер версии установленного OBS.
pub fn version(dir: &std::path::Path) -> Option<u32> {
    let exe = dir.join("bin").join("64bit").join("obs64.exe");
    crate::win::file_version_major(&exe.to_string_lossy())
}

/// Наименьшая допустимая версия. Для проверки окна её можно поднять переменной
/// QUICK_REPLAY_OBS_MIN, чтобы установленный OBS считался устаревшим.
fn min_version() -> u32 {
    std::env::var("QUICK_REPLAY_OBS_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(MIN_VERSION)
}

/// Папка OBS, с которым программа может работать. Слишком старый OBS не подходит:
/// тогда возвращается None, а второй элемент — найденная версия.
pub fn usable_dir(custom: &str) -> (Option<PathBuf>, Option<u32>) {
    let Some(dir) = install_dir(custom) else { return (None, None) };
    match version(&dir) {
        // Версию прочитать не удалось: не мешаем, пусть OBS попробует запуститься.
        None => (Some(dir), None),
        Some(v) if v >= min_version() => (Some(dir), None),
        Some(v) => (None, Some(v)),
    }
}

fn ws_config_path() -> PathBuf {
    obs_dir().join("plugin_config").join("obs-websocket").join("config.json")
}

/// Включает сервер websocket в настройках OBS. Вызывается, только пока OBS не запущен:
/// работающий OBS перезаписал бы файл. Возвращает true, если файл был изменён.
pub fn enable_websocket() -> Result<bool> {
    let path = ws_config_path();
    let mut v: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_else(|| json!({ "alerts_enabled": false, "first_load": false, "server_port": 4455 }));
    let mut changed = false;
    if v["server_enabled"].as_bool() != Some(true) {
        v["server_enabled"] = json!(true);
        changed = true;
    }
    // Без пароля сервер был бы открыт любому процессу на компьютере.
    if v["server_password"].as_str().unwrap_or("").is_empty() {
        let seed = format!(
            "{:?}{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH),
            std::process::id()
        );
        let hash = Sha256::digest(seed.as_bytes());
        v["server_password"] = json!(hash.iter().take(12).map(|b| format!("{b:02x}")).collect::<String>());
        changed = true;
    }
    if v["auth_required"].as_bool() != Some(true) {
        v["auth_required"] = json!(true);
        changed = true;
    }
    if changed {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(&v)?)?;
    }
    Ok(changed)
}

/// Самый свежий журнал OBS: путь и текст.
pub fn newest_log() -> Option<(PathBuf, String)> {
    let rd = std::fs::read_dir(obs_dir().join("logs")).ok()?;
    let (_, path) = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)?;
    let bytes = std::fs::read(&path).ok()?;
    Some((path, String::from_utf8_lossy(&bytes).into_owned()))
}

fn last_lines(text: &str, n: usize) -> Vec<&str> {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(n)..].to_vec()
}

/// Говорит ли конец журнала OBS, что он не смог создать файл записи.
pub fn cannot_open_file() -> bool {
    newest_log().map(|(_, t)| last_lines(&t, 6).iter().any(|l| l.contains("Unable to open file"))).unwrap_or(false)
}

/// Последняя жалоба в тексте журнала OBS, без отметки времени.
fn complaint_in(text: &str) -> Option<String> {
    const WORDS: [&str; 7] = ["unable to", "failed", "error", "could not", "unsupported", "not supported", "cannot"];
    let line = last_lines(text, 25).into_iter().rev().find(|l| {
        let low = l.to_lowercase();
        // Строки про уже настроенный кодировщик бывают при любом повторе и ни о чём не говорят.
        WORDS.iter().any(|w| low.contains(w)) && !low.contains("after the encoder has been initialized")
    })?;
    let line = line.trim();
    let rest = match line.split_once(": ") {
        Some((stamp, rest)) if stamp.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '.') => rest,
        _ => line,
    };
    Some(rest.trim().chars().take(180).collect())
}

/// Что сам OBS написал о причине сбоя. Пусто, если он ничего не написал.
pub fn complaint() -> Option<String> {
    complaint_in(&newest_log()?.1)
}

/// Какой журнал OBS и сколько его строк уже переписано в наш.
static COPIED: std::sync::Mutex<Option<(PathBuf, usize)>> = std::sync::Mutex::new(None);

/// Дописывает в журнал программы последние строки журнала OBS: по ним видно, почему он
/// не начал запись или завис. Уже переписанные строки не повторяются.
pub fn log_tail(lines: usize) {
    let Some((path, text)) = newest_log() else { return };
    let total = text.lines().count();
    let mut copied = COPIED.lock().unwrap();
    let seen = copied.as_ref().filter(|(p, n)| *p == path && *n <= total).map(|(_, n)| *n).unwrap_or(0);
    for line in text.lines().skip(seen.max(total.saturating_sub(lines))) {
        crate::tools::log(&format!("    OBS: {}", line.chars().take(200).collect::<String>()));
    }
    *copied = Some((path, total));
}

/// OBS, который ещё ни разу не запускался, при первом старте показывает мастер автонастройки.
/// В трее его не видно, а запись он задерживает. Отмечаем первый запуск как состоявшийся.
/// Существующие настройки OBS не трогаются.
pub fn suppress_first_run() {
    let dir = obs_dir();
    if dir.join("user.ini").exists() || dir.join("global.ini").exists() {
        return;
    }
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join("user.ini"), "[General]\nFirstRun=true\n");
        crate::tools::log("OBS запускается впервые: мастер автонастройки отключён");
    }
}

/// Включён ли websocket в сохранённых настройках OBS.
pub fn websocket_enabled() -> bool {
    std::fs::read_to_string(ws_config_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .map(|v| v["server_enabled"].as_bool() == Some(true))
        .unwrap_or(false)
}

// ---------- профиль пользователя ----------
// Приложение работает в своём профиле и коллекции сцен. Чтобы не мешать тем, кто пользуется
// OBS сам, оно запоминает, что было выбрано у пользователя, и возвращает это обратно.

fn user_state_path() -> PathBuf {
    crate::config::path().with_file_name("obs_user.json")
}

fn remember_user(key: &str, name: &str) {
    let path = user_state_path();
    let mut v: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}));
    if v[key].as_str() != Some(name) {
        v[key] = json!(name);
        let _ = std::fs::write(&path, v.to_string());
    }
}

/// Возвращает в OBS профиль и коллекцию сцен, которые были у пользователя до нас.
pub fn restore_user(obs: &mut Obs) -> Result<()> {
    let v: Value = std::fs::read_to_string(user_state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    if let Some(name) = v["collection"].as_str() {
        let cl = obs.call("GetSceneCollectionList", json!({}))?;
        if cl["currentSceneCollectionName"].as_str() == Some(COLLECTION)
            && strings(&cl["sceneCollections"]).iter().any(|s| s == name)
        {
            obs.call("SetCurrentSceneCollection", json!({ "sceneCollectionName": name }))?;
            std::thread::sleep(Duration::from_millis(700));
        }
    }
    if let Some(name) = v["profile"].as_str() {
        let pl = obs.call("GetProfileList", json!({}))?;
        if pl["currentProfileName"].as_str() == Some(PROFILE)
            && strings(&pl["profiles"]).iter().any(|s| s == name)
        {
            obs.call("SetCurrentProfile", json!({ "profileName": name }))?;
            std::thread::sleep(Duration::from_millis(700));
        }
    }
    Ok(())
}

/// Порт, на котором OBS ждёт команды.
pub fn ws_port() -> u16 {
    ws_settings().0
}

/// Отвечает ли кто-нибудь на этом порту. Имеет смысл, когда OBS не запущен.
pub fn port_busy(port: u16) -> bool {
    TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)).is_ok()
}

fn ws_settings() -> (u16, String) {
    let p = ws_config_path();
    let v: Value = std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(Value::Null);
    let port = v["server_port"].as_u64().unwrap_or(4455) as u16;
    let pass = v["server_password"].as_str().unwrap_or("").to_string();
    (port, pass)
}

impl Obs {
    pub fn connect() -> Result<Self> {
        let (port, pass) = ws_settings();
        let addr = format!("127.0.0.1:{port}");
        let stream = TcpStream::connect_timeout(&addr.parse()?, Duration::from_millis(1500))?;
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let (ws, _) = tungstenite::client(format!("ws://{addr}"), stream)
            .map_err(|e| anyhow!("handshake: {e}"))?;
        let mut obs = Obs { ws, n: 0, broken: false };

        let hello = obs.read()?;
        let mut ident = json!({ "rpcVersion": 1, "eventSubscriptions": 0 });
        if let Some(auth) = hello["d"].get("authentication") {
            let salt = auth["salt"].as_str().unwrap_or("");
            let challenge = auth["challenge"].as_str().unwrap_or("");
            let secret = b64(&Sha256::digest(format!("{pass}{salt}").as_bytes()));
            let answer = b64(&Sha256::digest(format!("{secret}{challenge}").as_bytes()));
            ident["authentication"] = json!(answer);
        }
        obs.send(&json!({ "op": 1, "d": ident }))?;
        let r = obs.read()?;
        if r["op"].as_i64() != Some(2) {
            bail!("OBS отклонил подключение");
        }
        Ok(obs)
    }

    fn send(&mut self, v: &Value) -> Result<()> {
        if let Err(e) = self.ws.send(Message::text(v.to_string())) {
            self.broken = true;
            bail!("OBS: {e}");
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Value> {
        loop {
            match self.ws.read() {
                Ok(Message::Text(t)) => return Ok(serde_json::from_str(t.as_str())?),
                Ok(Message::Close(_)) => {
                    self.broken = true;
                    bail!("OBS закрыл соединение");
                }
                Ok(_) => continue,
                Err(e) => {
                    self.broken = true;
                    bail!("OBS: {e}");
                }
            }
        }
    }

    /// Выполняет запрос. Код 207 (OBS не готов, например переключает профиль) повторяется.
    pub fn call(&mut self, ty: &str, data: Value) -> Result<Value> {
        for _ in 0..24 {
            self.n += 1;
            let id = self.n.to_string();
            self.send(&json!({
                "op": 6,
                "d": { "requestType": ty, "requestId": id, "requestData": data }
            }))?;
            let d = loop {
                let m = self.read()?;
                if m["op"].as_i64() == Some(7) && m["d"]["requestId"].as_str() == Some(&id) {
                    break m["d"].clone();
                }
            };
            let st = &d["requestStatus"];
            if st["result"].as_bool() == Some(true) {
                return Ok(d["responseData"].clone());
            }
            let code = st["code"].as_i64().unwrap_or(0);
            if code == 207 {
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            bail!("{ty}: {} (код {code})", st["comment"].as_str().unwrap_or("ошибка"));
        }
        bail!("{ty}: OBS не готов")
    }

    pub fn recording(&mut self) -> Result<bool> {
        Ok(self.call("GetRecordStatus", json!({}))?["outputActive"].as_bool().unwrap_or(false))
    }
}

/// Выбран ли сейчас в OBS профиль приложения.
pub fn is_ours(obs: &mut Obs) -> bool {
    obs.call("GetProfileList", json!({}))
        .map(|v| v["currentProfileName"].as_str() == Some(PROFILE))
        .unwrap_or(false)
}

/// Можно ли выгрузить OBS: он в нашем профиле и ничем не занят.
pub fn can_close(obs: &mut Obs) -> bool {
    let active = |obs: &mut Obs, req: &str| {
        obs.call(req, json!({})).map(|v| v["outputActive"].as_bool().unwrap_or(true)).unwrap_or(true)
    };
    let ours = obs
        .call("GetProfileList", json!({}))
        .map(|v| v["currentProfileName"].as_str() == Some(PROFILE))
        .unwrap_or(false);
    ours && !active(obs, "GetRecordStatus")
        && !active(obs, "GetStreamStatus")
        && !active(obs, "GetVirtualCamStatus")
}

/// Убирает метки незавершённого сеанса, чтобы OBS после принудительной выгрузки
/// не спрашивал про безопасный режим.
pub fn clear_sentinel() {
    if let Ok(rd) = std::fs::read_dir(obs_dir().join(".sentinel")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("run_") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x[key].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

/// Идентификатор кодировщика в OBS и его настройки для вида "nvenc", "amf", "qsv" или "x264".
/// Везде H.264 с ключевым кадром раз в секунду: это нужно для точной вырезки клипов.
fn encoder_spec(kind: &str, c: &Config) -> (&'static str, String) {
    let (b, max) = (c.bitrate_kbps, c.bitrate_kbps * 2);
    // Кодировщик уже не успевал за игрой, а заменить его нечем: самые лёгкие настройки.
    let light = c.overloaded.iter().any(|o| o == kind);
    let (id, settings) = match kind {
        "nvenc" => (
            "obs_nvenc_h264_tex",
            json!({ "rate_control": "VBR", "bitrate": b, "max_bitrate": max, "keyint_sec": 1,
                    "preset": if light { "p1" } else { "p5" }, "profile": "high",
                    "bf": if light { 0 } else { 2 }, "psycho_aq": !light, "lookahead": false }),
        ),
        "amf" => (
            "h264_texture_amf",
            json!({ "rate_control": "VBR", "bitrate": b, "keyint_sec": 1,
                    "preset": if light { "speed" } else { "balanced" }, "profile": "high",
                    "bf": if light { 0 } else { 2 } }),
        ),
        "qsv" => (
            "obs_qsv11_v2",
            json!({ "rate_control": "VBR", "bitrate": b, "max_bitrate": max, "keyint_sec": 1,
                    "target_usage": if light { "TU7" } else { "TU4" }, "profile": "high" }),
        ),
        _ => (
            "obs_x264",
            json!({ "rate_control": "VBR", "bitrate": b, "buffer_size": max, "keyint_sec": 1,
                    "preset": if light { "ultrafast" } else { "veryfast" },
                    "profile": if light { "baseline" } else { "high" } }),
        ),
    };
    (id, serde_json::to_string_pretty(&settings).unwrap())
}

/// Прописывает кодировщик прямо в файл нашего профиля. Нужно, пока OBS не запущен:
/// если в профиле остался кодировщик, которого на этой машине нет, OBS при загрузке
/// показывает модальный диалог и перестаёт отвечать на команды.
pub fn patch_profile_encoder(kind: &str, c: &Config) {
    let dir = obs_dir().join("basic").join("profiles").join(PROFILE_DIR);
    let ini = dir.join("basic.ini");
    let Ok(text) = std::fs::read_to_string(&ini) else { return };
    let (id, settings) = encoder_spec(kind, c);
    let mut in_adv = false;
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let t = line.trim();
            if t.starts_with('[') {
                in_adv = t == "[AdvOut]";
            }
            if in_adv && t.starts_with("RecEncoder=") && t != format!("RecEncoder={id}") {
                changed = true;
                return format!("RecEncoder={id}");
            }
            line.to_string()
        })
        .collect();
    if changed {
        let _ = std::fs::write(&ini, lines.join("\n") + "\n");
        let _ = std::fs::write(dir.join("recordEncoder.json"), settings);
    }
}

/// Размер кадра записи. Аппаратные кодировщики H.264 не принимают кадр больше 4096 точек
/// по стороне, поэтому сверхширокие экраны записываются уменьшенными.
fn output_size(w: i32, h: i32) -> (i32, i32) {
    let big = w.max(h);
    if big <= 4096 {
        return (w, h);
    }
    let k = 4096.0 / big as f64;
    let even = |v: i32| (((v as f64 * k) as i32) / 2 * 2).max(2);
    (even(w), even(h))
}

/// Создаёт и настраивает отдельный профиль и коллекцию сцен. Чужие профили не меняет.
pub fn setup(obs: &mut Obs, c: &Config, encoder: &str) -> Result<()> {
    let _ = std::fs::create_dir_all(&c.clips_dir);
    // Если в папку нельзя писать, запись не начнётся: говорим об этом сразу и понятно.
    if let Err(e) = crate::tools::can_write(&c.cache_dir) {
        bail!("в папку записи нельзя писать ({}): {e}. Выбери другую в настройках", c.cache_dir);
    }
    if obs.recording()? {
        bail!("в OBS уже идёт запись, настройка отложена");
    }

    // --- профиль
    let pl = obs.call("GetProfileList", json!({}))?;
    let cur = pl["currentProfileName"].as_str().unwrap_or("").to_string();
    let profiles = strings(&pl["profiles"]);
    if cur != PROFILE && !cur.is_empty() {
        remember_user("profile", &cur);
    }
    let mut changed = false;
    if !profiles.iter().any(|p| p == PROFILE) {
        obs.call("CreateProfile", json!({ "profileName": PROFILE }))?;
        changed = true;
        // OBS ещё дозаполняет новый профиль значениями по умолчанию.
        std::thread::sleep(Duration::from_millis(1500));
    } else if cur != PROFILE {
        obs.call("SetCurrentProfile", json!({ "profileName": PROFILE }))?;
        std::thread::sleep(Duration::from_millis(1500));
    }

    let (enc_id, enc) = encoder_spec(encoder, c);
    let (w, h) = crate::win::primary_size();
    let (ow, oh) = output_size(w, h);
    let (ow, oh) = (ow.to_string(), oh.to_string());
    let (w, h, fps, seg) = (w.to_string(), h.to_string(), c.fps.to_string(), c.segment_minutes.to_string());
    let params: Vec<(&str, &str, &str)> = vec![
        ("Output", "Mode", "Advanced"),
        ("Output", "FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
        ("AdvOut", "RecType", "Standard"),
        ("AdvOut", "RecFilePath", &c.cache_dir),
        ("AdvOut", "RecFormat2", "hybrid_mp4"),
        ("AdvOut", "RecEncoder", enc_id),
        ("AdvOut", "RecTracks", "1"),
        ("AdvOut", "RecSplitFile", "true"),
        ("AdvOut", "RecSplitFileType", "Time"),
        ("AdvOut", "RecSplitFileTime", &seg),
        ("AdvOut", "RecSplitFileResetTimestamps", "true"),
        ("Video", "BaseCX", &w),
        ("Video", "BaseCY", &h),
        ("Video", "OutputCX", &ow),
        ("Video", "OutputCY", &oh),
        ("Video", "FPSType", "1"),
        ("Video", "FPSInt", &fps),
    ];
    // Проходы повторяются, пока проверка не подтвердит, что все значения на месте.
    for pass in 0..4 {
        let mut dirty = false;
        for (cat, name, val) in &params {
            let g = obs.call(
                "GetProfileParameter",
                json!({ "parameterCategory": cat, "parameterName": name }),
            )?;
            if g["parameterValue"].as_str() != Some(val) {
                obs.call(
                    "SetProfileParameter",
                    json!({ "parameterCategory": cat, "parameterName": name, "parameterValue": val }),
                )?;
                dirty = true;
            }
        }
        if !dirty {
            break;
        }
        changed = true;
        if pass == 3 {
            bail!("OBS не сохраняет настройки профиля");
        }
        std::thread::sleep(Duration::from_millis(400));
    }

    let enc_path = obs_dir().join("basic").join("profiles").join(PROFILE_DIR).join("recordEncoder.json");
    if std::fs::read_to_string(&enc_path).ok().as_deref() != Some(enc.as_str()) {
        if let Some(d) = enc_path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&enc_path, &enc)?;
        changed = true;
    }

    // OBS применяет режим вывода и кодировщик только при загрузке профиля.
    if changed {
        if let Some(other) = profiles.iter().find(|p| p.as_str() != PROFILE) {
            obs.call("SetCurrentProfile", json!({ "profileName": other }))?;
            std::thread::sleep(Duration::from_millis(700));
            obs.call("SetCurrentProfile", json!({ "profileName": PROFILE }))?;
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    // --- коллекция сцен
    let cl = obs.call("GetSceneCollectionList", json!({}))?;
    if let Some(cur) = cl["currentSceneCollectionName"].as_str() {
        if cur != COLLECTION && !cur.is_empty() {
            remember_user("collection", cur);
        }
    }
    if !strings(&cl["sceneCollections"]).iter().any(|s| s == COLLECTION) {
        obs.call("CreateSceneCollection", json!({ "sceneCollectionName": COLLECTION }))?;
        std::thread::sleep(Duration::from_millis(700));
    } else if cl["currentSceneCollectionName"].as_str() != Some(COLLECTION) {
        obs.call("SetCurrentSceneCollection", json!({ "sceneCollectionName": COLLECTION }))?;
        std::thread::sleep(Duration::from_millis(700));
    }

    let (cw, ch) = crate::win::primary_size();
    ensure_scene(obs, SCENE_DISPLAY, IN_MONITOR, "monitor_capture", json!({ "capture_cursor": true }), cw, ch)?;
    ensure_scene(
        obs,
        SCENE_GAME,
        IN_GAME,
        "game_capture",
        json!({ "capture_mode": "any_fullscreen", "capture_cursor": true }),
        cw,
        ch,
    )?;

    // --- звук
    let sp = obs.call("GetSpecialInputs", json!({}))?;
    if sp["desktop1"].as_str().is_none() {
        let inputs = names(&obs.call("GetInputList", json!({}))?["inputs"], "inputName");
        if !inputs.iter().any(|i| i == IN_AUDIO) {
            obs.call(
                "CreateInput",
                json!({
                    "sceneName": SCENE_DISPLAY, "inputName": IN_AUDIO,
                    "inputKind": "wasapi_output_capture",
                    "inputSettings": { "device_id": "default" }
                }),
            )?;
        }
        for scene in [SCENE_DISPLAY, SCENE_GAME] {
            let has = obs
                .call("GetSceneItemId", json!({ "sceneName": scene, "sourceName": IN_AUDIO }))
                .is_ok();
            if !has {
                obs.call("CreateSceneItem", json!({ "sceneName": scene, "sourceName": IN_AUDIO }))?;
            }
        }
    }
    // Микрофон. В нашей коллекции сцен общего микрофона OBS обычно нет, поэтому источник свой.
    // Когда запись микрофона выключена, источник удаляется: иначе OBS держит микрофон открытым.
    if let Some(mic) = sp["mic1"].as_str() {
        obs.call("SetInputMute", json!({ "inputName": mic, "inputMuted": c.mute_mic }))?;
    } else {
        let inputs = names(&obs.call("GetInputList", json!({}))?["inputs"], "inputName");
        let exists = inputs.iter().any(|i| i == IN_MIC);
        if c.mute_mic {
            if exists {
                obs.call("RemoveInput", json!({ "inputName": IN_MIC }))?;
            }
        } else {
            if !exists {
                obs.call(
                    "CreateInput",
                    json!({
                        "sceneName": SCENE_DISPLAY, "inputName": IN_MIC,
                        "inputKind": "wasapi_input_capture",
                        "inputSettings": { "device_id": "default" }
                    }),
                )?;
            }
            for scene in [SCENE_DISPLAY, SCENE_GAME] {
                let has = obs
                    .call("GetSceneItemId", json!({ "sceneName": scene, "sourceName": IN_MIC }))
                    .is_ok();
                if !has {
                    obs.call("CreateSceneItem", json!({ "sceneName": scene, "sourceName": IN_MIC }))?;
                }
            }
            obs.call("SetInputMute", json!({ "inputName": IN_MIC, "inputMuted": false }))?;
        }
    }

    let scenes = names(&obs.call("GetSceneList", json!({}))?["scenes"], "sceneName");
    if !scenes.iter().any(|s| s == SCENE_IDLE) {
        obs.call("CreateScene", json!({ "sceneName": SCENE_IDLE }))?;
    }
    idle(obs)
}

/// Переводит OBS на пустую сцену, пока запись не идёт.
pub fn idle(obs: &mut Obs) -> Result<()> {
    obs.call("SetCurrentProgramScene", json!({ "sceneName": SCENE_IDLE }))?;
    Ok(())
}

fn ensure_scene(
    obs: &mut Obs,
    scene: &str,
    input: &str,
    kind: &str,
    settings: Value,
    w: i32,
    h: i32,
) -> Result<()> {
    let scenes = names(&obs.call("GetSceneList", json!({}))?["scenes"], "sceneName");
    if !scenes.iter().any(|s| s == scene) {
        obs.call("CreateScene", json!({ "sceneName": scene }))?;
    }
    let inputs = names(&obs.call("GetInputList", json!({}))?["inputs"], "inputName");
    let id = if !inputs.iter().any(|i| i == input) {
        obs.call(
            "CreateInput",
            json!({ "sceneName": scene, "inputName": input, "inputKind": kind, "inputSettings": settings }),
        )?["sceneItemId"]
            .clone()
    } else {
        match obs.call("GetSceneItemId", json!({ "sceneName": scene, "sourceName": input })) {
            Ok(v) => v["sceneItemId"].clone(),
            Err(_) => obs.call("CreateSceneItem", json!({ "sceneName": scene, "sourceName": input }))?
                ["sceneItemId"]
                .clone(),
        }
    };
    obs.call(
        "SetSceneItemTransform",
        json!({
            "sceneName": scene, "sceneItemId": id,
            "sceneItemTransform": {
                "positionX": 0, "positionY": 0, "alignment": 5,
                "boundsType": "OBS_BOUNDS_SCALE_INNER", "boundsAlignment": 0,
                "boundsWidth": w, "boundsHeight": h
            }
        }),
    )?;
    Ok(())
}

/// Мониторы, как их видит OBS: (левый верхний угол, идентификатор).
pub fn monitors(obs: &mut Obs) -> Result<Vec<(Option<(i32, i32)>, String)>> {
    let r = obs.call(
        "GetInputPropertiesListPropertyItems",
        json!({ "inputName": IN_MONITOR, "propertyName": "monitor_id" }),
    )?;
    let mut out = vec![];
    for it in r["propertyItems"].as_array().cloned().unwrap_or_default() {
        let (Some(name), Some(id)) = (it["itemName"].as_str(), it["itemValue"].as_str()) else {
            continue;
        };
        if id.is_empty() || id == "DUMMY" {
            continue;
        }
        out.push((parse_origin(name), id.to_string()));
    }
    Ok(out)
}

/// Достаёт "@ x,y" из названия монитора в списке OBS.
fn parse_origin(name: &str) -> Option<(i32, i32)> {
    let rest = name.rsplit('@').next()?.trim_start();
    let end = rest.find(|ch: char| !(ch.is_ascii_digit() || ch == '-' || ch == ',')).unwrap_or(rest.len());
    let mut it = rest[..end].split(',');
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// Основной монитор из настроек. Его задаёт движок.
pub static MAIN_MONITOR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn show_display(obs: &mut Obs, origin: Option<(i32, i32)>, index: usize) -> Result<()> {
    let mons = monitors(obs)?;
    // Запасной вариант, когда монитор игры в списке OBS не нашёлся: основной из настроек.
    let main = MAIN_MONITOR.lock().unwrap().clone();
    let main_origin = crate::win::monitors().into_iter().find(|m| m.id == main).map(|m| (m.x, m.y));
    let pick = origin
        .and_then(|o| mons.iter().find(|m| m.0 == Some(o)))
        .or_else(|| if origin.is_some() || index == 0 { main_origin.and_then(|o| mons.iter().find(|m| m.0 == Some(o))) } else { None })
        .or_else(|| mons.get(index))
        .or_else(|| mons.first())
        .ok_or_else(|| anyhow!("OBS не видит ни одного монитора"))?;
    obs.call(
        "SetInputSettings",
        json!({ "inputName": IN_MONITOR, "inputSettings": { "monitor_id": pick.1 }, "overlay": true }),
    )?;
    obs.call("SetCurrentProgramScene", json!({ "sceneName": SCENE_DISPLAY }))?;
    Ok(())
}

pub fn show_game(obs: &mut Obs, window: &str) -> Result<()> {
    obs.call(
        "SetInputSettings",
        json!({
            "inputName": IN_GAME,
            "inputSettings": { "capture_mode": "window", "window": window, "priority": 1 },
            "overlay": true
        }),
    )?;
    obs.call("SetCurrentProgramScene", json!({ "sceneName": SCENE_GAME }))?;
    Ok(())
}

/// Строка окна в формате OBS: "заголовок:класс:exe".
pub fn window_string(title: &str, class: &str, exe: &str) -> String {
    let enc = |s: &str| s.replace('#', "#22").replace(':', "#3A");
    format!("{}:{}:{}", enc(title), enc(class), enc(exe))
}

#[cfg(test)]
mod tests {
    #[test]
    fn complaint_skips_noise() {
        let log = [
            "20:17:49.634: User switched to scene 'Replay Display'",
            "20:17:49.941: [mp4 output: 'adv_file_output'] Unable to open file 'D:/a.mp4'",
            "20:17:49.950: encoder 'x': Cannot enable GPU scaling after the encoder has been initialized",
        ];
        let want = "[mp4 output: 'adv_file_output'] Unable to open file 'D:/a.mp4'";
        assert_eq!(super::complaint_in(&log.join("\n")).unwrap(), want);
        assert_eq!(super::complaint_in("20:17:49.634: all good"), None);
    }
}
