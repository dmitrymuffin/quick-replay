use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindowLongW, GWL_EXSTYLE, WS_EX_TOOLWINDOW, GetForegroundWindow, GetSystemMetrics, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, ShowWindow, MB_ICONHAND, MB_OK, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNOACTIVATE,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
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

/// Есть ли у процесса с таким именем видимое окно (например, открыт ли интерфейс OBS).
pub fn has_visible_window(exe: &str) -> bool {
    unsafe {
        let mut cur = FindWindowExW(None, None, PCWSTR::null(), PCWSTR::null());
        while let Ok(hwnd) = cur {
            if hwnd.0.is_null() {
                break;
            }
            if IsWindowVisible(hwnd).as_bool() && exe_of(hwnd) == exe {
                return true;
            }
            cur = FindWindowExW(None, Some(hwnd), PCWSTR::null(), PCWSTR::null());
        }
        false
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
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hm, &mut mi);
        Some(Fg {
            hwnd: hwnd.0 as isize,
            exe,
            title: String::from_utf16_lossy(&t[..n]),
            class: String::from_utf16_lossy(&c[..m]),
            mon: (mi.rcMonitor.left, mi.rcMonitor.top),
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
