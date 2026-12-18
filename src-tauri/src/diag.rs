//! Проверка по пунктам: что работает, что нет и что с этим делать. Из неё же собирается
//! отчёт, который человек может отправить тому, кто помогает разобраться.

use crate::config::Config;
use crate::engine::Status;
use crate::{obs, tools, win};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Serialize, Clone)]
pub struct Check {
    pub name: &'static str,
    /// ok, warn (работает, но не так хорошо), bad (не работает), wait (ещё проверяется).
    pub state: &'static str,
    pub text: String,
    /// Что сделать, если не в порядке.
    pub fix: String,
}

fn check(name: &'static str, state: &'static str, text: impl Into<String>, fix: impl Into<String>) -> Check {
    Check { name, state, text: text.into(), fix: fix.into() }
}

fn encoder_name(kind: &str) -> &'static str {
    match kind {
        "nvenc" => "NVIDIA",
        "amf" => "AMD",
        "qsv" => "Intel",
        _ => "процессор",
    }
}

/// Проверяет, что в папку можно писать и что на диске есть место.
fn folder(name: &'static str, key: &str, dir: &str) -> Check {
    if let Some((from, to)) = tools::moved(key).filter(|(_, to)| to == dir) {
        return check(
            name,
            "warn",
            format!("нельзя писать в {from}, взята запасная {to}"),
            "Ничего делать не нужно. Свою папку можно выбрать в разделе «Запись»",
        );
    }
    if let Err(e) = tools::can_write(dir) {
        // Папка есть, а файл в ней не создаётся: так выглядит защита Windows от программ-вымогателей.
        let guarded = std::path::Path::new(dir).is_dir();
        let fix = if guarded {
            "Похоже, папку закрыла защита Windows («Контролируемый доступ к папкам»). Выбери папку вне «Видео» и «Документов», например C:\\Replay"
        } else {
            "Выбери другую папку в разделе «Запись»"
        };
        return check(name, "bad", format!("сюда нельзя писать: {dir} ({e})"), fix);
    }
    match win::free_bytes(dir) {
        Some(b) if b < 5 << 30 => check(
            name,
            if b < 1 << 30 { "bad" } else { "warn" },
            format!("мало места: свободно {:.1} ГБ, {dir}", b as f64 / (1u64 << 30) as f64),
            "Освободи место на диске или выбери другую папку",
        ),
        Some(b) => check(name, "ok", format!("{dir}, свободно {} ГБ", b >> 30), ""),
        None => check(name, "ok", dir, ""),
    }
}

fn encoder(c: &Config) -> Check {
    const NAME: &str = "Кодировщик";
    const LOWER: &str = "Если игра тормозит, снизь качество или число кадров в разделе «Запись»";
    let chosen = tools::choose_encoder(c);
    let wanted = c.encoder.as_str();
    if chosen != "x264" {
        if wanted != "auto" && wanted != chosen {
            return check(
                NAME,
                "warn",
                format!("выбран {}, но он недоступен, пишет {}", encoder_name(wanted), encoder_name(chosen)),
                "Обнови драйвер видеокарты или поставь «Авто»",
            );
        }
        if c.overloaded.iter().any(|o| o == chosen) {
            return check(NAME, "warn", format!("{}, не успевал за игрой, настройки облегчены", encoder_name(chosen)), LOWER);
        }
        return check(NAME, "ok", encoder_name(chosen), "");
    }
    if wanted == "x264" {
        return check(NAME, "ok", "процессор, выбран в настройках", "");
    }
    if let Some(k) = tools::failed_encoders().first() {
        return check(
            NAME,
            "warn",
            format!("{} не запустился в OBS, пишет процессор", encoder_name(k)),
            "Обнови драйвер видеокарты и нажми «Проверить запись»",
        );
    }
    let f = tools::facts();
    if f.gpus.contains("nvidia") && f.nvenc == Some(false) {
        let driver = if f.driver.is_empty() { String::new() } else { format!(", драйвер {}", f.driver) };
        return check(
            NAME,
            "warn",
            format!("OBS не может писать через эту видеокарту NVIDIA{driver}, пишет процессор"),
            "Обнови драйвер NVIDIA. Если карта старая, это не поможет: поставь качество «Экономное» и 30 кадров",
        );
    }
    check(NAME, "warn", "видеокарта для записи не подходит, пишет процессор", LOWER)
}

