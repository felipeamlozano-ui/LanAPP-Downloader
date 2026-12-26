use anyhow::Result;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenApp,
    OpenBrowser,
    ToggleClipboard,
    Exit,
}

pub struct TrayController {
    _tray: TrayIcon,
    clipboard_item: MenuItem,
}

impl TrayController {
    pub fn new<F>(clipboard_mode: &str, on_command: F) -> Result<Self>
    where
        F: Fn(TrayCommand) + Send + Sync + 'static,
    {
        let icon = load_tray_icon()?;

        let open_item = MenuItem::new("Abrir LanAPP", true, None);
        let browser_item = MenuItem::new("Explorar Navegador", true, None);
        let clipboard_item = MenuItem::new(clipboard_label(clipboard_mode), true, None);
        let exit_item = MenuItem::new("Sair", true, None);

        let id_open = open_item.id().clone();
        let id_browser = browser_item.id().clone();
        let id_clipboard = clipboard_item.id().clone();
        let id_exit = exit_item.id().clone();

        let menu = Menu::new();
        menu.append(&open_item)?;
        menu.append(&browser_item)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&clipboard_item)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&exit_item)?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("LanAPP - Músicas & Vídeos")
            .with_icon(icon)
            .build()?;

        let on_cmd = std::sync::Arc::new(on_command);

        {
            let on_cmd = std::sync::Arc::clone(&on_cmd);
            let id_open = id_open.clone();
            let id_browser = id_browser.clone();
            let id_clipboard = id_clipboard.clone();
            let id_exit = id_exit.clone();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if event.id == id_open {
                    on_cmd(TrayCommand::OpenApp);
                } else if event.id == id_browser {
                    on_cmd(TrayCommand::OpenBrowser);
                } else if event.id == id_clipboard {
                    on_cmd(TrayCommand::ToggleClipboard);
                } else if event.id == id_exit {
                    on_cmd(TrayCommand::Exit);
                }
            }));
        }

        {
            let on_cmd = std::sync::Arc::clone(&on_cmd);
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    on_cmd(TrayCommand::OpenApp);
                }
                _ => {}
            }));
        }

        Ok(Self {
            _tray: tray,
            clipboard_item,
        })
    }

    pub fn update_clipboard_label(&self, mode: &str) {
        self.clipboard_item.set_text(clipboard_label(mode));
    }

    pub fn update_tooltip(&self, downloading: usize, queued: usize) {
        let tip = if downloading == 0 && queued == 0 {
            "LanAPP - Músicas & Vídeos".to_string()
        } else {
            format!("LanAPP — {downloading} baixando · {queued} na fila")
        };
        let _ = self._tray.set_tooltip(Some(tip));
    }
}

fn clipboard_label(mode: &str) -> &'static str {
    if mode == "off" {
        "Retomar Clipboard"
    } else {
        "Pausar Clipboard"
    }
}

fn load_tray_icon() -> Result<Icon> {
    const ICO_BYTES: &[u8] = include_bytes!("../app.ico");
    if let Ok(img) = image::load_from_memory_with_format(ICO_BYTES, image::ImageFormat::Ico) {
        let rgba = img.into_rgba8();
        let (w, h) = rgba.dimensions();
        if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), w, h) {
            return Ok(icon);
        }
    }

    // Fallback: ícone azul 32x32 com centro claro
    let (w, h) = (32u32, 32u32);
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            if dx * dx + dy * dy <= 64 {
                buf.extend_from_slice(&[255, 255, 255, 255]);
            } else {
                buf.extend_from_slice(&[37, 99, 235, 255]);
            }
        }
    }
    Icon::from_rgba(buf, w, h).map_err(|e| anyhow::anyhow!("Falha ao criar ícone da bandeja: {e}"))
}
