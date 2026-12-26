use std::path::Path;

use serde::{Deserialize, Serialize};
use tao::window::Window;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect, WebContext, WebView, WebViewBuilder};

pub struct BrowserTab {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub webview: WebView,
    pub is_home: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserTabInfo {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub is_home: bool,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct RawCookie {
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub name: String,
    pub value: String,
}

/// Gerenciador de abas do navegador integrado (WebView2 child HWNDs).
///
/// **Ordem de drop obrigatória**: `tabs` DEVE ser declarado ANTES de `context`
/// para que todos os `WebView` filhos sejam destruídos antes do `WebContext`
/// compartilhado (`browser_profile`).
pub struct BrowserManager {
    pub tabs: Vec<BrowserTab>,
    context: WebContext,
    active_tab_id: Option<u64>,
    next_tab_id: u64,
    viewport: Rect,
    visible: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action")]
pub enum BrowserIpcCommand {
    #[serde(rename = "ir_inicio")]
    GoHome,
    #[serde(rename = "sincronizar_cookies")]
    SyncCookies { id: u64 },
    #[serde(rename = "listar_clientes")]
    GetClients { id: u64 },
    #[serde(rename = "baixar")]
    Download {
        id: u64,
        formato: String,
        #[serde(default)]
        target_url: String,
        #[serde(default)]
        is_playlist: bool,
        #[serde(default)]
        limit: usize,
        #[serde(default)]
        cliente: String,
    },
    #[serde(rename = "url_changed")]
    UrlChanged { url: String },
    #[serde(rename = "focus_omnibox")]
    FocusOmnibox,
    #[serde(rename = "new_tab")]
    NewTab,
    #[serde(rename = "close_tab")]
    CloseTab,
    #[serde(rename = "next_tab")]
    NextTab,
    #[serde(rename = "prev_tab")]
    PrevTab,
    #[serde(rename = "shortcut_download")]
    ShortcutDownload { formato: String },
}

fn is_oauth_or_login_url(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    const OAUTH_PATTERNS: &[&str] = &[
        "accounts.google.com",
        "accounts.youtube.com",
        "myaccount.google.com",
        "facebook.com/dialog/oauth",
        "facebook.com/login",
        "instagram.com/accounts/login",
        "api.instagram.com/oauth",
        "appleid.apple.com",
    ];
    OAUTH_PATTERNS.iter().any(|pat| low.contains(pat))
}

pub fn normalize_address(input: &str) -> String {
    let v = input.trim();
    if v.is_empty() {
        return String::new();
    }
    let low = v.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        v.to_string()
    } else if v.contains('.') && !v.contains(' ') {
        format!("https://{v}")
    } else {
        let encoded = url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>();
        format!("https://www.youtube.com/results?search_query={encoded}")
    }
}

fn short_title_from_url(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let clean = host.strip_prefix("www.").unwrap_or(host);
            if !clean.is_empty() {
                return clean.to_string();
            }
        }
    }
    "Carregando...".to_string()
}