fn link(st: Option<&Status>) -> Check {
    const NAME: &str = "Связь с OBS";
    if st.map(|s| s.obs).unwrap_or(false) {
        return check(NAME, "ok", "есть", "");
    }
    if !crate::engine::obs_running() {
        let port = obs::ws_port();
        if obs::port_busy(port) {
            return check(
                NAME,
                "bad",
                format!("порт {port} занят другой программой"),
                "Закрой её или поменяй порт в OBS: Сервис → Настройки сервера WebSocket",
            );
        }
        return check(NAME, "ok", "OBS сейчас закрыт, программа запустит его сама", "");
    }
    if !obs::websocket_enabled() {
        return check(NAME, "bad", "в OBS выключен websocket", "Закрой OBS: программа включит websocket сама");
    }
    if st.is_none() {
        return check(NAME, "ok", "OBS запущен", "");
    }
    check(
        NAME,
        "bad",
        "OBS запущен, но не отвечает",
        "Закрой OBS совсем: значок в трее → «Выход», не выходит — через диспетчер задач. Программа запустит его сама",
    )
}

fn trial(c: &Config, st: Option<&Status>) -> Check {
    const NAME: &str = "Пробная запись";
    let verified = c.verified_encoder == tools::choose_encoder(c);
    let Some(s) = st else {
        return if verified { check(NAME, "ok", "получилась", "") } else { check(NAME, "warn", "ещё не делалась", "") };
    };
    if s.recording {
        return check(NAME, "ok", "запись идёт", "");
    }
    if let Some(p) = &s.problem {
        return check(
            NAME,
            "bad",
            p.clone(),
            "Исправь пункты выше и нажми «Проверить запись». Не помогло — отправь отчёт",
        );
    }
    if verified {
        return check(NAME, "ok", "получилась", "");
    }
    if !s.obs_installed {
        return check(NAME, "bad", "без OBS запись невозможна", "");
    }
    if win::has_visible_window("obs64.exe") {
        return check(NAME, "warn", "не делается, пока открыто окно OBS", "Закрой окно OBS");
    }
    if s.verify_tries >= crate::engine::VERIFY_LIMIT {
        return check(NAME, "bad", "не получилась", "Нажми «Проверить запись»");
    }
    check(NAME, "wait", "проверяю…", "")
}

/// Все пункты проверки. Без статуса (запуск из командной строки) движок не опрашивается.
pub fn checks(c: &Config, st: Option<&Status>, busy_keys: &[String]) -> Vec<Check> {
    let mut out = vec![];
    out.push(match obs::usable_dir(&c.obs_dir) {
        (Some(d), _) => {
            let v = obs::version(&d).map(|v| format!("версия {v}, ")).unwrap_or_default();
            check("OBS Studio", "ok", format!("{v}{}", d.display()), "")
        }
        (None, Some(v)) => check(
            "OBS Studio",
            "bad",
            format!("версия {v} слишком старая, нужна {} или новее", obs::MIN_VERSION),
            "Обнови OBS с сайта obsproject.com",
        ),
        (None, None) => {
            check("OBS Studio", "bad", "не найден", "Поставь OBS с сайта obsproject.com, программа найдёт его сама")
        }
    });
    out.push(link(st));
    out.push(if st.map(|s| s.ffmpeg).unwrap_or_else(tools::available) {
        check("ffmpeg", "ok", "есть", "")
    } else {
        check("ffmpeg", "bad", "не найден, без него не сохраняются клипы", "Закрой настройки и нажми «Установить»")
    });
    out.push(folder("Папка записи", "cache", &c.cache_dir));
    out.push(folder("Папка клипов", "clips", &c.clips_dir));
    out.push(encoder(c));
    let games = c.presets.iter().filter(|p| p.enabled).count();
    out.push(if games > 0 {
        check("Игры", "ok", format!("включено: {games}"), "")
    } else {
        check("Игры", "bad", "ни одна игра не включена, запись сама не начнётся", "Добавь игру в разделе «Игры»")
    });
    out.push(if busy_keys.is_empty() {
        check("Горячие клавиши", "ok", "работают", "")
    } else {
        check(
            "Горячие клавиши",
            "warn",
            format!("заняты другой программой: {}", busy_keys.join(", ")),
            "Выбери другие в разделе «Горячие клавиши»",
        )
    });
    out.push(trial(c, st));
    out
}

