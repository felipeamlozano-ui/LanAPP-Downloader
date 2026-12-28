use std::path::Path;
use tao::window::Window;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;

pub fn ensure_single_instance() -> bool {
    imp::ensure_single_instance()
}

pub fn set_app_user_model_id() {
    imp::set_app_user_model_id();
}

pub fn apply_window_icon(window: &Window) {
    imp::apply_window_icon(window);
}

pub fn open_folder(path: &Path) {
    imp::open_folder(path);
}

pub fn pick_folder_dialog(initial: &Path) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();
    if initial.is_dir() {
        dialog = dialog.set_directory(initial);
    } else if let Some(parent) = initial.parent() {
        if parent.is_dir() {
            dialog = dialog.set_directory(parent);
        }
    }
    dialog
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn pick_image_files_dialog(initial: &Path) -> Vec<String> {
    let mut dialog = rfd::FileDialog::new().add_filter(
        "Imagens",
        &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"],
    );
    if initial.is_dir() {
        dialog = dialog.set_directory(initial);
    }
    dialog
        .pick_files()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

pub fn configure_webview_env() {
    imp::configure_webview_env();
}

pub fn trim_process_memory() {
    imp::trim_process_memory();
}

pub fn read_clipboard_text() -> Option<String> {
    imp::read_clipboard_text()
}

pub fn clipboard_change_token() -> u64 {
    imp::clipboard_change_token()
}

pub fn platform_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn is_macos() -> bool {
    cfg!(target_os = "macos")
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn load_app_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    const ICO_BYTES: &[u8] = include_bytes!("../../app.ico");
    let img = image::load_from_memory_with_format(ICO_BYTES, image::ImageFormat::Ico).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Some((rgba.into_raw(), w, h))
}