impl BrowserManager {
    pub fn new(base_dir: &Path) -> anyhow::Result<Self> {
        let profile_dir = base_dir.join("browser_profile");
        std::fs::create_dir_all(&profile_dir)?;

        let context = WebContext::new(Some(profile_dir));
        let viewport = Rect {
            position: LogicalPosition::new(0.0, 120.0).into(),
            size: LogicalSize::new(900.0, 500.0).into(),
        };

        Ok(Self {
            tabs: Vec::new(),
            context,
            active_tab_id: None,
            next_tab_id: 1,
            viewport,
            visible: false,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_tab(&self) -> Option<&BrowserTab> {
        let id = self.active_tab_id?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut BrowserTab> {
        let id = self.active_tab_id?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn active_webview(&self) -> Option<&WebView> {
        self.active_tab().map(|t| &t.webview)
    }

    pub fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut BrowserTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn set_viewport(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.viewport = Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(w, h).into(),
        };
        if self.visible {
            if let Some(tab) = self.active_tab() {
                let _ = tab.webview.set_bounds(self.viewport);
            }
        }
    }

    pub fn reapply_viewport(&self) {
        if self.visible {
            if let Some(tab) = self.active_tab() {
                let _ = tab.webview.set_bounds(self.viewport);
            }
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        let active_id = self.active_tab_id;
        for tab in &self.tabs {
            let show = visible && Some(tab.id) == active_id;
            let _ = tab.webview.set_visible(show);
            if show {
                let _ = tab.webview.set_bounds(self.viewport);
            }
        }
    }

    pub fn list_tabs(&self) -> Vec<BrowserTabInfo> {
        let active_id = self.active_tab_id;
        self.tabs
            .iter()
            .map(|t| BrowserTabInfo {
                id: t.id,
                title: t.title.clone(),
                url: t.url.clone(),
                is_home: t.is_home,
                active: Some(t.id) == active_id,
            })
            .collect()
    }

    pub fn new_tab<FIpc, FNew, FTitle>(
        &mut self,
        parent_window: &Window,
        url_opt: Option<&str>,
        theme: &str,
        on_ipc: FIpc,
        on_new_tab: FNew,
        on_title: FTitle,
    ) -> anyhow::Result<u64>
    where
        FIpc: Fn(u64, BrowserIpcCommand) + Send + Sync + 'static,
        FNew: Fn(Option<String>) + Send + Sync + 'static,
        FTitle: Fn(u64, String) + Send + Sync + 'static,
    {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;

        let is_dark = theme == "dark";
        let init_js = EXPLORE_INIT_JS
            .replace("__LANAPP_THEME__", if is_dark { "dark" } else { "light" })
            .replace("__LANAPP_TAB_ID__", &tab_id.to_string());

        let normalized_url = url_opt
            .map(normalize_address)
            .filter(|s| s.starts_with("http"));

        let mut builder = WebViewBuilder::with_web_context(&mut self.context)
            .with_bounds(self.viewport)
            .with_visible(self.visible)
            .with_initialization_script(&init_js)
            .with_document_title_changed_handler(move |title| {
                on_title(tab_id, title);
            })
            .with_new_window_req_handler(move |url| {
                if is_oauth_or_login_url(&url) {
                    return true;
                }
                let low = url.to_ascii_lowercase();
                if low.starts_with("http://") || low.starts_with("https://") {
                    on_new_tab(Some(url));
                }
                false
            })
            .with_ipc_handler(move |req| {
                if let Ok(cmd) = serde_json::from_str::<BrowserIpcCommand>(req.body()) {
                    on_ipc(tab_id, cmd);
                }
            });

        let (is_home, initial_url, initial_title) = if let Some(u) = normalized_url {
            builder = builder.with_url(&u);
            (false, u.clone(), short_title_from_url(&u))
        } else {
            builder = builder.with_html(start_page_html(is_dark));
            (true, String::new(), "Início".to_string())
        };

        let webview = builder.build_as_child(parent_window)?;

        // Oculta aba anteriormente ativa antes de ativar a nova
        for tab in &self.tabs {
            let _ = tab.webview.set_visible(false);
        }

        if self.visible {
            let _ = webview.set_bounds(self.viewport);
            let _ = webview.set_visible(true);
        }

        self.tabs.push(BrowserTab {
            id: tab_id,
            title: initial_title,
            url: initial_url,
            webview,
            is_home,
        });
        self.active_tab_id = Some(tab_id);

        Ok(tab_id)
    }

    pub fn close_tab(&mut self, id: u64) -> Option<u64> {
        let pos = self.tabs.iter().position(|t| t.id == id)?;
        let was_active = self.active_tab_id == Some(id);
        let removed = self.tabs.remove(pos);
        drop(removed);

        if was_active {
            if self.tabs.is_empty() {
                self.active_tab_id = None;
            } else {
                let next_idx = if pos >= self.tabs.len() {
                    self.tabs.len() - 1
                } else {
                    pos
                };
                self.active_tab_id = Some(self.tabs[next_idx].id);
                if self.visible {
                    let active = &self.tabs[next_idx];
                    let _ = active.webview.set_bounds(self.viewport);
                    let _ = active.webview.set_visible(true);
                }
            }
        }
        self.active_tab_id
    }

    pub fn switch_tab(&mut self, id: u64) -> bool {
        if !self.tabs.iter().any(|t| t.id == id) {
            return false;
        }
        self.active_tab_id = Some(id);
        for tab in &self.tabs {
            let show = self.visible && tab.id == id;
            let _ = tab.webview.set_visible(show);
            if show {
                let _ = tab.webview.set_bounds(self.viewport);
            }
        }
        true
    }

    pub fn cycle_tab(&mut self, delta: isize) -> Option<u64> {
        if self.tabs.is_empty() {
            return None;
        }
        let cur_idx = self
            .active_tab_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .unwrap_or(0);
        let len = self.tabs.len() as isize;
        let next_idx = (cur_idx as isize + delta).rem_euclid(len) as usize;
        let next_id = self.tabs[next_idx].id;
        self.switch_tab(next_id);
        Some(next_id)
    }

    pub fn navigate_active(&mut self, input: &str, theme: &str) {
        let target = normalize_address(input);
        if target.is_empty() {
            self.go_home_active(theme);
            return;
        }
        if let Some(tab) = self.active_tab_mut() {
            tab.is_home = false;
            tab.url = target.clone();
            tab.title = short_title_from_url(&target);
            let _ = tab.webview.load_url(&target);
        }
    }

    pub fn go_home_active(&mut self, theme: &str) {
        if let Some(tab) = self.active_tab_mut() {
            tab.is_home = true;
            tab.url.clear();
            tab.title = "Início".to_string();
            load_home(&tab.webview, theme);
        }
    }

    pub fn go_home_tab(&mut self, tab_id: u64, theme: &str) {
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.is_home = true;
            tab.url.clear();
            tab.title = "Início".to_string();
            load_home(&tab.webview, theme);
        }
    }

    pub fn reload_home_tabs(&mut self, theme: &str) {
        for tab in &mut self.tabs {
            if tab.is_home {
                load_home(&tab.webview, theme);
            }
        }
    }

    pub fn go_back(&self) {
        if let Some(wv) = self.active_webview() {
            let _ = wv.evaluate_script("history.back();");
        }
    }

    pub fn go_forward(&self) {
        if let Some(wv) = self.active_webview() {
            let _ = wv.evaluate_script("history.forward();");
        }
    }

    pub fn reload(&self) {
        if let Some(wv) = self.active_webview() {
            let _ = wv.evaluate_script("location.reload();");
        }
    }

    pub fn update_tab_title(&mut self, tab_id: u64, title: String) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            if tab.is_home && trimmed == "LanAPP Explorar Pro" {
                tab.title = "Início".to_string();
            } else {
                tab.title = trimmed.to_string();
            }
        }
    }

    pub fn update_tab_url(&mut self, tab_id: u64, url: String) {
        if !url.starts_with("http") {
            return;
        }
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            tab.is_home = false;
            tab.url = url;
        }
    }

    /// Captura cookies de **apenas 1 aba viva** (todas compartilham o mesmo `WebContext` / `CookieManager`).
    pub fn snapshot_cookies_one_tab(&self) -> (Vec<RawCookie>, String) {
        let Some(wv) = self.active_webview().or_else(|| self.tabs.first().map(|t| &t.webview)) else {
            return (Vec::new(), String::new());
        };
        let current_host = wv
            .url()
            .ok()
            .and_then(|u| url::Url::parse(&u).ok())
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();

        // Degradação graciosa: se WebView2 / WebKitGTK / WKWebView falhar ou retornar vazio, não interrompe
        let Ok(cookies) = wv.cookies() else {
            return (Vec::new(), current_host);
        };

        let raw = cookies
            .into_iter()
            .map(|c| RawCookie {
                domain: c.domain().unwrap_or_default().to_string(),
                path: c.path().unwrap_or("/").to_string(),
                secure: c.secure().unwrap_or(false),
                name: c.name().to_string(),
                value: c.value().to_string(),
            })
            .collect();

        (raw, current_host)
    }

    /// Exportação síncrona de cookies de apenas 1 aba viva (uso no shutdown).
    pub fn export_all_cookies(&self, destino: &Path) -> usize {
        let (raw, host) = self.snapshot_cookies_one_tab();
        if raw.is_empty() {
            return 0;
        }
        merge_and_save_cookies(raw, &host, destino)
    }

    pub fn destroy_all(&mut self) {
        self.tabs.clear();
        self.active_tab_id = None;
        self.visible = false;
    }
}

pub fn load_home(webview: &WebView, theme: &str) {
    let _ = webview.load_html(&start_page_html(theme == "dark"));
}

fn normalize_cookie_domain(raw: &str) -> (String, &'static str) {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return (String::new(), "FALSE");
    }
    if trimmed.starts_with('.') {
        return (trimmed, "TRUE");
    }
    if trimmed.contains('.') {
        (format!(".{trimmed}"), "TRUE")
    } else {
        (trimmed, "FALSE")
    }
}

