"""Mini-popup flutuante estilo iPhone/iOS com vidro fosco translúcido e desfoque."""
import argparse
import ctypes
import html
import os
import threading

os.environ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
    "--disk-cache-size=20971520 "
    "--media-cache-size=10485760"
)

import requests  # noqa: E402
import webview  # noqa: E402

_GWL_EXSTYLE = -20
_WS_EX_NOACTIVATE = 0x08000000
_WS_EX_TOPMOST = 0x00000008
_WS_EX_TOOLWINDOW = 0x00000080
_HWND_TOPMOST = -1
_SWP_NOACTIVATE = 0x0010
_SWP_SHOWWINDOW = 0x0040
_SWP_NOMOVE = 0x0002
_SWP_NOSIZE = 0x0001
_DWMWA_WINDOW_CORNER_PREFERENCE = 33
_DWMWCP_ROUND = 2
_WIN_TITLE = "LanAPP QuickCapture"


def _aplicar_estilo_janela() -> None:
    """Força topmost acima de gravadores sem roubar foco e aplica cantos arredondados DWM."""
    try:
        user32 = ctypes.windll.user32
        hwnd = user32.FindWindowW(None, _WIN_TITLE)
        if not hwnd:
            return
        style = user32.GetWindowLongW(hwnd, _GWL_EXSTYLE)
        user32.SetWindowLongW(
            hwnd, _GWL_EXSTYLE, style | _WS_EX_NOACTIVATE | _WS_EX_TOPMOST | _WS_EX_TOOLWINDOW
        )
        user32.SetWindowPos(
            hwnd, _HWND_TOPMOST, 0, 0, 0, 0,
            _SWP_NOMOVE | _SWP_NOSIZE | _SWP_NOACTIVATE | _SWP_SHOWWINDOW,
        )
        pref = ctypes.c_int(_DWMWCP_ROUND)
        ctypes.windll.dwmapi.DwmSetWindowAttribute(
            hwnd, _DWMWA_WINDOW_CORNER_PREFERENCE, ctypes.byref(pref), ctypes.sizeof(pref)
        )
    except Exception:
        pass


def _build_html(url: str, plataforma: str, timeout_sec: int, is_playlist: bool) -> str:
    safe_url = html.escape(url if len(url) <= 56 else url[:53] + "...")
    safe_plat = html.escape(plataforma)
    pl_btn = (
        '<button class="btn btn-pl" onclick="sendAction(\'playlist\')">Playlist</button>'
        if is_playlist
        else ""
    )
    html_doc = """<!DOCTYPE html>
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
    background: linear-gradient(145deg, rgba(28, 32, 46, 0.80), rgba(16, 18, 28, 0.76));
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
    flex: 0 0 auto; padding: 0 11px;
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
        <button class="close" onclick="dismiss()" title="Fechar">✕</button>
      </div>
      <div class="url">__URL__</div>
      <div class="actions">
        <button class="btn btn-mp3" onclick="sendAction('MP3')">MP3</button>
        <button class="btn btn-mp4" onclick="sendAction('MP4')">MP4</button>
        __PL_BTN__
        <button class="btn btn-sil" onclick="sendAction('silent')">Silenciar</button>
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
      setTimeout(() => window.pywebview && window.pywebview.api.fechar(), 210);
    }

    function sendAction(act) {
      if (closing) return;
      closing = true;
      card.classList.remove('in');
      card.classList.add('out');
      if (window.pywebview && window.pywebview.api) {
        window.pywebview.api.acao(act);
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
</html>"""
    return (
        html_doc.replace("__PLAT__", safe_plat)
        .replace("__URL__", safe_url)
        .replace("__PL_BTN__", pl_btn)
        .replace("__TOTAL_MS__", str(max(3000, int(timeout_sec) * 1000)))
    )


class PopupAPI:
    def __init__(self, url: str, port: int, get_window):
        self._url = url
        self._port = port
        self._get_window = get_window

    def acao(self, act: str) -> None:
        def _send_and_close() -> None:
            try:
                requests.post(
                    f"http://127.0.0.1:{self._port}/popup_action",
                    json={"url": self._url, "action": act},
                    timeout=3,
                )
            except Exception:
                pass
            self.fechar()

        threading.Thread(target=_send_and_close, daemon=True).start()

    def fechar(self) -> None:
        win = self._get_window()
        if win:
            try:
                win.destroy()
            except Exception:
                pass


def _screen_size() -> tuple[int, int]:
    try:
        u = ctypes.windll.user32
        return u.GetSystemMetrics(0), u.GetSystemMetrics(1)
    except Exception:
        return 1920, 1080


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--url", required=True)
    parser.add_argument("--platform", default="Web")
    parser.add_argument("--timeout", type=int, default=8)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--is-playlist", action="store_true")
    args = parser.parse_args()

    sw, sh = _screen_size()
    w, h = 404, 174
    x = max(12, sw - w - 18)
    y = max(12, sh - h - 54)

    win_holder = [None]
    api = PopupAPI(args.url, args.port, lambda: win_holder[0])
    win = webview.create_window(
        _WIN_TITLE,
        html=_build_html(args.url, args.platform, args.timeout, args.is_playlist),
        width=w,
        height=h,
        x=x,
        y=y,
        frameless=True,
        transparent=True,
        on_top=True,
        resizable=False,
        js_api=api,
    )
    win_holder[0] = win

    def on_loaded() -> None:
        threading.Timer(0.05, _aplicar_estilo_janela).start()

    win.events.loaded += on_loaded
    webview.start(gui="edgechromium", private_mode=True)


if __name__ == "__main__":
    main()
