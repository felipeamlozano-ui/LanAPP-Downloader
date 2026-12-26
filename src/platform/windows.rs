use std::path::{Path, PathBuf};
use tao::window::Window;

pub fn ensure_single_instance() -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const std::ffi::c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut std::ffi::c_void;
    }

    const ERROR_ALREADY_EXISTS: u32 = 183;
    let mutex_name: Vec<u16> = "Global\\LanAPP_SingleInstance_v2\0"
        .encode_utf16()
        .collect();
    let title_w: Vec<u16> = "LanAPP\0".encode_utf16().collect();

    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if !handle.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            let hwnd = FindWindowW(std::ptr::null(), title_w.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            return false;
        }
    }
    true
}

pub fn set_app_user_model_id() {
    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let id: Vec<u16> = "LanHouse.LanAPP.MediaStudio.2\0"
        .encode_utf16()
        .collect();
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

pub fn apply_window_icon(window: &Window) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadImageW, SendMessageW, IMAGE_ICON, LR_LOADFROMFILE, WM_SETICON,
    };

    let ico_path = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("app.ico");
    if ico_path.is_file() {
        let path_w: Vec<u16> = ico_path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hwnd = window.hwnd() as *mut std::ffi::c_void;
        unsafe {
            let big = LoadImageW(
                std::ptr::null_mut(),
                path_w.as_ptr(),
                IMAGE_ICON,
                48,
                48,
                LR_LOADFROMFILE,
            );
            let small = LoadImageW(
                std::ptr::null_mut(),
                path_w.as_ptr(),
                IMAGE_ICON,
                16,
                16,
                LR_LOADFROMFILE,
            );
            if !big.is_null() {
                SendMessageW(hwnd, WM_SETICON, 1, big as isize);
            }
            if !small.is_null() {
                SendMessageW(hwnd, WM_SETICON, 0, small as isize);
            }
        }
        return;
    }

    if let Some((rgba, w, h)) = super::load_app_icon_rgba() {
        if let Ok(icon) = tao::window::Icon::from_rgba(rgba, w, h) {
            window.set_window_icon(Some(icon));
        }
    }
}

pub fn open_folder(path: &Path) {
    if path.exists() {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
}

pub fn configure_webview_env() {
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "--disk-cache-size=33554432 --media-cache-size=16777216 --disable-gpu-shader-disk-cache --disable-background-networking --disable-component-update --disable-default-apps --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
    );
}

pub fn trim_process_memory() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn read_clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let mut result = None;
        let handle = GetClipboardData(CF_UNICODETEXT);
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < 65536 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                result = Some(String::from_utf16_lossy(slice));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        result
    }
}

pub fn clipboard_change_token() -> u64 {
    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
    unsafe { GetClipboardSequenceNumber() as u64 }
}
