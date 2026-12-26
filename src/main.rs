#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;
mod popup;
mod tray;
mod webhook;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tracing::{info, warn};
use wry::dpi::LogicalPosition;
use wry::{http, Rect, WebView, WebViewBuilder};

use webhook_musicas::config::{default_base_dir, AppConfig, EnvConfig};
use webhook_musicas::db::Database;
use webhook_musicas::downloader;
use webhook_musicas::queue::{DownloadQueue, QueueEvent};
use webhook_musicas::url_utils;

use crate::browser::{BrowserIpcCommand, BrowserManager};
use crate::popup::{ClipboardTrigger, PopupWindow};
use crate::tray::{TrayCommand, TrayController};
use crate::webhook::WebhookState;

const APP_TITLE: &str = "LanAPP";

#[derive(Debug)]
enum UserEvent {
    Tray(TrayCommand),
    ShowPopup(ClipboardTrigger),
    PopupAction { url: String, action: String },
    OpenBrowser(Option<String>),
    BrowserTabNew(Option<String>),
    BrowserTabClose(u64),
    BrowserTabSwitch(u64),
    BrowserTabCycle(isize),
    BrowserNavigate(String),
    BrowserBack,
    BrowserForward,
    BrowserReload,
    BrowserHome,
    BrowserSetViewport { x: f64, y: f64, w: f64, h: f64 },
    BrowserSetVisible(bool),
    BrowserSyncCookies { notify_ui: bool },
    BrowserDownloadActive {
        formato: String,
        cliente: String,
        is_playlist: bool,
        limit: usize,
    },
    BrowserTitleChanged { tab_id: u64, title: String },
    BrowserIpc { tab_id: u64, cmd: BrowserIpcCommand },
    FocusOmnibox,
    MainTabChanged(String),
    EvalMain(String),
    EvalBrowserTab { tab_id: u64, js: String },
    Queue(QueueEvent),
    ConfigUpdated(AppConfig),
    Toast(String),
    Shutdown,
}

#[derive(Debug, Deserialize)]
struct MainIpcRequest {
    id: u64,
    method: String,
    #[serde(default)]
    args: Vec<Value>,
}

fn ensure_single_instance() -> bool {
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

fn set_app_user_model_id() {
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

fn apply_window_icon(window: &Window) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadImageW, SendMessageW, IMAGE_ICON, LR_LOADFROMFILE, WM_SETICON,
    };

    let ico_path = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("app.ico");
    if !ico_path.is_file() {
        return;
    }
    let path_w: Vec<u16> = ico_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = window.hwnd() as *mut std::ffi::c_void;
    unsafe {
        let big = LoadImageW(std::ptr::null_mut(), path_w.as_ptr(), IMAGE_ICON, 48, 48, LR_LOADFROMFILE);
        let small = LoadImageW(std::ptr::null_mut(), path_w.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE);
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, 1, big as isize);
        }
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, 0, small as isize);
        }
    }
}

fn open_folder_in_explorer(path: &Path) {
    if path.exists() {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
}

fn pick_folder_dialog(initial: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let init = initial.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
         $d.SelectedPath = '{init}'; \
         if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.SelectedPath }}"
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if chosen.is_empty() {
        None
    } else {
        Some(chosen)
    }
}

fn trim_process_memory() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}