/// Faz merge com `cookies.txt` existente e grava atomicamente (`tmp` + `rename`).
/// Nunca apaga `cookies.txt` se `cookies` vier vazio.
pub fn merge_and_save_cookies(cookies: Vec<RawCookie>, current_host: &str, destino: &Path) -> usize {
    if cookies.is_empty() {
        return 0;
    }

    let default_expiry = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().saturating_add(30 * 24 * 3600))
        .unwrap_or(1_900_000_000);

    let mut merged: std::collections::BTreeMap<(String, String, String), String> =
        std::collections::BTreeMap::new();
    if let Ok(existing) = std::fs::read_to_string(destino) {
        for line in existing.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('\t').collect();
            if parts.len() != 7 {
                continue;
            }
            let (domain, include_sub) = normalize_cookie_domain(parts[0]);
            if domain.is_empty() {
                continue;
            }
            let path = parts[2].to_string();
            let secure = if parts[3].eq_ignore_ascii_case("TRUE") {
                "TRUE"
            } else {
                "FALSE"
            };
            let exp_num = parts[4].parse::<u64>().unwrap_or(0);
            let exp = if exp_num == 0 { default_expiry } else { exp_num };
            let name = parts[5].to_string();
            let value = parts[6].to_string();
            if value.is_empty() {
                continue;
            }
            merged.insert(
                (domain.clone(), path.clone(), name.clone()),
                format!("{domain}\t{include_sub}\t{path}\t{secure}\t{exp}\t{name}\t{value}"),
            );
        }
    }

    let mut total = 0usize;
    for c in cookies {
        let raw_domain = if c.domain.is_empty() {
            current_host
        } else {
            c.domain.as_str()
        };
        let (domain, include_sub) = normalize_cookie_domain(raw_domain);
        if domain.is_empty() || c.value.is_empty() {
            continue;
        }
        let path = if c.path.is_empty() { "/" } else { c.path.as_str() }.to_string();
        let secure = if c.secure { "TRUE" } else { "FALSE" };
        merged.insert(
            (domain.clone(), path.clone(), c.name.clone()),
            format!(
                "{domain}\t{include_sub}\t{path}\t{secure}\t{default_expiry}\t{}\t{}",
                c.name, c.value
            ),
        );
        total += 1;
    }

    if total > 0 && !merged.is_empty() {
        let mut lines = vec![
            "# Netscape HTTP Cookie File".to_string(),
            "# Gerado automaticamente pelo LanAPP Explorar Pro".to_string(),
        ];
        lines.extend(merged.into_values());
        if let Some(parent) = destino.parent() {
            let _ = std::fs::create_dir_all(parent);
            let tmp = parent.join(format!("cookies.tmp.{}", uuid::Uuid::new_v4().simple()));
            if std::fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
                let _ = std::fs::rename(&tmp, destino);
            }
        }
    }

    total
}

