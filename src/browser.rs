use std::path::Path;

use serde::Deserialize;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

pub struct BrowserWindow {
    pub window: Window,
    pub webview: WebView,
    _context: WebContext,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action")]
pub enum BrowserIpcCommand {
    #[serde(rename = "ir_inicio")]
    GoHome,
    #[serde(rename = "sincronizar_cookies")]
    SyncCookies { id: u64 },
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
    },
}

pub fn create_browser_window<E: 'static, F>(
    event_loop: &EventLoopWindowTarget<E>,
    base_dir: &Path,
    initial_url: Option<&str>,
    on_ipc: F,
) -> anyhow::Result<BrowserWindow>
where
    F: Fn(BrowserIpcCommand) + Send + Sync + 'static,
{
    let profile_dir = base_dir.join("browser_profile");
    std::fs::create_dir_all(&profile_dir)?;

    let mut context = WebContext::new(Some(profile_dir));

    let window = WindowBuilder::new()
        .with_title("LanAPP Explorar")
        .with_inner_size(LogicalSize::new(1160.0, 760.0))
        .build(event_loop)?;

    let mut builder = WebViewBuilder::with_web_context(&mut context)
        .with_initialization_script(EXPLORE_INIT_JS)
        .with_ipc_handler(move |req| {
            if let Ok(cmd) = serde_json::from_str::<BrowserIpcCommand>(req.body()) {
                on_ipc(cmd);
            }
        });

    if let Some(u) = initial_url.filter(|s| s.starts_with("http")) {
        builder = builder.with_url(u);
    } else {
        builder = builder.with_html(START_PAGE_HTML);
    }

    let webview = builder.build(&window)?;

    Ok(BrowserWindow {
        window,
        webview,
        _context: context,
    })
}

pub fn load_home(webview: &WebView) {
    let _ = webview.load_html(START_PAGE_HTML);
}

pub fn export_cookies_netscape(webview: &WebView, destino: &Path) -> usize {
    let Ok(cookies) = webview.cookies() else {
        return 0;
    };
    let current_host = webview
        .url()
        .ok()
        .and_then(|u| url::Url::parse(&u).ok())
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();

    let mut lines = vec![
        "# Netscape HTTP Cookie File".to_string(),
        "# Gerado automaticamente pelo LanAPP Explorar".to_string(),
    ];
    let mut total = 0usize;

    for c in cookies {
        let domain = c
            .domain()
            .filter(|d| !d.is_empty())
            .unwrap_or(current_host.as_str());
        if domain.is_empty() {
            continue;
        }
        let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        let path = c.path().filter(|p| !p.is_empty()).unwrap_or("/");
        let secure = if c.secure().unwrap_or(false) { "TRUE" } else { "FALSE" };
        let name = c.name();
        let value = c.value();
        lines.push(format!(
            "{domain}\t{include_sub}\t{path}\t{secure}\t0\t{name}\t{value}"
        ));
        total += 1;
    }

    if total > 0 {
        if let Some(parent) = destino.parent() {
            let _ = std::fs::create_dir_all(parent);
            let tmp = parent.join("cookies.txt.tmp");
            if std::fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
                let _ = std::fs::rename(&tmp, destino);
            }
        }
    }

    total
}

