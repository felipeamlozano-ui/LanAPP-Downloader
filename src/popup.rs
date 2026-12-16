use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Window, WindowBuilder};
use wry::{WebView, WebViewBuilder};

use webhook_musicas::config::AppConfig;
use webhook_musicas::url_utils;

#[derive(Debug, Clone)]
pub struct ClipboardTrigger {
    pub url: String,
    pub plataforma: String,
    pub is_playlist: bool,
}

pub struct PopupWindow {
    pub window: Window,
    pub _webview: WebView,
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

pub fn spawn_clipboard_watcher<FSilent, FPopup>(
    config: Arc<RwLock<AppConfig>>,
    shutdown: Arc<AtomicBool>,
    on_silent_url: FSilent,
    on_popup_url: FPopup,
) where
    FSilent: Fn(String) + Send + Sync + 'static,
    FPopup: Fn(ClipboardTrigger) + Send + Sync + 'static,
{
    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

    std::thread::Builder::new()
        .name("clipboard-watcher".to_string())
        .spawn(move || {
            let mut last_seq = unsafe { GetClipboardSequenceNumber() };
            let mut last_text = read_clipboard_text().unwrap_or_default();
            let mut last_captured: HashMap<String, Instant> = HashMap::new();

            while !shutdown.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(400));
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                let mode = {
                    let cfg = config.read().unwrap();
                    cfg.clipboard_mode.clone()
                };
                if mode == "off" {
                    last_seq = unsafe { GetClipboardSequenceNumber() };
                    continue;
                }

                let seq = unsafe { GetClipboardSequenceNumber() };
                if seq == last_seq {
                    continue;
                }
                last_seq = seq;

                let Some(text) = read_clipboard_text() else {
                    continue;
                };
                let trimmed = text.trim();
                if trimmed.is_empty() || trimmed == last_text {
                    continue;
                }
                last_text = trimmed.to_string();

                let links = url_utils::extrair_links(trimmed, false);
                let Some(url) = links.into_iter().next() else {
                    continue;
                };

                let now = Instant::now();
                if let Some(prev) = last_captured.get(&url) {
                    if now.duration_since(*prev) < Duration::from_secs(4) {
                        continue;
                    }
                }
                last_captured.insert(url.clone(), now);

                if mode == "silent" || mode == "auto" {
                    on_silent_url(url);
                } else {
                    let plataforma = url_utils::identificar_plataforma(&url).to_string();
                    let is_playlist = url_utils::eh_playlist(&url);
                    on_popup_url(ClipboardTrigger {
                        url,
                        plataforma,
                        is_playlist,
                    });
                }
            }
        })
        .ok();
}

pub fn create_popup_window<E: 'static, F>(
    event_loop: &EventLoopWindowTarget<E>,
    trigger: &ClipboardTrigger,
    timeout_sec: u64,
    on_action: F,
) -> anyhow::Result<PopupWindow>
where
    F: Fn(String, String) + Send + Sync + 'static,
{
    let (sw, sh) = screen_logical_size(event_loop);
    let w = 404.0_f64;
    let h = 174.0_f64;
    let x = (sw - w - 18.0).max(12.0);
    let y = (sh - h - 54.0).max(12.0);

    let window = WindowBuilder::new()
        .with_title("LanAPP QuickCapture")
        .with_inner_size(LogicalSize::new(w, h))
        .with_position(LogicalPosition::new(x, y))
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_resizable(false)
        .with_skip_taskbar(true)
        .build(event_loop)?;

    let url_for_ipc = trigger.url.clone();
    let html = build_popup_html(
        &trigger.url,
        &trigger.plataforma,
        timeout_sec,
        trigger.is_playlist,
    );

    let webview = WebViewBuilder::new()
        .with_transparent(true)
        .with_html(html)
        .with_ipc_handler(move |req| {
            let act = req.body().trim().to_string();
            on_action(url_for_ipc.clone(), act);
        })
        .build(&window)?;

    Ok(PopupWindow {
        window,
        _webview: webview,
    })
}

