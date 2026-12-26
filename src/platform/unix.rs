use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use fs2::FileExt;
use tao::window::Window;

static INSTANCE_LOCK: OnceLock<Mutex<Option<File>>> = OnceLock::new();

fn lockfile_path() -> PathBuf {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(runtime_dir);
        if dir.is_dir() {
            return dir.join("lanapp.lock");
        }
    }
    if let Some(proj) = directories::ProjectDirs::from("com", "lanhouse", "lanapp") {
        let cache = proj.cache_dir();
        if fs::create_dir_all(cache).is_ok() {
            return cache.join("lanapp.lock");
        }
    }
    std::env::temp_dir().join("lanapp.lock")
}

pub fn ensure_single_instance() -> bool {
    let path = lockfile_path();
    let Ok(file) = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&path)
    else {
        return true;
    };

    if file.try_lock_exclusive().is_err() {
        return false;
    }

    let holder = INSTANCE_LOCK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = holder.lock() {
        *guard = Some(file);
    }
    true
}

pub fn set_app_user_model_id() {}

pub fn apply_window_icon(window: &Window) {
    #[cfg(not(target_os = "macos"))]
    {
        if let Some((rgba, w, h)) = super::load_app_icon_rgba() {
            if let Ok(icon) = tao::window::Icon::from_rgba(rgba, w, h) {
                window.set_window_icon(Some(icon));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
    }
}

pub fn open_folder(path: &Path) {
    if !path.exists() {
        return;
    }
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(target_os = "macos"))]
    let cmd = "xdg-open";

    let _ = std::process::Command::new(cmd).arg(path).spawn();
}

pub fn configure_webview_env() {}

pub fn trim_process_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

pub fn read_clipboard_text() -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get_text().ok()
}

pub fn clipboard_change_token() -> u64 {
    let Some(text) = read_clipboard_text() else {
        return 0;
    };
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