const START_PAGE_HTML: &str = r##"<!DOCTYPE html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<title>LanAPP Explorar</title>
<style>
  :root {
    --bg: radial-gradient(circle at 18% 20%, #dbeafe 0%, #eef2ff 38%, #f8fafc 100%);
    --glass: rgba(255, 255, 255, 0.72);
    --border: rgba(255, 255, 255, 0.78);
    --shadow: 0 20px 50px rgba(15, 23, 42, 0.08);
    --text: #0f172a;
    --muted: #64748b;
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
    padding: 32px 24px 100px;
    -webkit-font-smoothing: antialiased;
  }
  .wrap { width: 100%; max-width: 720px; animation: rise 0.45s cubic-bezier(0.22, 1, 0.36, 1); }
  @keyframes rise {
    from { opacity: 0; transform: translateY(14px) scale(0.985); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }
  .head { text-align: center; margin-bottom: 28px; }
  .head h1 { font-size: 28px; font-weight: 700; letter-spacing: -0.02em; margin-bottom: 6px; }
  .head p { font-size: 14px; color: var(--muted); }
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
    border: none; border-radius: 12px; padding: 9px 16px;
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
    box-shadow: 0 8px 24px rgba(15, 23, 42, 0.05);
    transition: transform 0.22s cubic-bezier(0.22, 1, 0.36, 1), box-shadow 0.22s ease;
  }
  .tile:hover { transform: translateY(-3px); box-shadow: 0 16px 34px rgba(15, 23, 42, 0.1); }
  .tile:active { transform: scale(0.96); }
  .ico {
    width: 46px; height: 46px; border-radius: 14px;
    display: grid; place-items: center; color: #fff;
  }
  .tile span { font-size: 13px; font-weight: 600; }
  .hint {
    margin-top: 22px; text-align: center; font-size: 12px; color: var(--muted);
  }
</style>
</head>
<body>
  <div class="wrap">
    <div class="head">
      <h1>Explorar Mídia</h1>
      <p>Navegue, faça login na sua conta e baixe direto pela barra inferior</p>
    </div>
    <form class="search" onsubmit="go(event)">
      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="#64748b" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
      <input id="addr" type="text" placeholder="Digite um site ou cole uma URL (ex: youtube.com)..." autocomplete="off">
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
    <p class="hint">Cache em disco limitado a 50 MB para manter seu SSD sempre leve.</p>
  </div>
  <script>
    function go(e) {
      e.preventDefault();
      let v = document.getElementById('addr').value.trim();
      if (!v) return;
      if (!/^https?:\/\//i.test(v)) {
        v = v.includes('.') ? 'https://' + v : 'https://www.google.com/search?q=' + encodeURIComponent(v);
      }
      window.location.href = v;
    }
  </script>
</body>
</html>
"##;

const EXPLORE_INIT_JS: &str = r##"
(function() {
  const pending = {};
  let seq = 0;
  window.__lanapp_explore_resolve = function(id, ok, val) {
    const p = pending[id];
    if (!p) return;
    delete pending[id];
    if (ok) p.resolve(val); else p.reject(new Error(val));
  };

  function callExplore(payload) {
    return new Promise((resolve, reject) => {
      const id = ++seq;
      pending[id] = { resolve, reject };
      window.ipc.postMessage(JSON.stringify(Object.assign({ id }, payload)));
    });
  }

  window.pywebview = {
    api: {
      ir_inicio: () => window.ipc.postMessage(JSON.stringify({ action: 'ir_inicio' })),
      sincronizar_cookies: () => callExplore({ action: 'sincronizar_cookies' }),
      baixar: (formato, target_url, is_playlist, limit) => callExplore({
        action: 'baixar',
        formato: formato || 'MP3',
        target_url: target_url || '',
        is_playlist: Boolean(is_playlist),
        limit: Number(limit || 0)
      })
    }
  };

  function injectOverlay() {
    if (!location.protocol.startsWith('http')) return;
    if (document.getElementById('lanapp-safari-pill')) return;
    const root = document.body || document.documentElement;
    if (!root) return;

    const pill = document.createElement('div');
    pill.id = 'lanapp-safari-pill';
    pill.style.cssText = [
      'position:fixed', 'bottom:18px', 'left:50%', 'transform:translateX(-50%)',
      'z-index:2147483647',
      'display:flex', 'align-items:center', 'gap:6px',
      'padding:7px 10px', 'border-radius:999px',
      'background:rgba(15, 23, 42, 0.80)',
      'backdrop-filter:blur(22px) saturate(180%)',
      '-webkit-backdrop-filter:blur(22px) saturate(180%)',
      'border:1px solid rgba(255, 255, 255, 0.18)',
      'box-shadow:0 14px 36px rgba(0, 0, 0, 0.32)',
      'font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif',
      'color:#f8fafc', 'user-select:none'
    ].join(';');

    function mkBtn(label, bg, title, fn) {
      const b = document.createElement('button');
      b.textContent = label;
      b.title = title;
      b.style.cssText = [
        'display:inline-flex', 'align-items:center', 'gap:6px',
        'border:none', 'border-radius:999px', 'padding:7px 12px',
        'cursor:pointer', 'font-size:12px', 'font-weight:600',
        'color:#ffffff', 'background:' + bg,
        'transition:transform 0.15s ease, opacity 0.15s ease',
        'white-space:nowrap'
      ].join(';');
      b.onmousedown = () => { b.style.transform = 'scale(0.95)'; };
      b.onmouseup = () => { b.style.transform = 'scale(1)'; };
      b.onmouseleave = () => { b.style.transform = 'scale(1)'; };
      b.onclick = fn;
      return b;
    }

    pill.appendChild(mkBtn('‹', 'rgba(255,255,255,0.12)', 'Voltar', () => history.back()));
    pill.appendChild(mkBtn('›', 'rgba(255,255,255,0.12)', 'Avançar', () => history.forward()));
    pill.appendChild(mkBtn('↻', 'rgba(255,255,255,0.12)', 'Recarregar', () => location.reload()));
    pill.appendChild(mkBtn('Início', 'rgba(255,255,255,0.12)', 'Início', () => window.pywebview.api.ir_inicio()));

    const div = document.createElement('div');
    div.style.cssText = 'width:1px;height:20px;background:rgba(255,255,255,0.18);margin:0 2px;';
    pill.appendChild(div);

    const st = document.createElement('span');
    st.style.cssText = 'font-size:12px;color:#cbd5e1;padding:0 4px;display:none;white-space:nowrap;';

    function showStatus(msg) {
      st.textContent = msg;
      st.style.display = 'inline';
      setTimeout(() => { if (st.textContent === msg) st.style.display = 'none'; }, 3000);
    }

    pill.appendChild(mkBtn('Baixar MP3', '#007aff', 'Baixar áudio MP3 desta página', async () => {
      showStatus('Enviando MP3...');
      try {
        const r = await window.pywebview.api.baixar('MP3', location.href, false, 0);
        showStatus(r || 'Adicionado!');
      } catch (e) { showStatus('Erro'); }
    }));

    pill.appendChild(mkBtn('Baixar MP4', '#10b981', 'Baixar vídeo MP4 desta página', async () => {
      showStatus('Enviando MP4...');
      try {
        const r = await window.pywebview.api.baixar('MP4', location.href, false, 0);
        showStatus(r || 'Adicionado!');
      } catch (e) { showStatus('Erro'); }
    }));

    pill.appendChild(mkBtn('Cookies', 'rgba(255,255,255,0.14)', 'Sincronizar cookies de login', async () => {
      showStatus('Sincronizando...');
      try {
        const r = await window.pywebview.api.sincronizar_cookies();
        showStatus(r || 'OK');
      } catch (e) { showStatus('Falhou'); }
    }));

    pill.appendChild(st);
    root.appendChild(pill);

    const ctx = document.createElement('div');
    ctx.id = 'lanapp-ctx-menu';
    ctx.style.cssText = [
      'position:fixed', 'display:none', 'z-index:2147483647',
      'min-width:248px', 'padding:6px', 'border-radius:16px',
      'background:rgba(18, 22, 34, 0.90)',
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

    async function dispatch(fmt, isPl, limit) {
      const label = isPl ? (limit ? `Playlist (${limit})` : 'Playlist') : fmt;
      showStatus(`Enviando ${label}...`);
      try {
        const r = await window.pywebview.api.baixar(fmt, currentTargetUrl, Boolean(isPl), Number(limit || 0));
        showStatus(r || 'Adicionado!');
      } catch (e) { showStatus('Erro ao enviar'); }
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
      numIn.type = 'number';
      numIn.min = '1';
      numIn.max = '500';
      numIn.value = '20';
      numIn.style.cssText = 'width:62px;height:28px;border-radius:8px;border:1px solid rgba(255,255,255,0.2);background:rgba(255,255,255,0.1);color:#fff;text-align:center;font-size:12px;outline:none;';
      const btnGoMp3 = mkBtn('MP3', '#007aff', 'Baixar N primeiros em MP3', () => {
        closeCtx();
        dispatch('MP3', true, Math.max(1, parseInt(numIn.value || '20', 10)));
      });
      btnGoMp3.style.padding = '5px 10px';
      const btnGoMp4 = mkBtn('MP4', '#10b981', 'Baixar N primeiros em MP4', () => {
        closeCtx();
        dispatch('MP4', true, Math.max(1, parseInt(numIn.value || '20', 10)));
      });
      btnGoMp4.style.padding = '5px 10px';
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