fn screen_logical_size<E>(event_loop: &EventLoopWindowTarget<E>) -> (f64, f64) {
    if let Some(m) = event_loop.primary_monitor() {
        let scale = m.scale_factor();
        let size = m.size();
        return (size.width as f64 / scale, size.height as f64 / scale);
    }
    (1920.0, 1080.0)
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn build_popup_html(url: &str, plataforma: &str, timeout_sec: u64, is_playlist: bool) -> String {
    let truncated = if url.chars().count() > 56 {
        let head: String = url.chars().take(53).collect();
        format!("{head}...")
    } else {
        url.to_string()
    };
    let safe_url = escape_html(&truncated);
    let safe_plat = escape_html(plataforma);
    let pl_btn = if is_playlist {
        r#"<button class="btn btn-pl" onclick="sendAction('playlist')">Playlist</button>"#
    } else {
        ""
    };
    let total_ms = timeout_sec.clamp(3, 30) * 1000;

    let template = r#"<!DOCTYPE html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<style>
  * { box-sizing: border-box; margin: 0; padding: 0; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI Variable", "Segoe UI", sans-serif; -webkit-font-smoothing: antialiased; }
  html, body {
    width: 100%; height: 100%;
    background: transparent !important;
    overflow: hidden;
    user-select: none;
  }
  .stage {
    width: 100%; height: 100%;
    padding: 8px 10px 12px;
    display: flex;
    align-items: flex-end;
    justify-content: center;
  }
  .card {
    width: 100%;
    border-radius: 22px;
    padding: 13px 15px 11px;
    background: linear-gradient(145deg, rgba(28, 32, 46, 0.88), rgba(16, 18, 28, 0.84));
    backdrop-filter: blur(36px) saturate(210%);
    -webkit-backdrop-filter: blur(36px) saturate(210%);
    border: 1px solid rgba(255, 255, 255, 0.22);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.24),
      0 18px 40px rgba(0, 0, 0, 0.44);
    color: #f8fafc;
    display: flex;
    flex-direction: column;
    gap: 9px;
    transform: translateY(18px) scale(0.95);
    opacity: 0;
    transition: transform 0.34s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.28s ease;
  }
  .card.in { transform: translateY(0) scale(1); opacity: 1; }
  .card.out { transform: translateY(14px) scale(0.95); opacity: 0; transition: transform 0.22s ease, opacity 0.2s ease; }
  .top {
    display: flex; align-items: center; justify-content: space-between; gap: 8px;
  }
  .left-meta { display: flex; align-items: center; gap: 8px; }
  .plat {
    display: inline-flex; align-items: center; gap: 5px;
    padding: 3px 9px; border-radius: 999px;
    background: rgba(10, 132, 255, 0.24);
    border: 1px solid rgba(10, 132, 255, 0.42);
    color: #7cc4ff; font-size: 11px; font-weight: 700;
  }
  .dest { font-size: 11px; color: rgba(248, 250, 252, 0.62); font-weight: 500; }
  .close {
    width: 22px; height: 22px; border-radius: 999px; border: none;
    background: rgba(255, 255, 255, 0.12); color: rgba(255, 255, 255, 0.78);
    display: grid; place-items: center; cursor: pointer; font-size: 11px;
    transition: background 0.16s ease, transform 0.14s ease;
  }
  .close:hover { background: rgba(255, 255, 255, 0.22); }
  .close:active { transform: scale(0.90); }
  .url {
    font-size: 12.5px; font-weight: 600; color: rgba(255, 255, 255, 0.94);
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
    letter-spacing: -0.01em;
  }
  .actions { display: flex; gap: 7px; align-items: center; }
  .btn {
    flex: 1; height: 32px; border: none; border-radius: 11px;
    font-size: 12px; font-weight: 600; color: #fff; cursor: pointer;
    display: inline-flex; align-items: center; justify-content: center; gap: 5px;
    transition: transform 0.14s ease, filter 0.16s ease;
  }
  .btn:hover { filter: brightness(1.08); }
  .btn:active { transform: scale(0.95); }
  .btn-mp3 { background: linear-gradient(180deg, #0a84ff, #0066d6); box-shadow: 0 4px 14px rgba(10, 132, 255, 0.36); }
  .btn-mp4 { background: linear-gradient(180deg, #30d158, #1f9f41); box-shadow: 0 4px 14px rgba(48, 209, 88, 0.28); }
  .btn-pl { background: linear-gradient(180deg, #bf5af2, #9b3bd1); }
  .btn-sil {
    flex: 0 0 auto; padding: 0 10px;
    background: rgba(255, 255, 255, 0.14);
    border: 1px solid rgba(255, 255, 255, 0.16);
    color: rgba(255, 255, 255, 0.9);
  }
  .bar-track {
    height: 3px; border-radius: 999px; background: rgba(255, 255, 255, 0.14); overflow: hidden;
  }
  .bar-fill {
    height: 100%; width: 100%; border-radius: 999px;
    background: linear-gradient(90deg, #0a84ff, #64d2ff);
    transition: width 0.08s linear;
  }
</style>
</head>
<body>
  <div class="stage">
    <div class="card" id="card">
      <div class="top">
        <div class="left-meta">
          <span class="plat">__PLAT__</span>
          <span class="dest">Downloads Rápidos</span>
        </div>
        <button class="close" onclick="dismiss()" title="Ignorar">✕</button>
      </div>
      <div class="url">__URL__</div>
      <div class="actions">
        <button class="btn btn-mp3" onclick="sendAction('MP3')">MP3</button>
        <button class="btn btn-mp4" onclick="sendAction('MP4')">MP4</button>
        __PL_BTN__
        <button class="btn btn-sil" onclick="sendAction('ignore')">Ignorar</button>
      </div>
      <div class="bar-track"><div class="bar-fill" id="bar"></div></div>
    </div>
  </div>
  <script>
    const card = document.getElementById('card');
    const bar = document.getElementById('bar');
    const totalMs = __TOTAL_MS__;
    let remMs = totalMs;
    let paused = false;
    let closing = false;

    requestAnimationFrame(() => card.classList.add('in'));
    card.addEventListener('mouseenter', () => { paused = true; });
    card.addEventListener('mouseleave', () => { paused = false; });

    function dismiss() {
      if (closing) return;
      closing = true;
      card.classList.remove('in');
      card.classList.add('out');
      setTimeout(() => window.ipc && window.ipc.postMessage('close'), 180);
    }

    function sendAction(act) {
      if (closing) return;
      closing = true;
      card.classList.remove('in');
      card.classList.add('out');
      if (window.ipc) {
        window.ipc.postMessage(act);
      }
    }

    setInterval(() => {
      if (closing || paused) return;
      remMs -= 80;
      bar.style.width = Math.max(0, (remMs / totalMs) * 100) + '%';
      if (remMs <= 0) dismiss();
    }, 80);
  </script>
</body>
</html>"#;

    template
        .replace("__PLAT__", &safe_plat)
        .replace("__URL__", &safe_url)
        .replace("__PL_BTN__", pl_btn)
        .replace("__TOTAL_MS__", &total_ms.to_string())
}
