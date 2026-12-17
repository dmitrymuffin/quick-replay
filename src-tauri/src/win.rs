use windows::core::{PCWSTR, PWSTR};
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindowLongW, GWL_EXSTYLE, WS_EX_TOOLWINDOW, GetForegroundWindow, GetSystemMetrics, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, ShowWindow, MB_ICONHAND, MB_OK, SM_CXSCREEN,
    SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};

#[derive(Clone, Default, Debug)]
pub struct Fg {
    pub hwnd: isize,
    pub exe: String,
    pub title: String,
    pub class: String,
    /// Левый верхний угол монитора, на котором находится окно.
    pub mon: (i32, i32),
    /// Имя этого монитора в Windows, например \\.\DISPLAY1.
    pub mon_id: String,
}

/// Монитор, подключённый к компьютеру.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Mon {
    /// Имя в Windows, например \\.\DISPLAY1. По нему монитор запоминается в настройках.
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Основной монитор Windows.
    pub primary: bool,
}

unsafe fn mon_info(hm: HMONITOR) -> Option<Mon> {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        return None;
    }
    let n = mi.szDevice.iter().position(|c| *c == 0).unwrap_or(mi.szDevice.len());
    let r = mi.monitorInfo.rcMonitor;
    Some(Mon {
        id: String::from_utf16_lossy(&mi.szDevice[..n]),
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
        // Флаг MONITORINFOF_PRIMARY.
        primary: mi.monitorInfo.dwFlags & 1 != 0,
    })
}

unsafe extern "system" fn mon_enum(hm: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let out = &mut *(data.0 as *mut Vec<Mon>);
    if let Some(m) = mon_info(hm) {
        out.push(m);
    }
    BOOL(1)
}

/// Все мониторы, основной первым, остальные слева направо.
pub fn monitors() -> Vec<Mon> {
    let mut out: Vec<Mon> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(mon_enum), LPARAM(&mut out as *mut Vec<Mon> as isize));
    }
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    out
}

/// Имя исполняемого файла окна в нижнем регистре.
/// Полный путь к исполняемому файлу окна.
unsafe fn exe_path_of(hwnd: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let mut full = String::new();
    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
            full = String::from_utf16_lossy(&buf[..len as usize]);
        }
        let _ = CloseHandle(h);
    }
    full
}

unsafe fn exe_of(hwnd: HWND) -> String {
    exe_path_of(hwnd).rsplit('\\').next().unwrap_or("").to_lowercase()
}

/// Старший номер версии файла программы (например, 33 для OBS 33.0.3).
pub fn file_version_major(path: &str) -> Option<u32> {
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr() as *mut _).ok()?;
        let root: Vec<u16> = "\\".encode_utf16().chain(Some(0)).collect();
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr() as *const _, PCWSTR(root.as_ptr()), &mut ptr, &mut len).as_bool()
            || ptr.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = &*(ptr as *const VS_FIXEDFILEINFO);
        Some(info.dwFileVersionMS >> 16)
    }
}

/// Название программы из сведений о версии её файла ("Описание файла" в свойствах).
unsafe fn file_description(path: &str) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr() as *mut _).ok()?;
    let query = |sub: &str| -> Option<(*const u16, usize)> {
        let key: Vec<u16> = sub.encode_utf16().chain(Some(0)).collect();
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let ok = VerQueryValueW(data.as_ptr() as *const _, PCWSTR(key.as_ptr()), &mut ptr, &mut len).as_bool();
        (ok && !ptr.is_null() && len > 0).then_some((ptr as *const u16, len as usize))
    };
    // Язык и кодовая страница, под которыми записаны строки.
    let (tr, _) = query("\\VarFileInfo\\Translation")?;
    let (lang, cp) = (*tr, *tr.add(1));
    let (text, len) = query(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"))?;
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
    let s = s.trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Видимые окна процесса с таким именем: обычные (главное окно, диалоги) и окна-инструменты
/// (в OBS это открепленные панели, которые видны, даже когда сам OBS свёрнут в трей).
unsafe fn visible_windows(exe: &str) -> (Vec<HWND>, Vec<HWND>) {
    let (mut normal, mut tools) = (vec![], vec![]);
    let mut cur = FindWindowExW(None, None, PCWSTR::null(), PCWSTR::null());
    while let Ok(hwnd) = cur {
        if hwnd.0.is_null() {
            break;
        }
        if IsWindowVisible(hwnd).as_bool() && exe_of(hwnd) == exe {
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                tools.push(hwnd);
            } else {
                normal.push(hwnd);
            }
        }
        cur = FindWindowExW(None, Some(hwnd), PCWSTR::null(), PCWSTR::null());
    }
    (normal, tools)
}

/// Есть ли у процесса с таким именем видимое окно (например, открыт ли интерфейс OBS).
/// Открепленные панели не считаются: они бывают видны и у OBS, свёрнутого в трей.
pub fn has_visible_window(exe: &str) -> bool {
    unsafe { !visible_windows(exe).0.is_empty() }
}