fn main() {
    if !ensure_single_instance() {
        return;
    }

    set_app_user_model_id();
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "--disk-cache-size=33554432 --media-cache-size=16777216 --disable-gpu-shader-disk-cache --disable-background-networking --disable-component-update --disable-default-apps --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
    );

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "webhook_musicas=info".into()),
        )
        .init();

    let base_dir = default_base_dir();
    let env = EnvConfig::load_from_env(Some(&base_dir.join(".env")));
    let config_path = base_dir.join("config.json");
    let cfg = AppConfig::load(&config_path, &base_dir);
    let _ = cfg.quick_dir(&base_dir);
    let _ = cfg.clients_dir_path(&base_dir);

    let config = Arc::new(RwLock::new(cfg.clone()));
    let db = Database::open(&base_dir.join("processados.db")).expect("SQLite init failed");
    let db_for_shutdown = db.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio runtime init failed");

    let queue = rt.block_on(async {
        downloader::limpar_temp(&base_dir);
        let q = DownloadQueue::new_with_db(
            cfg.max_concurrent_downloads,
            cfg.fallback_direct_audio,
            base_dir.clone(),
            env.clone(),
            Some(db.clone()),
        );
        q.set_quality_options(&cfg.mp3_bitrate, cfg.mp4_max_height, &cfg.agy_model)
            .await;
        let restored = q.restore_pending_from_db().await;
        if restored > 0 {
            info!("Fila restaurada do SQLite: {restored} itens pendentes (iniciada pausada por segurança).");
        }
        q
    });

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let webhook_state = WebhookState {
        queue: Arc::clone(&queue),
        db,
        env: env.clone(),
        config: Arc::clone(&config),
        config_path: config_path.clone(),
        base_dir: base_dir.clone(),
        on_config_changed: Some({
            let proxy = proxy.clone();
            Arc::new(move |new_cfg| {
                let _ = proxy.send_event(UserEvent::ConfigUpdated(new_cfg.clone()));
            })
        }),
        on_toast: Some({
            let proxy = proxy.clone();
            Arc::new(move |msg| {
                let _ = proxy.send_event(UserEvent::Toast(msg));
            })
        }),
    };

    let ipc_port = rt
        .block_on(webhook::start_servers(webhook_state))
        .unwrap_or(0);
    info!("LanAPP iniciado (IPC port: {ipc_port})");

    let tray = TrayController::new(&cfg.clipboard_mode, {
        let proxy = proxy.clone();
        move |cmd| {
            let _ = proxy.send_event(UserEvent::Tray(cmd));
        }
    })
    .ok();

    let shutdown_flag = Arc::new(AtomicBool::new(false));
    {
        let q = Arc::clone(&queue);
        let cfg_ref = Arc::clone(&config);
        let base = base_dir.clone();
        let handle = rt.handle().clone();
        let proxy_popup = proxy.clone();
        let proxy_toast = proxy.clone();

        popup::spawn_clipboard_watcher(
            Arc::clone(&config),
            Arc::clone(&shutdown_flag),
            move |url| {
                let (quick_dir, fmt) = {
                    let c = cfg_ref.read().unwrap();
                    let dir = c
                        .quick_dir(&base)
                        .unwrap_or_else(|_| base.join("downloads_rapidos"));
                    (dir.to_string_lossy().into_owned(), c.default_quick_format.clone())
                };
                let q = Arc::clone(&q);
                let pt = proxy_toast.clone();
                handle.spawn(async move {
                    let plat = url_utils::identificar_plataforma(&url);
                    q.enqueue(url, quick_dir, "Captura Rápida", &fmt, "clipboard")
                        .await;
                    let _ = pt.send_event(UserEvent::Toast(format!(
                        "Captura automática: {plat} ({fmt})"
                    )));
                });
            },
            move |trigger| {
                let _ = proxy_popup.send_event(UserEvent::ShowPopup(trigger));
            },
        );
    }

    // Subscreve eventos da fila e envia ao event loop
    {
        let mut rx = queue.subscribe();
        let proxy = proxy.clone();
        rt.spawn(async move {
            while let Ok(ev) = rx.recv().await {
                if proxy.send_event(UserEvent::Queue(ev)).is_err() {
                    break;
                }
            }
        });
    }

    let main_window = WindowBuilder::new()
        .with_title(APP_TITLE)
        .with_inner_size(LogicalSize::new(1060.0, 730.0))
        .with_min_inner_size(LogicalSize::new(860.0, 600.0))
        .build(&event_loop)
        .expect("Falha ao criar janela principal");

    apply_window_icon(&main_window);

    let main_webview = build_main_webview(
        &main_window,
        &rt,
        Arc::clone(&queue),
        Arc::clone(&config),
        config_path.clone(),
        base_dir.clone(),
        env.clone(),
        proxy.clone(),
    )
    .expect("Falha ao criar WebView principal");

    let mut main_visible = true;
    let mut exiting = false;
    let mut active_main_tab = String::from("url");
    let mut last_theme = cfg.theme.clone();
    let mut browser = BrowserManager::new(&base_dir).expect("Falha ao inicializar BrowserManager");
    let mut popup_win: Option<PopupWindow> = None;

    event_loop.run(move |event, elwt, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(phys_size),
                ..
            } => {
                if window_id == main_window.id() && phys_size.width > 0 && phys_size.height > 0 {
                    let sf = main_window.scale_factor();
                    let log = phys_size.to_logical::<f64>(sf);
                    let _ = main_webview.set_bounds(Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(log.width, log.height).into(),
                    });
                    browser.reapply_viewport();
                }
            }

            Event::WindowEvent {
                window_id,
                event: WindowEvent::ScaleFactorChanged { new_inner_size, .. },
                ..
            } => {
                if window_id == main_window.id()
                    && new_inner_size.width > 0
                    && new_inner_size.height > 0
                {
                    let sf = main_window.scale_factor();
                    let log = new_inner_size.to_logical::<f64>(sf);
                    let _ = main_webview.set_bounds(Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(log.width, log.height).into(),
                    });
                    browser.reapply_viewport();
                }
            }

            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(pw) = &popup_win {
                    if pw.window.id() == window_id {
                        popup_win = None;
                        trim_process_memory();
                        return;
                    }
                }
                if window_id == main_window.id() {
                    if exiting {
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                    let close_to_tray = config.read().unwrap().close_to_tray;
                    let active = rt.block_on(queue.count_active());
                    if close_to_tray || active > 0 {
                        browser.set_visible(false);
                        main_window.set_visible(false);
                        main_visible = false;
                        spawn_cookie_save(&browser, &rt, &base_dir, &proxy, None, false);
                        trim_process_memory();
                    } else {
                        let _ = proxy.send_event(UserEvent::Shutdown);
                    }
                }
            }

            Event::UserEvent(ev) => match ev {
                UserEvent::Tray(cmd) => match cmd {
                    TrayCommand::OpenApp => {
                        main_window.set_visible(true);
                        main_window.set_minimized(false);
                        main_window.set_focus();
                        main_visible = true;
                        sync_main_ui(&rt, &main_webview, &queue, &config);
                        if active_main_tab == "explore" {
                            browser.set_visible(true);
                            push_browser_state(&browser, &main_webview);
                        }
                    }
                    TrayCommand::OpenBrowser => {
                        main_window.set_visible(true);
                        main_window.set_minimized(false);
                        main_window.set_focus();
                        main_visible = true;
                        active_main_tab = "explore".to_string();
                        sync_main_ui(&rt, &main_webview, &queue, &config);
                        if browser.is_empty() {
                            let cur_theme = config.read().unwrap().theme.clone();
                            create_browser_tab(
                                &mut browser,
                                &main_window,
                                None,
                                &cur_theme,
                                &proxy,
                            );
                        }
                        browser.set_visible(true);
                        let _ = main_webview.evaluate_script(
                            "window.__lanapp && window.__lanapp.switchTab && window.__lanapp.switchTab('explore');",
                        );
                        push_browser_state(&browser, &main_webview);
                    }
                    TrayCommand::ToggleClipboard => {
                        let updated = {
                            let mut cfg = config.write().unwrap();
                            cfg.clipboard_mode = if cfg.clipboard_mode == "off" {
                                "popup".to_string()
                            } else {
                                "off".to_string()
                            };
                            let _ = cfg.save(&config_path);
                            cfg.clone()
                        };
                        if let Some(t) = &tray {
                            t.update_clipboard_label(&updated.clipboard_mode);
                        }
                        if main_visible {
                            if let Ok(json_cfg) = serde_json::to_string(&updated) {
                                let _ = main_webview.evaluate_script(&format!(
                                    "window.__lanapp && window.__lanapp.onConfig({json_cfg});"
                                ));
                            }
                        }
                    }
                    TrayCommand::Exit => {
                        let active = rt.block_on(queue.count_active());
                        if active > 0 {
                            main_window.set_visible(true);
                            main_window.set_minimized(false);
                            main_window.set_focus();
                            main_visible = true;
                            sync_main_ui(&rt, &main_webview, &queue, &config);
                            if active_main_tab == "explore" {
                                browser.set_visible(true);
                                push_browser_state(&browser, &main_webview);
                            }
                            let _ = main_webview.evaluate_script(
                                "window.__lanapp && window.__lanapp.onToast('Há downloads ativos! Pause ou cancele antes de sair.');",
                            );
                        } else {
                            let _ = proxy.send_event(UserEvent::Shutdown);
                        }
                    }
                },

                UserEvent::ShowPopup(trigger) => {
                    popup_win = None;
                    let timeout_sec = config.read().unwrap().popup_timeout_sec;
                    let p = proxy.clone();
                    match popup::create_popup_window(elwt, &trigger, timeout_sec, move |url, action| {
                        let _ = p.send_event(UserEvent::PopupAction { url, action });
                    }) {
                        Ok(pw) => popup_win = Some(pw),
                        Err(err) => warn!("Falha ao abrir popup de captura: {err}"),
                    }
                }

                UserEvent::PopupAction { url, action } => {
                    popup_win = None;
                    if action == "ignore" || action == "close" {
                        return;
                    }
                    let q = Arc::clone(&queue);
                    let cfg_ref = Arc::clone(&config);
                    let cfg_path = config_path.clone();
                    let base = base_dir.clone();
                    let p = proxy.clone();

                    rt.spawn(async move {
                        let (quick_dir, default_fmt) = {
                            let c = cfg_ref.read().unwrap();
                            let d = c
                                .quick_dir(&base)
                                .unwrap_or_else(|_| base.join("downloads_rapidos"));
                            (d, c.default_quick_format.clone())
                        };

                        if action.eq_ignore_ascii_case("silent") {
                            let updated = {
                                let mut c = cfg_ref.write().unwrap();
                                c.clipboard_mode = "silent".to_string();
                                let _ = c.save(&cfg_path);
                                c.clone()
                            };
                            let _ = p.send_event(UserEvent::ConfigUpdated(updated));
                            q.enqueue(
                                url,
                                quick_dir.to_string_lossy().into_owned(),
                                "Captura Rápida",
                                default_fmt,
                                "clipboard",
                            )
                            .await;
                        } else if action.eq_ignore_ascii_case("playlist") {
                            let _ = p.send_event(UserEvent::Toast("Lendo playlist...".into()));
                            match q
                                .enqueue_playlist(
                                    &url,
                                    &quick_dir,
                                    "Playlist Rápida",
                                    &default_fmt,
                                    "clipboard",
                                    None,
                                )
                                .await
                            {
                                Ok((title, added)) => {
                                    let _ = p.send_event(UserEvent::Toast(format!(
                                        "Playlist '{title}': {} itens na fila.",
                                        added.len()
                                    )));
                                }
                                Err(err) => {
                                    let _ = p.send_event(UserEvent::Toast(
                                        downloader::traduzir_erro(&err.to_string()),
                                    ));
                                }
                            }
                        } else {
                            let fmt = if action.eq_ignore_ascii_case("MP4") {
                                "MP4"
                            } else {
                                "MP3"
                            };
                            q.enqueue(
                                url,
                                quick_dir.to_string_lossy().into_owned(),
                                "Captura Rápida",
                                fmt,
                                "clipboard",
                            )
                            .await;
                        }
                    });
                }

                UserEvent::OpenBrowser(url_opt) => {
                    main_window.set_visible(true);
                    main_window.set_minimized(false);
                    main_window.set_focus();
                    main_visible = true;
                    active_main_tab = "explore".to_string();
                    let cur_theme = config.read().unwrap().theme.clone();
                    if url_opt.as_deref().is_some_and(|s| s.starts_with("http")) || browser.is_empty() {
                        create_browser_tab(
                            &mut browser,
                            &main_window,
                            url_opt.as_deref(),
                            &cur_theme,
                            &proxy,
                        );
                    }
                    browser.set_visible(true);
                    let _ = main_webview.evaluate_script(
                        "window.__lanapp && window.__lanapp.switchTab && window.__lanapp.switchTab('explore');",
                    );
                    push_browser_state(&browser, &main_webview);
                }

                UserEvent::BrowserTabNew(url_opt) => {
                    let cur_theme = config.read().unwrap().theme.clone();
                    create_browser_tab(
                        &mut browser,
                        &main_window,
                        url_opt.as_deref(),
                        &cur_theme,
                        &proxy,
                    );
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserTabClose(id) => {
                    browser.close_tab(id);
                    if browser.is_empty() {
                        let cur_theme = config.read().unwrap().theme.clone();
                        create_browser_tab(&mut browser, &main_window, None, &cur_theme, &proxy);
                    }
                    trim_process_memory();
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserTabSwitch(id) => {
                    if browser.switch_tab(id) && main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserTabCycle(delta) => {
                    if browser.cycle_tab(delta).is_some() && main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserNavigate(input) => {
                    let cur_theme = config.read().unwrap().theme.clone();
                    if browser.is_empty() {
                        create_browser_tab(
                            &mut browser,
                            &main_window,
                            Some(&input),
                            &cur_theme,
                            &proxy,
                        );
                    } else {
                        browser.navigate_active(&input, &cur_theme);
                    }
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserBack => browser.go_back(),
                UserEvent::BrowserForward => browser.go_forward(),
                UserEvent::BrowserReload => browser.reload(),

                UserEvent::BrowserHome => {
                    let cur_theme = config.read().unwrap().theme.clone();
                    browser.go_home_active(&cur_theme);
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::BrowserSetViewport { x, y, w, h } => {
                    browser.set_viewport(x, y, w, h);
                }

                UserEvent::BrowserSetVisible(visible) => {
                    if visible {
                        active_main_tab = "explore".to_string();
                        if browser.is_empty() {
                            let cur_theme = config.read().unwrap().theme.clone();
                            create_browser_tab(
                                &mut browser,
                                &main_window,
                                None,
                                &cur_theme,
                                &proxy,
                            );
                        }
                    }
                    browser.set_visible(visible && main_visible);
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::MainTabChanged(tab) => {
                    active_main_tab = tab.clone();
                    if tab == "explore" {
                        if browser.is_empty() {
                            let cur_theme = config.read().unwrap().theme.clone();
                            create_browser_tab(
                                &mut browser,
                                &main_window,
                                None,
                                &cur_theme,
                                &proxy,
                            );
                        }
                        browser.set_visible(main_visible);
                        if main_visible {
                            push_browser_state(&browser, &main_webview);
                        }
                    } else {
                        browser.set_visible(false);
                    }
                }

                UserEvent::BrowserSyncCookies { notify_ui } => {
                    spawn_cookie_save(&browser, &rt, &base_dir, &proxy, None, notify_ui);
                }

                UserEvent::BrowserDownloadActive {
                    formato,
                    cliente,
                    is_playlist,
                    limit,
                } => {
                    let url = browser
                        .active_tab()
                        .map(|t| {
                            if t.url.starts_with("http") {
                                t.url.clone()
                            } else {
                                t.webview.url().unwrap_or_default()
                            }
                        })
                        .unwrap_or_default();
                    if !url.starts_with("http") {
                        let _ = proxy.send_event(UserEvent::Toast(
                            "Abra um vídeo ou site antes de baixar.".into(),
                        ));
                        return;
                    }
                    spawn_cookie_save(&browser, &rt, &base_dir, &proxy, None, false);
                    dispatch_browser_download(
                        &rt,
                        &queue,
                        &config,
                        &base_dir,
                        &proxy,
                        None,
                        url,
                        formato,
                        is_playlist,
                        limit,
                        cliente,
                    );
                }

                UserEvent::BrowserTitleChanged { tab_id, title } => {
                    browser.update_tab_title(tab_id, title);
                    if main_visible {
                        push_browser_state(&browser, &main_webview);
                    }
                }

                UserEvent::FocusOmnibox => {
                    if main_visible {
                        let _ = main_webview.focus();
                        let _ = main_webview.evaluate_script(
                            "window.__lanapp && window.__lanapp.focusOmnibox && window.__lanapp.focusOmnibox();",
                        );
                    }
                }

                UserEvent::BrowserIpc { tab_id, cmd } => match cmd {
                    BrowserIpcCommand::GoHome => {
                        let cur_theme = config.read().unwrap().theme.clone();
                        browser.go_home_tab(tab_id, &cur_theme);
                        if main_visible {
                            push_browser_state(&browser, &main_webview);
                        }
                    }
                    BrowserIpcCommand::UrlChanged { url } => {
                        browser.update_tab_url(tab_id, url);
                        if main_visible {
                            push_browser_state(&browser, &main_webview);
                        }
                    }
                    BrowserIpcCommand::FocusOmnibox => {
                        let _ = proxy.send_event(UserEvent::FocusOmnibox);
                    }
                    BrowserIpcCommand::NewTab => {
                        let _ = proxy.send_event(UserEvent::BrowserTabNew(None));
                    }
                    BrowserIpcCommand::CloseTab => {
                        let _ = proxy.send_event(UserEvent::BrowserTabClose(tab_id));
                    }
                    BrowserIpcCommand::NextTab => {
                        let _ = proxy.send_event(UserEvent::BrowserTabCycle(1));
                    }
                    BrowserIpcCommand::PrevTab => {
                        let _ = proxy.send_event(UserEvent::BrowserTabCycle(-1));
                    }
                    BrowserIpcCommand::ShortcutDownload { formato } => {
                        if main_visible {
                            let fmt_json =
                                serde_json::to_string(&formato).unwrap_or_else(|_| "\"MP3\"".into());
                            let _ = main_webview.evaluate_script(&format!(
                                "window.__lanapp && window.__lanapp.shortcutDownload && window.__lanapp.shortcutDownload({fmt_json});"
                            ));
                        }
                    }
                    BrowserIpcCommand::GetClients { id } => {
                        let dir = {
                            let c = config.read().unwrap();
                            c.clients_dir_path(&base_dir)
                                .unwrap_or_else(|_| base_dir.join("clientes"))
                        };
                        let mut clients = Vec::new();
                        if let Ok(entries) = std::fs::read_dir(&dir) {
                            for entry in entries.flatten() {
                                if entry.path().is_dir() {
                                    if let Some(name) = entry.file_name().to_str() {
                                        clients.push(name.to_string());
                                    }
                                }
                            }
                        }
                        clients.sort();
                        let val = serde_json::to_string(&clients).unwrap_or_else(|_| "[]".into());
                        let _ = proxy.send_event(UserEvent::EvalBrowserTab {
                            tab_id,
                            js: format!("window.__lanapp_explore_resolve({id}, true, {val});"),
                        });
                    }
                    BrowserIpcCommand::SyncCookies { id } => {
                        spawn_cookie_save(&browser, &rt, &base_dir, &proxy, Some((tab_id, id)), false);
                    }
                    BrowserIpcCommand::Download {
                        id,
                        formato,
                        target_url,
                        is_playlist,
                        limit,
                        cliente,
                    } => {
                        let mut url = target_url.trim().to_string();
                        if url.is_empty() {
                            url = browser
                                .tab_by_id_mut(tab_id)
                                .map(|t| t.webview.url().unwrap_or_default())
                                .unwrap_or_default();
                        }
                        spawn_cookie_save(&browser, &rt, &base_dir, &proxy, None, false);
                        if !url.starts_with("http") {
                            let _ = proxy.send_event(UserEvent::EvalBrowserTab {
                                tab_id,
                                js: format!(
                                    "window.__lanapp_explore_resolve({id}, true, \"Abra um vídeo primeiro\");"
                                ),
                            });
                            return;
                        }
                        dispatch_browser_download(
                            &rt,
                            &queue,
                            &config,
                            &base_dir,
                            &proxy,
                            Some((tab_id, id)),
                            url,
                            formato,
                            is_playlist,
                            limit,
                            cliente,
                        );
                    }
                },

                UserEvent::EvalMain(js) => {
                    if main_visible {
                        let _ = main_webview.evaluate_script(&js);
                    }
                }

                UserEvent::EvalBrowserTab { tab_id, js } => {
                    if let Some(tab) = browser.tab_by_id_mut(tab_id) {
                        let _ = tab.webview.evaluate_script(&js);
                    }
                }

                UserEvent::Queue(qev) => {
                    if let Some(t) = &tray {
                        let (dl, qd) = rt.block_on(queue.counts_summary());
                        t.update_tooltip(dl, qd);
                    }
                    if !main_visible {
                        return;
                    }
                    match qev {
                        QueueEvent::ItemAdded(snap)
                        | QueueEvent::ItemUpdated(snap)
                        | QueueEvent::ItemDone(snap) => {
                            if let Ok(json_item) = serde_json::to_string(&snap) {
                                let _ = main_webview.evaluate_script(&format!(
                                    "window.__lanapp && window.__lanapp.onItem({json_item});"
                                ));
                            }
                        }
                        QueueEvent::ItemRemoved(id) => {
                            if let Ok(json_id) = serde_json::to_string(&id) {
                                let _ = main_webview.evaluate_script(&format!(
                                    "window.__lanapp && window.__lanapp.onRemoved({json_id});"
                                ));
                            }
                        }
                        QueueEvent::OrderChanged(ids) => {
                            if let Ok(json_ids) = serde_json::to_string(&ids) {
                                let _ = main_webview.evaluate_script(&format!(
                                    "window.__lanapp && window.__lanapp.onOrder({json_ids});"
                                ));
                            }
                        }
                        QueueEvent::QueuePausedChanged(paused) => {
                            let _ = main_webview.evaluate_script(&format!(
                                "window.__lanapp && window.__lanapp.onQueueState({{\"paused\":{paused}}});"
                            ));
                        }
                    }
                }

                UserEvent::ConfigUpdated(new_cfg) => {
                    if new_cfg.theme != last_theme {
                        last_theme = new_cfg.theme.clone();
                        browser.reload_home_tabs(&last_theme);
                    }
                    if let Some(t) = &tray {
                        t.update_clipboard_label(&new_cfg.clipboard_mode);
                    }
                    if main_visible {
                        if let Ok(json_cfg) = serde_json::to_string(&new_cfg) {
                            let _ = main_webview.evaluate_script(&format!(
                                "window.__lanapp && window.__lanapp.onConfig({json_cfg});"
                            ));
                        }
                    }
                }

                UserEvent::Toast(msg) => {
                    if main_visible {
                        if let Ok(json_msg) = serde_json::to_string(&msg) {
                            let _ = main_webview.evaluate_script(&format!(
                                "window.__lanapp && window.__lanapp.onToast({json_msg});"
                            ));
                        }
                    }
                }

                UserEvent::Shutdown => {
                    exiting = true;
                    shutdown_flag.store(true, Ordering::Relaxed);
                    let saved = browser.export_all_cookies(&base_dir.join("cookies.txt"));
                    if saved > 0 {
                        info!("Shutdown: {saved} cookies sincronizados.");
                    }
                    browser.destroy_all();
                    popup_win = None;
                    rt.block_on(queue.shutdown());
                    downloader::limpar_temp(&base_dir);
                    db_for_shutdown.checkpoint_and_trim();
                    *control_flow = ControlFlow::Exit;
                }
            },

            _ => {}
        }
    });
}

fn create_browser_tab(
    browser: &mut BrowserManager,
    main_window: &Window,
    url_opt: Option<&str>,
    theme: &str,
    proxy: &EventLoopProxy<UserEvent>,
) {
    let p_ipc = proxy.clone();
    let p_new = proxy.clone();
    let p_title = proxy.clone();
    if let Err(err) = browser.new_tab(
        main_window,
        url_opt,
        theme,
        move |tab_id, cmd| {
            let _ = p_ipc.send_event(UserEvent::BrowserIpc { tab_id, cmd });
        },
        move |url| {
            let _ = p_new.send_event(UserEvent::BrowserTabNew(url));
        },
        move |tab_id, title| {
            let _ = p_title.send_event(UserEvent::BrowserTitleChanged { tab_id, title });
        },
    ) {
        warn!("Falha ao criar aba do navegador Explorar: {err}");
        let _ = proxy.send_event(UserEvent::Toast(
            "Erro ao abrir aba do navegador.".into(),
        ));
    }
}

fn push_browser_state(browser: &BrowserManager, main_webview: &WebView) {
    let tabs = browser.list_tabs();
    if let Ok(json_tabs) = serde_json::to_string(&tabs) {
        let _ = main_webview.evaluate_script(&format!(
            "window.__lanapp && window.__lanapp.onBrowserTabs && window.__lanapp.onBrowserTabs({json_tabs});"
        ));
    }
}

fn spawn_cookie_save(
    browser: &BrowserManager,
    rt: &tokio::runtime::Runtime,
    base_dir: &Path,
    proxy: &EventLoopProxy<UserEvent>,
    reply_to: Option<(u64, u64)>,
    notify_ui: bool,
) {
    let (raw, host) = browser.snapshot_cookies_one_tab();
    let destino = base_dir.join("cookies.txt");
    let p = proxy.clone();
    rt.spawn(async move {
        let count = tokio::task::spawn_blocking(move || {
            browser::merge_and_save_cookies(raw, &host, &destino)
        })
        .await
        .unwrap_or(0);

        let msg = if count > 0 {
            format!("{count} cookies salvos")
        } else {
            "Cookies preservados".to_string()
        };

        if let Some((tab_id, req_id)) = reply_to {
            let val = serde_json::to_string(&msg).unwrap_or_else(|_| "\"OK\"".into());
            let _ = p.send_event(UserEvent::EvalBrowserTab {
                tab_id,
                js: format!("window.__lanapp_explore_resolve({req_id}, true, {val});"),
            });
        }
        if notify_ui {
            let _ = p.send_event(UserEvent::Toast(msg));
        }
        let _ = p.send_event(UserEvent::EvalMain(
            "window.__lanapp && window.__lanapp.refreshCookieSessions && window.__lanapp.refreshCookieSessions();".into(),
        ));
    });
}

#[allow(clippy::too_many_arguments)]
fn dispatch_browser_download(
    rt: &tokio::runtime::Runtime,
    queue: &Arc<DownloadQueue>,
    config: &Arc<RwLock<AppConfig>>,
    base_dir: &Path,
    proxy: &EventLoopProxy<UserEvent>,
    reply_to: Option<(u64, u64)>,
    url: String,
    formato: String,
    is_playlist: bool,
    limit: usize,
    cliente: String,
) {
    let fmt = if formato.to_ascii_uppercase().contains("MP4") {
        "MP4".to_string()
    } else {
        "MP3".to_string()
    };
    let q = Arc::clone(queue);
    let cfg_ref = Arc::clone(config);
    let base = base_dir.to_path_buf();
    let p = proxy.clone();
    let cliente_clean = url_utils::sanitizar_texto(&cliente);

    rt.spawn(async move {
        let (dest_dir, dest_label) = {
            let c = cfg_ref.read().unwrap();
            if !cliente_clean.is_empty() {
                let cd = c
                    .clients_dir_path(&base)
                    .unwrap_or_else(|_| base.join("clientes"));
                let folder = cd.join(&cliente_clean);
                let _ = std::fs::create_dir_all(&folder);
                (folder, cliente_clean.clone())
            } else {
                let qd = c
                    .quick_dir(&base)
                    .unwrap_or_else(|_| base.join("downloads_rapidos"));
                (qd, "Captura Rápida".to_string())
            }
        };
        if is_playlist {
            let lim = if limit > 0 { Some(limit) } else { None };
            if let Some((tab_id, req_id)) = reply_to {
                let _ = p.send_event(UserEvent::EvalBrowserTab {
                    tab_id,
                    js: format!(
                        "window.__lanapp_explore_resolve({req_id}, true, \"Playlist na fila!\");"
                    ),
                });
            }
            let _ = p.send_event(UserEvent::Toast("Lendo playlist...".into()));
            match q
                .enqueue_playlist(&url, &dest_dir, &dest_label, &fmt, "browser", lim)
                .await
            {
                Ok((title, added)) => {
                    let _ = p.send_event(UserEvent::Toast(format!(
                        "Playlist '{title}': {} itens na fila ({fmt}).",
                        added.len()
                    )));
                }
                Err(err) => {
                    let _ = p.send_event(UserEvent::Toast(downloader::traduzir_erro(
                        &err.to_string(),
                    )));
                }
            }
        } else {
            q.enqueue(
                url,
                dest_dir.to_string_lossy().into_owned(),
                &dest_label,
                &fmt,
                "browser",
            )
            .await;
            let msg = if !cliente_clean.is_empty() {
                format!("{fmt} -> {dest_label}!")
            } else {
                format!("{fmt} na fila!")
            };
            if let Some((tab_id, req_id)) = reply_to {
                let val = serde_json::to_string(&msg).unwrap();
                let _ = p.send_event(UserEvent::EvalBrowserTab {
                    tab_id,
                    js: format!("window.__lanapp_explore_resolve({req_id}, true, {val});"),
                });
            }
            let _ = p.send_event(UserEvent::Toast(msg));
        }
    });
}

fn sync_main_ui(
    rt: &tokio::runtime::Runtime,
    webview: &WebView,
    queue: &Arc<DownloadQueue>,
    config: &Arc<RwLock<AppConfig>>,
) {
    let cfg = config.read().unwrap().clone();
    if let Ok(json_cfg) = serde_json::to_string(&cfg) {
        let _ = webview.evaluate_script(&format!(
            "window.__lanapp && window.__lanapp.onConfig({json_cfg});"
        ));
    }
    let (items, paused) = rt.block_on(async {
        (queue.get_ordered_items().await, queue.is_paused().await)
    });
    let _ = webview.evaluate_script(&format!(
        "window.__lanapp && window.__lanapp.onQueueState({{\"paused\":{paused}}});"
    ));
    for it in items {
        if let Ok(json_it) = serde_json::to_string(&it) {
            let _ = webview.evaluate_script(&format!(
                "window.__lanapp && window.__lanapp.onItem({json_it});"
            ));
        }
    }
}

fn build_main_webview(
    window: &Window,
    rt: &tokio::runtime::Runtime,
    queue: Arc<DownloadQueue>,
    config: Arc<RwLock<AppConfig>>,
    config_path: PathBuf,
    base_dir: PathBuf,
    env: EnvConfig,
    proxy: EventLoopProxy<UserEvent>,
) -> anyhow::Result<WebView> {
    const INDEX_HTML: &str = include_str!("../ui/index.html");
    const STYLES_CSS: &str = include_str!("../ui/styles.css");
    const APP_JS: &str = include_str!("../ui/app.js");

    let handle = rt.handle().clone();
    let sf = window.scale_factor();
    let init_log = window.inner_size().to_logical::<f64>(sf);
    let init_bounds = Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(init_log.width.max(1.0), init_log.height.max(1.0)).into(),
    };

    let webview = WebViewBuilder::new()
        .with_bounds(init_bounds)
        .with_custom_protocol("lanapp".into(), |_id, request| {
            let path = request.uri().path();
            let (body, mime) = match path {
                "/styles.css" => (STYLES_CSS.as_bytes(), "text/css; charset=utf-8"),
                "/app.js" => (APP_JS.as_bytes(), "application/javascript; charset=utf-8"),
                _ => (INDEX_HTML.as_bytes(), "text/html; charset=utf-8"),
            };
            http::Response::builder()
                .status(200)
                .header(http::header::CONTENT_TYPE, mime)
                .body(std::borrow::Cow::Borrowed(body))
                .unwrap()
        })
        .with_initialization_script(MAIN_BRIDGE_JS)
        .with_url("http://lanapp.localhost/index.html")
        .with_ipc_handler(move |req| {
            let Ok(msg) = serde_json::from_str::<MainIpcRequest>(req.body()) else {
                return;
            };
            let q = Arc::clone(&queue);
            let cfg_ref = Arc::clone(&config);
            let cfg_path = config_path.clone();
            let base = base_dir.clone();
            let env_c = env.clone();
            let p = proxy.clone();

            handle.spawn(async move {
                let result = handle_main_ipc(
                    &msg.method,
                    &msg.args,
                    &q,
                    &cfg_ref,
                    &cfg_path,
                    &base,
                    &env_c,
                    &p,
                )
                .await;

                let js = match result {
                    Ok(val) => {
                        let json_val = serde_json::to_string(&val).unwrap_or_else(|_| "null".into());
                        format!("window.__lanapp_resolve({}, true, {json_val});", msg.id)
                    }
                    Err(err) => {
                        let json_err =
                            serde_json::to_string(&err.to_string()).unwrap_or_else(|_| "\"Erro\"".into());
                        format!("window.__lanapp_resolve({}, false, {json_err});", msg.id)
                    }
                };
                let _ = p.send_event(UserEvent::EvalMain(js));
            });
        })
        .build_as_child(window)?;

    Ok(webview)
}

async fn handle_main_ipc(
    method: &str,
    args: &[Value],
    queue: &Arc<DownloadQueue>,
    config: &Arc<RwLock<AppConfig>>,
    config_path: &Path,
    base_dir: &Path,
    env: &EnvConfig,
    proxy: &EventLoopProxy<UserEvent>,
) -> anyhow::Result<Value> {
    match method {
        "get_state" => {
            let cfg = config.read().unwrap().clone();
            let items = queue.get_ordered_items().await;
            let queue_paused = queue.is_paused().await;
            Ok(json!({
                "cfg": cfg,
                "items": items,
                "queue_paused": queue_paused,
            }))
        }

        "paste_clipboard" => {
            let txt = popup::read_clipboard_text().unwrap_or_default();
            let links = url_utils::extrair_links(&txt, true);
            Ok(Value::String(links.join("\n")))
        }

        "enqueue_manual" => {
            let texto = args.first().and_then(|v| v.as_str()).unwrap_or("");
            let nome = args.get(1).and_then(|v| v.as_str()).unwrap_or("");
            let formato = args.get(2).and_then(|v| v.as_str()).unwrap_or("MP3");
            let expand_pl = args.get(3).and_then(|v| v.as_bool()).unwrap_or(false);
            let pl_limit = args
                .get(4)
                .and_then(|v| v.as_u64())
                .filter(|&n| n > 0)
                .map(|n| n as usize);

            let links = url_utils::extrair_links(texto, true);
            if links.is_empty() {
                return Ok(json!(0));
            }

            let sanitized = url_utils::sanitizar_texto(nome);
            let pasta_nome = if sanitized.is_empty() {
                Local::now().format("Cliente_%d-%m-%Y_%H-%M").to_string()
            } else {
                sanitized
            };
            let fmt = if formato.to_ascii_uppercase().contains("MP4") {
                "MP4"
            } else {
                "MP3"
            };
            let clients_dir = {
                let c = config.read().unwrap();
                c.clients_dir_path(base_dir)
                    .unwrap_or_else(|_| base_dir.join("clientes"))
            };
            let pasta = clients_dir.join(&pasta_nome);
            let _ = std::fs::create_dir_all(&pasta);
            let pasta_str = pasta.to_string_lossy().into_owned();

            let mut count = 0usize;
            for u in links {
                if expand_pl && url_utils::eh_playlist(&u) {
                    let q = Arc::clone(queue);
                    let pasta_pl = pasta.clone();
                    let cliente_pl = pasta_nome.clone();
                    let fmt_pl = fmt.to_string();
                    let p = proxy.clone();
                    tokio::spawn(async move {
                        let _ = p.send_event(UserEvent::Toast("Lendo playlist...".into()));
                        match q
                            .enqueue_playlist(&u, &pasta_pl, &cliente_pl, &fmt_pl, "manual", pl_limit)
                            .await
                        {
                            Ok((title, added)) => {
                                let _ = p.send_event(UserEvent::Toast(format!(
                                    "Playlist '{title}': {} itens na fila ({fmt_pl}).",
                                    added.len()
                                )));
                            }
                            Err(err) => {
                                let _ = p.send_event(UserEvent::Toast(
                                    downloader::traduzir_erro(&err.to_string()),
                                ));
                            }
                        }
                    });
                    count += 1;
                } else {
                    queue
                        .enqueue(u, pasta_str.clone(), pasta_nome.clone(), fmt, "manual")
                        .await;
                    count += 1;
                }
            }
            Ok(json!(count))
        }

        "pause_queue" => {
            queue.pause_queue().await;
            Ok(json!(true))
        }
        "resume_queue" => {
            queue.resume_queue().await;
            Ok(json!(false))
        }
        "pause_item" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.pause_item(id).await))
        }
        "resume_item" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.resume_item(id).await))
        }
        "cancel_item" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.cancel_item(id).await))
        }
        "delete_item" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.delete_item(id).await))
        }
        "move_top" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.move_top(id).await))
        }
        "move_up" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.move_up(id).await))
        }
        "retry_item" => {
            let id = args.first().and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(queue.retry_item(id).await.is_some()))
        }
        "retry_all_failed" => {
            let n = queue.retry_all_failed().await;
            Ok(json!(n))
        }
        "get_diagnostics" => {
            let diag = downloader::check_system_health(env).await;
            Ok(serde_json::to_value(diag)?)
        }
        "cleanup_storage" => {
            let freed_bytes = downloader::limpar_caches_e_calcular_economia(base_dir);
            trim_process_memory();
            let freed_mb = (freed_bytes as f64) / (1024.0 * 1024.0);
            Ok(json!({ "freed_bytes": freed_bytes, "freed_mb": (freed_mb * 10.0).round() / 10.0 }))
        }
        "clear_completed" => {
            queue.clear_completed().await;
            Ok(Value::Null)
        }

        "open_quick_dir" => {
            let dir = {
                let c = config.read().unwrap();
                c.quick_dir(base_dir)
                    .unwrap_or_else(|_| base_dir.join("downloads_rapidos"))
            };
            open_folder_in_explorer(&dir);
            Ok(Value::Null)
        }
        "open_clients_dir" => {
            let dir = {
                let c = config.read().unwrap();
                c.clients_dir_path(base_dir)
                    .unwrap_or_else(|_| base_dir.join("clientes"))
            };
            open_folder_in_explorer(&dir);
            Ok(Value::Null)
        }
        "open_folder" => {
            if let Some(p) = args.first().and_then(|v| v.as_str()) {
                open_folder_in_explorer(Path::new(p));
            }
            Ok(Value::Null)
        }
        "open_explore" | "open_browser" => {
            let url = args
                .first()
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let _ = proxy.send_event(UserEvent::OpenBrowser(url));
            Ok(Value::Null)
        }

        "pick_quick_dir" | "pick_folder" => {
            let cur = {
                let c = config.read().unwrap();
                c.quick_dir(base_dir)
                    .unwrap_or_else(|_| base_dir.join("downloads_rapidos"))
            };
            let chosen = tokio::task::spawn_blocking(move || pick_folder_dialog(&cur))
                .await
                .ok()
                .flatten();
            if let Some(ref path_str) = chosen {
                let updated = {
                    let mut c = config.write().unwrap();
                    c.quick_download_dir = path_str.clone();
                    let _ = c.save(config_path);
                    c.clone()
                };
                let _ = proxy.send_event(UserEvent::ConfigUpdated(updated));
            }
            Ok(Value::String(chosen.unwrap_or_default()))
        }

        "update_config" | "save_config" => {
            let patch = args.first().cloned().unwrap_or(Value::Null);
            let updated = {
                let mut c = config.write().unwrap();
                c.apply_patch(patch);
                let _ = c.save(config_path);
                c.clone()
            };
            queue
                .set_max_concurrent_downloads(updated.max_concurrent_downloads)
                .await;
            queue
                .set_fallback_direct_audio(updated.fallback_direct_audio)
                .await;
            queue
                .set_quality_options(
                    &updated.mp3_bitrate,
                    updated.mp4_max_height,
                    &updated.agy_model,
                )
                .await;
            let _ = proxy.send_event(UserEvent::ConfigUpdated(updated.clone()));
            Ok(serde_json::to_value(&updated)?)
        }

        "get_cookie_sessions" => {
            let sessions = downloader::diagnosticar_sessoes_cookies(base_dir);
            Ok(serde_json::to_value(sessions)?)
        }
        "main_tab_changed" => {
            let tab = args.first().and_then(|v| v.as_str()).unwrap_or("url");
            let _ = proxy.send_event(UserEvent::MainTabChanged(tab.to_string()));
            Ok(Value::Null)
        }
        "browser_set_visible" => {
            let visible = args.first().and_then(|v| v.as_bool()).unwrap_or(false);
            let _ = proxy.send_event(UserEvent::BrowserSetVisible(visible));
            Ok(Value::Null)
        }
        "browser_set_viewport" => {
            let x = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = args.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let w = args.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let h = args.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let _ = proxy.send_event(UserEvent::BrowserSetViewport { x, y, w, h });
            Ok(Value::Null)
        }
        "browser_tab_new" => {
            let url = args
                .first()
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string);
            let _ = proxy.send_event(UserEvent::BrowserTabNew(url));
            Ok(Value::Null)
        }
        "browser_tab_close" => {
            if let Some(id) = args.first().and_then(|v| v.as_u64()) {
                let _ = proxy.send_event(UserEvent::BrowserTabClose(id));
            }
            Ok(Value::Null)
        }
        "browser_tab_switch" => {
            if let Some(id) = args.first().and_then(|v| v.as_u64()) {
                let _ = proxy.send_event(UserEvent::BrowserTabSwitch(id));
            }
            Ok(Value::Null)
        }
        "browser_tab_cycle" => {
            let delta = args.first().and_then(|v| v.as_i64()).unwrap_or(1) as isize;
            let _ = proxy.send_event(UserEvent::BrowserTabCycle(delta));
            Ok(Value::Null)
        }
        "browser_navigate" => {
            let input = args.first().and_then(|v| v.as_str()).unwrap_or("");
            let _ = proxy.send_event(UserEvent::BrowserNavigate(input.to_string()));
            Ok(Value::Null)
        }
        "browser_back" => {
            let _ = proxy.send_event(UserEvent::BrowserBack);
            Ok(Value::Null)
        }
        "browser_forward" => {
            let _ = proxy.send_event(UserEvent::BrowserForward);
            Ok(Value::Null)
        }
        "browser_reload" => {
            let _ = proxy.send_event(UserEvent::BrowserReload);
            Ok(Value::Null)
        }
        "browser_home" => {
            let _ = proxy.send_event(UserEvent::BrowserHome);
            Ok(Value::Null)
        }
        "browser_sync_cookies" => {
            let _ = proxy.send_event(UserEvent::BrowserSyncCookies { notify_ui: true });
            Ok(Value::Null)
        }
        "browser_download" => {
            let formato = args
                .first()
                .and_then(|v| v.as_str())
                .unwrap_or("MP3")
                .to_string();
            let cliente = args
                .get(1)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let is_playlist = args.get(2).and_then(|v| v.as_bool()).unwrap_or(false);
            let limit = args.get(3).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let _ = proxy.send_event(UserEvent::BrowserDownloadActive {
                formato,
                cliente,
                is_playlist,
                limit,
            });
            Ok(Value::Null)
        }
        "get_clients" => {
            let dir = {
                let c = config.read().unwrap();
                c.clients_dir_path(base_dir)
                    .unwrap_or_else(|_| base_dir.join("clientes"))
            };
            let mut clients = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() {
                        if let Some(name) = entry.file_name().to_str() {
                            clients.push(name.to_string());
                        }
                    }
                }
            }
            clients.sort();
            Ok(json!(clients))
        }

        _ => Ok(Value::Null),
    }
}