fn start_page_html(is_dark: bool) -> String {
    let (bg, glass, border, text, muted, shadow) = if is_dark {
        (
            "radial-gradient(circle at 18% 20%, #0f172a 0%, #111827 48%, #020617 100%)",
            "rgba(30, 41, 59, 0.72)",
            "rgba(255, 255, 255, 0.14)",
            "#f8fafc",
            "#94a3b8",
            "0 20px 50px rgba(0, 0, 0, 0.45)",
        )
    } else {
        (
            "radial-gradient(circle at 18% 20%, #dbeafe 0%, #eef2ff 38%, #f8fafc 100%)",
            "rgba(255, 255, 255, 0.72)",
            "rgba(255, 255, 255, 0.78)",
            "#0f172a",
            "#64748b",
            "0 20px 50px rgba(15, 23, 42, 0.08)",
        )
    };

    START_PAGE_TEMPLATE
        .replace("__BG__", bg)
        .replace("__GLASS__", glass)
        .replace("__BORDER__", border)
        .replace("__TEXT__", text)
        .replace("__MUTED__", muted)
        .replace("__SHADOW__", shadow)
}

const START_PAGE_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<title>LanAPP Explorar Pro</title>
<style>
  :root {
    --bg: __BG__;
    --glass: __GLASS__;
    --border: __BORDER__;
    --shadow: __SHADOW__;
    --text: __TEXT__;
    --muted: __MUTED__;
    --accent: #007aff;
  }
  * { box-sizing: border-box; margin: 0; padding: 0; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI Variable", "Segoe UI", sans-serif; }
  body {
    min-height: 100vh;
    background: var(--bg);
    color: var(--text);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 32px 24px 60px;
    -webkit-font-smoothing: antialiased;
  }
  .wrap { width: 100%; max-width: 740px; animation: rise 0.36s cubic-bezier(0.22, 1, 0.36, 1); }
  @keyframes rise {
    from { opacity: 0; transform: translateY(12px) scale(0.985); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }
  .head { text-align: center; margin-bottom: 24px; }
  .head h1 { font-size: 28px; font-weight: 700; letter-spacing: -0.02em; margin-bottom: 6px; }
  .head p { font-size: 14px; color: var(--muted); }
  .search-mode { display: flex; justify-content: center; gap: 8px; margin-bottom: 12px; }
  .mode-btn {
    border: 1px solid var(--border); background: var(--glass); color: var(--muted);
    padding: 5px 14px; border-radius: 999px; font-size: 12px; font-weight: 600; cursor: pointer;
  }
  .mode-btn.active { background: var(--accent); color: #fff; border-color: transparent; }
  .search {
    display: flex; align-items: center; gap: 10px;
    background: var(--glass);
    backdrop-filter: blur(26px) saturate(180%);
    border: 1px solid var(--border);
    border-radius: 18px;
    padding: 8px 10px 8px 16px;
    box-shadow: var(--shadow);
    margin-bottom: 26px;
  }
  .search input {
    flex: 1; border: none; background: transparent; outline: none;
    font-size: 14px; color: var(--text);
  }
  .search button {
    border: none; border-radius: 12px; padding: 9px 18px;
    background: var(--accent); color: #fff; font-size: 13px; font-weight: 600;
    cursor: pointer; transition: transform 0.16s ease, opacity 0.16s ease;
  }
  .search button:active { transform: scale(0.96); }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(126px, 1fr));
    gap: 14px;
  }
  .tile {
    display: flex; flex-direction: column; align-items: center; gap: 10px;
    padding: 20px 14px;
    background: var(--glass);
    backdrop-filter: blur(24px) saturate(170%);
    border: 1px solid var(--border);
    border-radius: 20px;
    text-decoration: none;
    color: var(--text);
    box-shadow: 0 8px 24px rgba(15, 23, 42, 0.06);
    transition: transform 0.2s cubic-bezier(0.22, 1, 0.36, 1), box-shadow 0.2s ease;
  }
  .tile:hover { transform: translateY(-3px); box-shadow: 0 16px 34px rgba(15, 23, 42, 0.12); }
  .tile:active { transform: scale(0.96); }
  .ico {
    width: 46px; height: 46px; border-radius: 14px;
    display: grid; place-items: center; color: #fff;
  }
  .tile span { font-size: 13px; font-weight: 600; }
  .hint {
    margin-top: 22px; text-align: center; font-size: 12px; color: var(--muted); line-height: 1.6;
  }
</style>
</head>
<body>
  <div class="wrap">
    <div class="head">
      <h1>Explorar Pro</h1>
      <p>Navegue com abas integradas, bloqueio de popups e sincronização automática de cookies</p>
    </div>
    <div class="search-mode">
      <button type="button" class="mode-btn active" id="mYt" onclick="setMode('yt')">Buscar no YouTube</button>
      <button type="button" class="mode-btn" id="mWeb" onclick="setMode('web')">Buscar na Web / URL</button>
    </div>
    <form class="search" onsubmit="go(event)">
      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
      <input id="addr" type="text" placeholder="Pesquise uma música/vídeo ou cole uma URL..." autocomplete="off">
      <button type="submit">Ir</button>
    </form>
    <div class="grid">
      <a class="tile" href="https://www.youtube.com">
        <div class="ico" style="background:linear-gradient(135deg,#ff3b30,#d70015)">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><path d="M21.6 7.2a2.7 2.7 0 0 0-1.9-1.9C18 4.8 12 4.8 12 4.8s-6 0-7.7.5a2.7 2.7 0 0 0-1.9 1.9A28.7 28.7 0 0 0 2 12a28.7 28.7 0 0 0 .4 4.8 2.7 2.7 0 0 0 1.9 1.9c1.7.5 7.7.5 7.7.5s6 0 7.7-.5a2.7 2.7 0 0 0 1.9-1.9A28.7 28.7 0 0 0 22 12a28.7 28.7 0 0 0-.4-4.8zM10 15V9l5.2 3-5.2 3z"/></svg>
        </div>
        <span>YouTube</span>
      </a>
      <a class="tile" href="https://www.instagram.com">
        <div class="ico" style="background:linear-gradient(135deg,#f58529,#dd2a7b,#8134af)">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="5"/><circle cx="12" cy="12" r="4"/><circle cx="17.5" cy="6.5" r="1" fill="currentColor" stroke="none"/></svg>
        </div>
        <span>Instagram</span>
      </a>
      <a class="tile" href="https://www.tiktok.com">
        <div class="ico" style="background:linear-gradient(135deg,#111827,#334155)">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 12a4 4 0 1 0 4 4V4a5 5 0 0 0 5 5"/></svg>
        </div>
        <span>TikTok</span>
      </a>
      <a class="tile" href="https://www.facebook.com">
        <div class="ico" style="background:linear-gradient(135deg,#0a66ff,#0044cc)">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 2h-3a5 5 0 0 0-5 5v3H7v4h3v8h4v-8h3l1-4h-4V7a1 1 0 0 1 1-1h3z"/></svg>
        </div>
        <span>Facebook</span>
      </a>
      <a class="tile" href="https://soundcloud.com">
        <div class="ico" style="background:linear-gradient(135deg,#ff6a00,#ee0979)">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>
        </div>
        <span>SoundCloud</span>
      </a>
    </div>
    <p class="hint" id="shortcutHint">
      Atalhos: <b>Ctrl+L</b> endereço · <b>Ctrl+T</b> nova aba · <b>Ctrl+W</b> fechar aba · <b>Ctrl+Tab</b> alternar aba<br>
      <b>Ctrl+Shift+M</b> baixar MP3 · <b>Ctrl+Shift+V</b> baixar MP4 · <b>Alt+←/→</b> voltar/avançar
    </p>
  </div>
  <script>
    (function() {
      const isMac = /mac/i.test(navigator.platform || navigator.userAgent || '');
      if (isMac) {
        const hint = document.getElementById('shortcutHint');
        if (hint) {
          hint.innerHTML =
            'Atalhos: <b>⌘+L</b> endereço · <b>⌘+T</b> nova aba · <b>⌘+W</b> fechar aba · <b>⌘+Tab</b> alternar aba<br>' +
            '<b>⌘+Shift+M</b> baixar MP3 · <b>⌘+Shift+V</b> baixar MP4 · <b>⌥+←/→</b> voltar/avançar';
        }
      }
    })();
    let mode = 'yt';
    function setMode(m) {
      mode = m;
      document.getElementById('mYt').classList.toggle('active', m === 'yt');
      document.getElementById('mWeb').classList.toggle('active', m === 'web');
    }
    function go(e) {
      e.preventDefault();
      let v = document.getElementById('addr').value.trim();
      if (!v) return;
      if (/^https?:\/\//i.test(v)) {
        window.location.href = v;
      } else if (v.includes('.') && !v.includes(' ')) {
        window.location.href = 'https://' + v;
      } else if (mode === 'yt') {
        window.location.href = 'https://www.youtube.com/results?search_query=' + encodeURIComponent(v);
      } else {
        window.location.href = 'https://www.google.com/search?q=' + encodeURIComponent(v);
      }
    }
  </script>
</body>
</html>
"##;

const EXPLORE_INIT_JS: &str = r##"
(function() {
  const TAB_ID = __LANAPP_TAB_ID__;
  const pending = {};
  let seq = 0;

  window.__lanapp_explore_resolve = function(id, ok, val) {
    const p = pending[id];
    if (!p) return;
    delete pending[id];
    if (ok) p.resolve(val); else p.reject(new Error(val));
  };

  function postRaw(payload) {
    try {
      window.ipc.postMessage(JSON.stringify(payload));
    } catch (_) {}
  }

  function callExplore(payload) {
    return new Promise((resolve, reject) => {
      const id = ++seq;
      pending[id] = { resolve, reject };
      postRaw(Object.assign({ id }, payload));
    });
  }

  window.pywebview = {
    api: {
      tab_id: TAB_ID,
      ir_inicio: () => postRaw({ action: 'ir_inicio' }),
      sincronizar_cookies: () => callExplore({ action: 'sincronizar_cookies' }),
      listar_clientes: () => callExplore({ action: 'listar_clientes' }),
      baixar: (formato, target_url, is_playlist, limit, cliente) => callExplore({
        action: 'baixar',
        formato: formato || 'MP3',
        target_url: target_url || '',
        is_playlist: Boolean(is_playlist),
        limit: Number(limit || 0),
        cliente: cliente || ''
      })
    }
  };

  function isEditable(el) {
    if (!el) return false;
    const tag = (el.tagName || '').toLowerCase();
    return tag === 'input' || tag === 'textarea' || el.isContentEditable;
  }

  // Atalhos globais registrados FORA de injectOverlay() para funcionar também na start page interna
  window.addEventListener('keydown', (e) => {
    const k = (e.key || '').toLowerCase();
    const mod = e.ctrlKey || e.metaKey;
    if (mod && !e.altKey && !e.shiftKey && k === 'l') {
      e.preventDefault();
      postRaw({ action: 'focus_omnibox' });
    } else if (mod && !e.altKey && !e.shiftKey && k === 't') {
      e.preventDefault();
      postRaw({ action: 'new_tab' });
    } else if (mod && !e.altKey && !e.shiftKey && k === 'w') {
      e.preventDefault();
      postRaw({ action: 'close_tab' });
    } else if (mod && !e.altKey && e.key === 'Tab') {
      e.preventDefault();
      postRaw({ action: e.shiftKey ? 'prev_tab' : 'next_tab' });
    } else if (mod && e.shiftKey && !e.altKey && k === 'm') {
      e.preventDefault();
      postRaw({ action: 'shortcut_download', formato: 'MP3' });
    } else if (mod && e.shiftKey && !e.altKey && k === 'v') {
      if (isEditable(document.activeElement)) return;
      e.preventDefault();
      postRaw({ action: 'shortcut_download', formato: 'MP4' });
    } else if (e.altKey && !mod && e.key === 'ArrowLeft') {
      e.preventDefault();
      history.back();
    } else if (e.altKey && !mod && e.key === 'ArrowRight') {
      e.preventDefault();
      history.forward();
    }
  }, true);

  // Auto-sync inteligente de cookies (debounce 15s por domínio autenticável)
  const AUTH_DOMAINS = ['youtube.com', 'instagram.com', 'tiktok.com', 'facebook.com'];
  const lastCookieSync = {};
  function maybeAutoSyncCookies() {
    const host = (location.hostname || '').toLowerCase();
    if (!AUTH_DOMAINS.some(d => host.includes(d))) return;
    const now = Date.now();
    if (lastCookieSync[host] && now - lastCookieSync[host] < 15000) return;
    lastCookieSync[host] = now;
    window.pywebview.api.sincronizar_cookies().catch(() => {});
  }

  // Rastreamento de URL (incluindo rotas SPA)
  let lastReportedUrl = '';
  function reportUrlState() {
    if (!location.protocol.startsWith('http')) return;
    const cur = location.href;
    if (cur === lastReportedUrl) return;
    lastReportedUrl = cur;
    postRaw({ action: 'url_changed', url: cur });
    maybeAutoSyncCookies();
  }

  if (location.protocol.startsWith('http')) {
    const _push = history.pushState;
    history.pushState = function() {
      const r = _push.apply(this, arguments);
      setTimeout(reportUrlState, 60);
      return r;
    };
    const _replace = history.replaceState;
    history.replaceState = function() {
      const r = _replace.apply(this, arguments);
      setTimeout(reportUrlState, 60);
      return r;
    };
    window.addEventListener('popstate', () => setTimeout(reportUrlState, 60));
    setInterval(reportUrlState, 1500);
    setTimeout(reportUrlState, 80);
  }

  function injectOverlay() {
    if (!location.protocol.startsWith('http')) return;
    if (document.getElementById('lanapp-ctx-menu')) return;
    const root = document.body || document.documentElement;
    if (!root) return;

    // Menu de contexto Glass (a barra de navegação agora é nativa na UI principal)
    const ctx = document.createElement('div');
    ctx.id = 'lanapp-ctx-menu';
    ctx.style.cssText = [
      'position:fixed', 'display:none', 'z-index:2147483647',
      'min-width:252px', 'padding:6px', 'border-radius:16px',
      'background:rgba(18, 22, 34, 0.94)',
      'backdrop-filter:blur(28px) saturate(190%)',
      '-webkit-backdrop-filter:blur(28px) saturate(190%)',
      'border:1px solid rgba(255,255,255,0.22)',
      'box-shadow:0 22px 50px rgba(0,0,0,0.48)',
      'font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif',
      'color:#f8fafc', 'font-size:12.5px', 'user-select:none'
    ].join(';');
    root.appendChild(ctx);

    let currentTargetUrl = '';
    function closeCtx() { ctx.style.display = 'none'; }

    function mkMiniBtn(label, bg, title, fn) {
      const b = document.createElement('button');
      b.textContent = label;
      b.title = title;
      b.style.cssText = [
        'display:inline-flex', 'align-items:center', 'gap:4px',
        'border:none', 'border-radius:999px', 'padding:5px 10px',
        'cursor:pointer', 'font-size:11.5px', 'font-weight:600',
        'color:#ffffff', 'background:' + bg, 'white-space:nowrap'
      ].join(';');
      b.onclick = fn;
      return b;
    }

    function ctxItem(label, badge, fn) {
      const row = document.createElement('button');
      row.style.cssText = [
        'width:100%', 'display:flex', 'align-items:center', 'justify-content:space-between',
        'gap:10px', 'border:none', 'background:transparent', 'color:#f8fafc',
        'padding:8px 10px', 'border-radius:10px', 'cursor:pointer',
        'font-size:12.5px', 'font-weight:500', 'text-align:left'
      ].join(';');
      row.onmouseenter = () => { row.style.background = 'rgba(0,122,255,0.28)'; };
      row.onmouseleave = () => { row.style.background = 'transparent'; };
      const t = document.createElement('span');
      t.textContent = label;
      row.appendChild(t);
      if (badge) {
        const b = document.createElement('span');
        b.textContent = badge;
        b.style.cssText = 'font-size:10.5px;font-weight:700;padding:2px 7px;border-radius:6px;background:rgba(255,255,255,0.12);color:#cbd5e1;';
        row.appendChild(b);
      }
      row.onclick = () => { closeCtx(); fn(); };
      return row;
    }

    function ctxDiv() {
      const d = document.createElement('div');
      d.style.cssText = 'height:1px;background:rgba(255,255,255,0.12);margin:5px 4px;';
      return d;
    }

    function dispatch(fmt, isPl, limit) {
      window.pywebview.api.baixar(fmt, currentTargetUrl, Boolean(isPl), Number(limit || 0), '').catch(() => {});
    }

    function buildCtxMenu() {
      ctx.replaceChildren();
      ctx.appendChild(ctxItem('Baixar MP3', 'MP3', () => dispatch('MP3', false, 0)));
      ctx.appendChild(ctxItem('Baixar MP4', 'MP4', () => dispatch('MP4', false, 0)));
      ctx.appendChild(ctxDiv());
      ctx.appendChild(ctxItem('Baixar Playlist MP3', 'PL MP3', () => dispatch('MP3', true, 0)));
      ctx.appendChild(ctxItem('Baixar Playlist MP4', 'PL MP4', () => dispatch('MP4', true, 0)));
      ctx.appendChild(ctxItem('Baixar os 50 primeiros (MP3)', 'TOP 50', () => dispatch('MP3', true, 50)));

      const customWrap = document.createElement('div');
      customWrap.style.cssText = 'padding:6px 8px;display:flex;flex-direction:column;gap:6px;';
      const customLabel = document.createElement('div');
      customLabel.textContent = 'Quantidade personalizada da playlist:';
      customLabel.style.cssText = 'font-size:11px;color:#94a3b8;font-weight:600;';
      const customRow = document.createElement('div');
      customRow.style.cssText = 'display:flex;gap:6px;align-items:center;';
      const numIn = document.createElement('input');
      numIn.type = 'number'; numIn.min = '1'; numIn.max = '500'; numIn.value = '20';
      numIn.style.cssText = 'width:62px;height:28px;border-radius:8px;border:1px solid rgba(255,255,255,0.2);background:rgba(255,255,255,0.1);color:#fff;text-align:center;font-size:12px;outline:none;';
      const btnGoMp3 = mkMiniBtn('MP3', '#007aff', 'Baixar N primeiros em MP3', () => {
        closeCtx(); dispatch('MP3', true, Math.max(1, parseInt(numIn.value || '20', 10)));
      });
      const btnGoMp4 = mkMiniBtn('MP4', '#10b981', 'Baixar N primeiros em MP4', () => {
        closeCtx(); dispatch('MP4', true, Math.max(1, parseInt(numIn.value || '20', 10)));
      });
      customRow.appendChild(numIn);
      customRow.appendChild(btnGoMp3);
      customRow.appendChild(btnGoMp4);
      customWrap.appendChild(customLabel);
      customWrap.appendChild(customRow);
      ctx.appendChild(customWrap);
    }

    window.addEventListener('contextmenu', (e) => {
      if (e.shiftKey) return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      const el = e.target && e.target.nodeType === 1 ? e.target : (e.target && e.target.parentElement);
      const anchor = el && el.closest ? el.closest('a[href]') : null;
      currentTargetUrl = (anchor && anchor.href && anchor.href.startsWith('http'))
        ? anchor.href
        : window.location.href;
      buildCtxMenu();
      ctx.style.display = 'block';
      const mw = ctx.offsetWidth || 256;
      const mh = ctx.offsetHeight || 290;
      const x = Math.min(e.clientX, window.innerWidth - mw - 10);
      const y = Math.min(e.clientY, window.innerHeight - mh - 10);
      ctx.style.left = Math.max(8, x) + 'px';
      ctx.style.top = Math.max(8, y) + 'px';
    }, true);

    window.addEventListener('mousedown', (e) => {
      if (e.button === 0 && !ctx.contains(e.target)) closeCtx();
    }, true);
    window.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') closeCtx();
    }, true);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', injectOverlay);
  } else {
    injectOverlay();
  }
  setTimeout(injectOverlay, 800);
})();
"##;
