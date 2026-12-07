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
    FindWindowExW, GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, ShowWindow, MB_ICONHAND, MB_OK, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNOACTIVATE,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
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
unsafe fn exe_of(hwnd: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let mut exe = String::new();
    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            exe = full.rsplit('\\').next().unwrap_or("").to_lowercase();
        }
        let _ = CloseHandle(h);
    }
    exe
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