const MAIN_BRIDGE_JS: &str = r#"
(function() {
  const pending = {};
  let seq = 0;

  window.__lanapp_resolve = function(id, ok, val) {
    const p = pending[id];
    if (!p) return;
    delete pending[id];
    if (ok) p.resolve(val);
    else p.reject(new Error(val));
  };

  function callApi(method, ...args) {
    return new Promise((resolve, reject) => {
      const id = ++seq;
      pending[id] = { resolve, reject };
      window.ipc.postMessage(JSON.stringify({ id, method, args }));
    });
  }

  const methods = [
    'get_state',
    'paste_clipboard',
    'enqueue_manual',
    'pause_queue',
    'resume_queue',
    'pause_item',
    'resume_item',
    'cancel_item',
    'delete_item',
    'move_top',
    'move_up',
    'retry_item',
    'retry_all_failed',
    'get_diagnostics',
    'cleanup_storage',
    'clear_completed',
    'open_quick_dir',
    'open_clients_dir',
    'open_folder',
    'open_explore',
    'open_browser',
    'pick_quick_dir',
    'pick_folder',
    'update_config',
    'save_config',
    'get_clients',
    'get_cookie_sessions',
    'main_tab_changed',
    'browser_set_visible',
    'browser_set_viewport',
    'browser_tab_new',
    'browser_tab_close',
    'browser_tab_switch',
    'browser_tab_cycle',
    'browser_navigate',
    'browser_back',
    'browser_forward',
    'browser_reload',
    'browser_home',
    'browser_sync_cookies',
    'browser_download'
  ];

  const api = {};
  for (const m of methods) {
    api[m] = (...args) => callApi(m, ...args);
  }

  window.pywebview = { api };
  window.addEventListener('DOMContentLoaded', () => {
    window.dispatchEvent(new CustomEvent('pywebviewready'));
  });
})();
"#;