/// Заголовки видимых обычных окон процесса: по ним видно, на каком диалоге он застрял.
pub fn window_titles(exe: &str) -> Vec<String> {
    unsafe {
        visible_windows(exe)
            .0
            .into_iter()
            .map(|h| {
                let mut buf = [0u16; 200];
                let n = GetWindowTextW(h, &mut buf).max(0) as usize;
                String::from_utf16_lossy(&buf[..n])
            })
            .filter(|t| !t.is_empty())
            .collect()
    }
}

/// Свободное место на диске, где лежит папка.
pub fn free_bytes(dir: &str) -> Option<u64> {
    let wide: Vec<u16> = dir.encode_utf16().chain(Some(0)).collect();
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None).ok()? };
    Some(free)
}

/// Обычное окно с ошибкой: на случай, когда своё окно программа показать не может.
pub fn error_box(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::MessageBoxW;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (t, h) = (wide(text), wide("Quick Replay for OBS"));
    unsafe {
        MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(h.as_ptr()), MB_OK | MB_ICONHAND);
    }
}

/// Прячет открепленные панели процесса, если его главное окно не показано.
/// Возвращает, сколько панелей спрятано.
pub fn hide_floating_panels(exe: &str) -> usize {
    unsafe {
        let (normal, tools) = visible_windows(exe);
        if !normal.is_empty() {
            return 0;
        }
        for h in &tools {
            let _ = ShowWindow(*h, SW_HIDE);
        }
        tools.len()
    }
}

/// Программы с открытыми окнами: (имя файла, название). По одной записи на программу.
/// Служебные и невидимые окна пропускаются, окна самой программы тоже.
pub fn open_programs() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    unsafe {
        let me = std::process::id();
        let mut cur = FindWindowExW(None, None, PCWSTR::null(), PCWSTR::null());
        while let Ok(hwnd) = cur {
            if hwnd.0.is_null() {
                break;
            }
            cur = FindWindowExW(None, Some(hwnd), PCWSTR::null(), PCWSTR::null());
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == me || !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            // Окна-инструменты и скрытые системой окна магазина приложений не считаются.
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                continue;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if cloaked != 0 {
                continue;
            }
            let mut t = [0u16; 256];
            let n = GetWindowTextW(hwnd, &mut t).max(0) as usize;
            let title = String::from_utf16_lossy(&t[..n]).trim().to_string();
            let path = exe_path_of(hwnd);
            let exe = path.rsplit('\\').next().unwrap_or("").to_lowercase();
            if title.is_empty() || exe.is_empty() || out.iter().any(|(e, _)| *e == exe) {
                continue;
            }
            // Название берётся из файла программы; если его там нет — из заголовка окна.
            out.push((exe, file_description(&path).unwrap_or(title)));
        }
    }
    out
}

pub fn foreground() -> Option<Fg> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let exe = exe_of(hwnd);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut t = [0u16; 512];
        // Заголовок собственного окна не спрашиваем: для окна своего процесса Windows
        // выполняет этот запрос через его главный поток, и если тот в это время ждёт
        // движок, оба зависают навсегда. Так программа зависала, когда на неё смотрели.
        let n = if pid == std::process::id() { 0 } else { GetWindowTextW(hwnd, &mut t).max(0) as usize };
        let mut c = [0u16; 256];
        let m = GetClassNameW(hwnd, &mut c).max(0) as usize;
        let hm = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mon = mon_info(hm);
        Some(Fg {
            hwnd: hwnd.0 as isize,
            exe,
            title: String::from_utf16_lossy(&t[..n]),
            class: String::from_utf16_lossy(&c[..m]),
            mon: mon.as_ref().map(|m| (m.x, m.y)).unwrap_or((0, 0)),
            mon_id: mon.map(|m| m.id).unwrap_or_default(),
        })
    }
}

/// Строковое значение по умолчанию из ключа HKEY_LOCAL_MACHINE (в 32- или 64-битном представлении).
pub fn reg_default(subkey: &str, wow32: bool) -> Option<String> {
    let key: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let view = if wow32 { RRF_SUBKEY_WOW6432KEY } else { RRF_SUBKEY_WOW6464KEY };
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR::null(),
            RRF_RT_REG_SZ | view,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
        .is_ok()
    };
    if !ok || size < 2 {
        return None;
    }
    let len = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    let s = s.trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Показывает окно, не отбирая фокус у активного приложения.
pub fn show_no_activate(hwnd: isize) {
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut core::ffi::c_void), SW_SHOWNOACTIVATE);
    }
}

/// Русский ли язык интерфейса Windows у этого пользователя.
pub fn system_russian() -> bool {
    // Младшие 10 бит — основной язык, 0x19 — русский.
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x19 }
}

/// Отправляет файл в корзину Windows. Возвращает true, если получилось.
pub fn recycle(path: &str) -> bool {
    // Список путей для этой функции заканчивается двумя нулями.
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 }
}

/// Короткий системный звук: подтверждение или ошибка действия по горячей клавише.
pub fn beep(ok: bool) {
    unsafe {
        let _ = MessageBeep(if ok { MB_OK } else { MB_ICONHAND });
    }
}

/// Размер основного монитора в пикселях.
pub fn primary_size() -> (i32, i32) {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w > 0 && h > 0 {
            (w, h)
        } else {
            (1920, 1080)
        }
    }
}