pub fn report_path() -> PathBuf {
    crate::config::path().with_file_name("quick-replay-report.txt")
}

/// Убирает из текста то, что незачем показывать посторонним: имя пользователя в путях,
/// заголовки окон и сетевые адреса.
fn clean(text: &str, home: &str) -> String {
    const PRIVATE: [&str; 4] = ["connect address", "window:", "window title", "client has connected"];
    let keep = |l: &&str| {
        let l = l.to_lowercase();
        !PRIVATE.iter().any(|p| l.contains(p))
    };
    let mut s = text.lines().filter(keep).collect::<Vec<_>>().join("\n");
    if !home.is_empty() {
        for from in [home.to_string(), home.replace('\\', "/")] {
            s = s.replace(&from, "%USERPROFILE%");
        }
    }
    s
}

fn tail(text: &str, n: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(n)..].join("\n")
}

/// Текст отчёта: проверка, настройки и концы обоих журналов.
pub fn report(c: &Config, st: Option<&Status>, busy_keys: &[String]) -> String {
    let f = tools::facts();
    let mut s = format!(
        "Quick Replay for OBS {}\nСобран: {}\nWindows: {}\nВидеокарты: {}\nNVENC: {}\n\nПРОВЕРКА\n",
        env!("CARGO_PKG_VERSION"),
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        tools::windows_version(),
        f.gpus,
        match f.nvenc {
            Some(true) => format!("работает, драйвер {}", f.driver),
            Some(false) => format!("OBS говорит, что не поддерживается, драйвер {}", f.driver),
            None => "не проверялся".into(),
        },
    );
    for k in checks(c, st, busy_keys) {
        let mark = match k.state {
            "ok" => "[ок]     ",
            "warn" => "[важно]  ",
            "bad" => "[ОШИБКА] ",
            _ => "[ждём]   ",
        };
        s += &format!("{mark}{}: {}\n", k.name, k.text);
        if !k.fix.is_empty() {
            s += &format!("         что делать: {}\n", k.fix);
        }
    }
    s += &format!(
        "\nНАСТРОЙКИ\nкодировщик {}, {} кбит/с, {} кадров, место {} ГБ, микрофон {}\nигры: {}\n",
        c.encoder,
        c.bitrate_kbps,
        c.fps,
        c.max_cache_gb,
        if c.mute_mic { "выключен" } else { "включён" },
        c.presets.iter().filter(|p| p.enabled).map(|p| p.exe.join(", ")).collect::<Vec<_>>().join(", "),
    );
    s += "\nЖУРНАЛ ПРОГРАММЫ\n";
    s += &tail(&tools::read_log(), 400);
    s += "\n\nЖУРНАЛ OBS\n";
    s += &tail(&obs::newest_log().map(|(_, t)| t).unwrap_or_else(|| "журнала нет".into()), 120);
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    clean(&s, &home).replace('\n', "\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    #[test]
    fn report_hides_private_lines() {
        let s = super::clean("путь C:\\Users\\me\\Videos\nwindow: [exefile.exe]: EVE - Name\nC:/Users/me/a", "C:\\Users\\me");
        assert_eq!(s, "путь %USERPROFILE%\\Videos\n%USERPROFILE%/a");
    }
}
