"""LanAPP v2 — Interface Glassmorphic estilo iOS/macOS via Edge WebView2 + Bandeja + Fila."""
import ctypes
import json
import os
import subprocess
import sys
import threading
import time
from datetime import datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Optional

# Define AppUserModelID próprio antes de criar qualquer janela para fixar ícone na Barra de Tarefas
try:
    ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID("LanHouse.LanAPP.MediaStudio.2")
except Exception:
    pass

# Cap de cache em disco do WebView2 para manter o SSD sempre leve
os.environ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
    "--disk-cache-size=52428800 "
    "--media-cache-size=33554432"
)

import pyperclip  # noqa: E402
import webview  # noqa: E402

import config  # noqa: E402
import downloader  # noqa: E402
import url_utils  # noqa: E402
from queue_manager import DownloadItem, DownloadQueue  # noqa: E402
from tray_manager import TrayManager  # noqa: E402

BASE = Path(__file__).resolve().parent
UI_INDEX = BASE / "ui" / "index.html"
APP_TITLE = "LanAPP"
_MUTEX_NAME = "Global\\LanAPP_SingleInstance_v2"
_INSTANCE_MUTEX = None


def _garantir_instancia_unica() -> bool:
    """Garante apenas 1 instância do app rodando (evita 2 popups simultâneos)."""
    global _INSTANCE_MUTEX
    try:
        kernel32 = ctypes.windll.kernel32
        _INSTANCE_MUTEX = kernel32.CreateMutexW(None, False, _MUTEX_NAME)
        if kernel32.GetLastError() == 183:  # ERROR_ALREADY_EXISTS
            user32 = ctypes.windll.user32
            hwnd = user32.FindWindowW(None, APP_TITLE)
            if hwnd:
                user32.ShowWindow(hwnd, 9)  # SW_RESTORE
                user32.SetForegroundWindow(hwnd)
            return False
    except Exception:
        pass
    return True


def _aplicar_dwm_e_icone(titulo: str, ico_path: Path) -> None:
    """Aplica cantos arredondados, Mica/Acrylic e ícone real na barra de tarefas e título."""
    try:
        user32 = ctypes.windll.user32
        hwnd = user32.FindWindowW(None, titulo)
        if not hwnd:
            return
        dwmapi = ctypes.windll.dwmapi
        pref = ctypes.c_int(2)  # DWMWCP_ROUND
        dwmapi.DwmSetWindowAttribute(hwnd, 33, ctypes.byref(pref), ctypes.sizeof(pref))
        backdrop = ctypes.c_int(2)  # DWMSBT_MAINWINDOW (Mica)
        dwmapi.DwmSetWindowAttribute(hwnd, 38, ctypes.byref(backdrop), ctypes.sizeof(backdrop))

        if ico_path.is_file():
            # IMAGE_ICON = 1, LR_LOADFROMFILE = 0x0010, LR_DEFAULTSIZE = 0x0040
            hicon_big = user32.LoadImageW(None, str(ico_path), 1, 48, 48, 0x0010)
            hicon_small = user32.LoadImageW(None, str(ico_path), 1, 16, 16, 0x0010)
            WM_SETICON = 0x0080
            if hicon_big:
                user32.SendMessageW(hwnd, WM_SETICON, 1, hicon_big)
            if hicon_small:
                user32.SendMessageW(hwnd, WM_SETICON, 0, hicon_small)
    except Exception:
        pass


class AppCore:
    def __init__(self, get_window):
        self._get_window = get_window
        downloader.limpar_temp()
        self.cfg = config.load_config()
        config.get_quick_dir(self.cfg)
        config.get_clients_dir(self.cfg)

        self._encerrando = False
        self._ui_ready = False
        self._browser_proc: Optional[subprocess.Popen] = None
        self._popup_proc: Optional[subprocess.Popen] = None
        self._last_captured: dict[str, float] = {}

        try:
            self._ultimo_clip = pyperclip.paste() or ""
        except Exception:
            self._ultimo_clip = ""

        self.queue = DownloadQueue(
            max_workers=self.cfg["max_concurrent_downloads"],
            fallback_direct_audio=self.cfg["fallback_direct_audio"],
            on_added=self._on_item_added,
            on_update=self._on_item_update,
            on_done=self._on_item_done,
            on_removed=self._on_item_removed,
            on_order_changed=self._on_order_changed,
        )

        self.ipc_server, self.ipc_port = self._iniciar_ipc()

        self.tray = TrayManager(
            ico_path=BASE / "app.ico",
            get_mode=lambda: self.cfg.get("clipboard_mode", "popup"),
            on_open_app=self.restaurar_janela,
            on_open_browser=self.abrir_explorar,
            on_open_quick_dir=self.abrir_pasta_rapidos,
            on_open_clients_dir=self.abrir_pasta_clientes,
            on_set_mode=self.definir_modo_clipboard,
            on_exit=self.sair_definitivo,
        )
        self.tray.start()

        threading.Thread(target=self._loop_clipboard, daemon=True, name="clipboard-watcher").start()

    # ---------- Comunicação UI ----------
    def _eval_js(self, code: str) -> None:
        if self._encerrando or not self._ui_ready:
            return
        win = self._get_window()
        if not win:
            return
        try:
            win.evaluate_js(code)
        except Exception:
            pass

    def _serialize_item(self, item: DownloadItem) -> dict[str, Any]:
        return {
            "id": item.id,
            "url": item.url,
            "pasta": item.pasta,
            "cliente": item.cliente,
            "formato": item.formato,
            "origem": item.origem,
            "plataforma": url_utils.identificar_plataforma(item.url),
            "status": item.status,
            "progresso": item.progresso,
            "mensagem": item.mensagem,
        }

    def _push_item(self, item: DownloadItem) -> None:
        payload = json.dumps(self._serialize_item(item), ensure_ascii=False)
        threading.Thread(
            target=self._eval_js,
            args=(f"window.__lanapp && window.__lanapp.onItem({payload});",),
            daemon=True,
        ).start()

    def _push_removed(self, item_id: str) -> None:
        payload = json.dumps(item_id)
        threading.Thread(
            target=self._eval_js,
            args=(f"window.__lanapp && window.__lanapp.onRemoved({payload});",),
            daemon=True,
        ).start()

    def _push_order(self, ids: list[str]) -> None:
        payload = json.dumps(ids)
        threading.Thread(
            target=self._eval_js,
            args=(f"window.__lanapp && window.__lanapp.onOrder({payload});",),
            daemon=True,
        ).start()

    def _push_queue_state(self) -> None:
        payload = json.dumps({"paused": self.queue.is_paused()})
        threading.Thread(
            target=self._eval_js,
            args=(f"window.__lanapp && window.__lanapp.onQueueState({payload});",),
            daemon=True,
        ).start()

    def _push_config(self) -> None:
        payload = json.dumps(self.cfg, ensure_ascii=False)
        threading.Thread(
            target=self._eval_js,
            args=(f"window.__lanapp && window.__lanapp.onConfig({payload});",),
            daemon=True,
        ).start()

    def _on_item_added(self, item: DownloadItem) -> None:
        self._push_item(item)

    def _on_item_update(self, item: DownloadItem) -> None:
        self._push_item(item)

    def _on_item_removed(self, item_id: str) -> None:
        self._push_removed(item_id)

    def _on_order_changed(self, ids: list[str]) -> None:
        self._push_order(ids)

    def _on_item_done(self, item: DownloadItem) -> None:
        self._push_item(item)
        if item.origem in ("clipboard", "browser"):
            if item.status == "CONCLUÍDO" and item.arquivo_final:
                self.tray.notify("Download Concluído", f"{item.arquivo_final.name} salvo em Downloads Rápidos.")
            elif item.status == "ERRO":
                self.tray.notify("Erro no Download", item.mensagem)

    # ---------- IPC Local ----------
    def _iniciar_ipc(self) -> tuple[ThreadingHTTPServer, int]:
        core = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                try:
                    tam = int(self.headers.get("Content-Length") or 0)
                    data = json.loads(self.rfile.read(tam).decode("utf-8"))
                except Exception:
                    self.send_response(400)
                    self.end_headers()
                    return

                if self.path == "/enqueue":
                    url = (data.get("url") or "").strip()
                    fmt = (data.get("formato") or "MP3").upper()
                    is_pl = bool(data.get("is_playlist", False))
                    limit = int(data.get("limit") or 0) or None
                    if url.startswith("http"):
                        if is_pl:
                            core._enfileirar_playlist(
                                url,
                                config.get_quick_dir(core.cfg),
                                "Explorar Playlist",
                                fmt,
                                origem="browser",
                                limite=limit,
                            )
                        else:
                            core._enfileirar_browser(url, fmt)
                        self.send_response(200)
                        self.end_headers()
                        self.wfile.write(b'{"ok":true}')
                        return

                if self.path == "/popup_action":
                    url = (data.get("url") or "").strip()
                    action = (data.get("action") or "").strip()
                    if url.startswith("http"):
                        if action == "silent":
                            core.definir_modo_clipboard("silent")
                            fmt = core.cfg.get("default_quick_format", "MP3")
                            core._enfileirar_rapido(url, fmt, origem="clipboard")
                            core.tray.notify("Modo Silencioso Ativado", f"Baixando {fmt} em segundo plano.")
                        elif action == "playlist":
                            fmt = core.cfg.get("default_quick_format", "MP3")
                            core._enfileirar_playlist(
                                url, config.get_quick_dir(core.cfg), "Playlist Rápida", fmt, origem="clipboard"
                            )
                        elif action in ("MP3", "MP4"):
                            core._enfileirar_rapido(url, action, origem="clipboard")
                        self.send_response(200)
                        self.end_headers()
                        self.wfile.write(b'{"ok":true}')
                        return

                self.send_response(400)
                self.end_headers()

            def log_message(self, format, *args):
                return

        srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        port = srv.server_address[1]
        threading.Thread(target=srv.serve_forever, daemon=True, name="ipc-server").start()
        return srv, port

    # ---------- Monitoramento de Clipboard ----------
    def _loop_clipboard(self) -> None:
        while not self._encerrando:
            time.sleep(0.55)
            modo = self.cfg.get("clipboard_mode", "popup")
            if modo == "off":
                continue
            try:
                atual = pyperclip.paste() or ""
                if atual and atual != self._ultimo_clip:
                    self._ultimo_clip = atual
                    links = url_utils.extrair_links(atual, permitir_genericos=False)
                    if links:
                        url = links[0]
                        agora = time.monotonic()
                        if agora - self._last_captured.get(url, 0.0) < 4.0:
                            continue
                        self._last_captured[url] = agora
                        self._tratar_link_capturado(url, modo)
            except Exception:
                pass

    def _tratar_link_capturado(self, url: str, modo: str) -> None:
        plat = url_utils.identificar_plataforma(url)
        if modo == "silent":
            fmt = self.cfg.get("default_quick_format", "MP3")
            self._enfileirar_rapido(url, fmt, origem="clipboard")
            self.tray.notify("LanAPP — Download Iniciado", f"{plat} ({fmt}) em Downloads Rápidos.")
            return

        if self._popup_proc and self._popup_proc.poll() is None:
            try:
                self._popup_proc.terminate()
            except Exception:
                pass

        script = str(BASE / "popup_capture.py")
        args = [
            sys.executable,
            script,
            "--url",
            url,
            "--platform",
            plat,
            "--timeout",
            str(self.cfg.get("popup_timeout_sec", 8)),
            "--port",
            str(self.ipc_port),
        ]
        if url_utils.eh_playlist(url):
            args.append("--is-playlist")
        self._popup_proc = subprocess.Popen(args, cwd=str(BASE))

    # ---------- Ações ----------
    def _enfileirar_rapido(self, url: str, formato: str, origem: str) -> None:
        pasta = config.get_quick_dir(self.cfg)
        self.queue.enqueue(url, str(pasta), "Captura Rápida", formato, origem=origem)

    def _enfileirar_browser(self, url: str, formato: str) -> None:
        self._enfileirar_rapido(url, formato, origem="browser")
        self.tray.notify("LanAPP Explorar", f"Download {formato} iniciado em Downloads Rápidos.")

    def _enfileirar_playlist(
        self,
        url: str,
        pasta_base: Path,
        cliente: str,
        formato: str,
        origem: str,
        limite: Optional[int] = None,
    ) -> None:
        def _worker() -> None:
            threading.Thread(
                target=self._eval_js,
                args=("window.__lanapp && window.__lanapp.onToast('Lendo playlist...');",),
                daemon=True,
            ).start()
            try:
                titulo, urls = downloader.expandir_playlist(url, limite=limite)
            except Exception as exc:
                msg = downloader.traduzir_erro(exc)
                self.tray.notify("Erro na Playlist", msg)
                threading.Thread(
                    target=self._eval_js,
                    args=(f"window.__lanapp && window.__lanapp.onToast({json.dumps(msg)});",),
                    daemon=True,
                ).start()
                return

            if not urls:
                self.tray.notify("Playlist vazia", "Nenhum vídeo encontrado nessa URL.")
                threading.Thread(
                    target=self._eval_js,
                    args=("window.__lanapp && window.__lanapp.onToast('Nenhum vídeo encontrado na playlist.');",),
                    daemon=True,
                ).start()
                return

            destino = pasta_base / titulo
            destino.mkdir(parents=True, exist_ok=True)
            for u in urls:
                self.queue.enqueue(u, str(destino), cliente, formato, origem=origem)
            aviso = f"Playlist '{titulo}': {len(urls)} itens na fila ({formato})."
            self.tray.notify("Playlist adicionada", aviso)
            threading.Thread(
                target=self._eval_js,
                args=(f"window.__lanapp && window.__lanapp.onToast({json.dumps(aviso)});",),
                daemon=True,
            ).start()

        threading.Thread(target=_worker, daemon=True, name="playlist-expand").start()

    def definir_modo_clipboard(self, modo: str) -> None:
        self.cfg["clipboard_mode"] = modo
        config.save_config(self.cfg)
        self.tray.refresh_menu()
        self._push_config()

    def abrir_pasta_rapidos(self) -> None:
        os.startfile(str(config.get_quick_dir(self.cfg)))

    def abrir_pasta_clientes(self) -> None:
        os.startfile(str(config.get_clients_dir(self.cfg)))

    def abrir_explorar(self) -> None:
        if self._browser_proc and self._browser_proc.poll() is None:
            self.tray.notify("LanAPP Explorar", "O navegador integrado já está aberto.")
            return
        script = str(BASE / "browser_window.py")
        self._browser_proc = subprocess.Popen(
            [sys.executable, script, "--port", str(self.ipc_port)],
            cwd=str(BASE),
        )

    def restaurar_janela(self) -> None:
        win = self._get_window()
        if win:
            try:
                win.show()
                win.restore()
            except Exception:
                pass

    def sair_definitivo(self) -> None:
        if self._encerrando:
            return
        if self.queue.count_active() > 0:
            self.restaurar_janela()
            self.tray.notify(
                "Downloads em andamento",
                "Pause ou cancele os downloads na aba Downloads antes de encerrar o aplicativo.",
            )
            threading.Thread(
                target=self._eval_js,
                args=("window.__lanapp && window.__lanapp.onToast('Há downloads ativos! Pause ou cancele antes de sair.');",),
                daemon=True,
            ).start()
            return

        self._encerrando = True
        try:
            self.tray.stop()
        except Exception:
            pass
        try:
            self.ipc_server.shutdown()
        except Exception:
            pass
        for proc in (self._browser_proc, self._popup_proc):
            try:
                if proc and proc.poll() is None:
                    proc.terminate()
            except Exception:
                pass
        try:
            self.queue.shutdown(wait=False)
        except Exception:
            pass
        downloader.limpar_temp()
        win = self._get_window()
        if win:
            try:
                win.destroy()
            except Exception:
                pass


class AppAPI:
    """Ponte JS <-> Python. Não armazena referência direta à janela para evitar recursão do pywebview."""

    def __init__(self, core: AppCore, get_window):
        self._core = core
        self._get_window = get_window

    def get_state(self) -> dict[str, Any]:
        items = [self._core._serialize_item(it) for it in self._core.queue.get_ordered_items()]
        return {
            "cfg": self._core.cfg,
            "items": items,
            "queue_paused": self._core.queue.is_paused(),
        }

    def paste_clipboard(self) -> str:
        try:
            txt = pyperclip.paste() or ""
            links = url_utils.extrair_links(txt, permitir_genericos=True)
            return "\n".join(links)
        except Exception:
            return ""

    def enqueue_manual(
        self,
        texto: str,
        nome: str,
        formato: str,
        expand_playlist: bool = False,
        playlist_limit: int = 0,
    ) -> int:
        links = url_utils.extrair_links(texto, permitir_genericos=True)
        if not links:
            return 0
        pasta_nome = downloader.sanitizar_texto(nome) or datetime.now().strftime("Cliente_%d-%m-%Y_%H-%M")
        fmt = "MP4" if "MP4" in (formato or "").upper() else "MP3"
        pasta = config.get_clients_dir(self._core.cfg) / pasta_nome
        pasta.mkdir(parents=True, exist_ok=True)
        limite = int(playlist_limit) if playlist_limit and int(playlist_limit) > 0 else None
        count = 0
        for u in links:
            if expand_playlist and url_utils.eh_playlist(u):
                self._core._enfileirar_playlist(u, pasta, pasta_nome, fmt, origem="manual", limite=limite)
                count += 1
            else:
                self._core.queue.enqueue(u, str(pasta), pasta_nome, fmt, origem="manual")
                count += 1
        return count

    def pause_queue(self) -> bool:
        self._core.queue.pause_queue()
        self._core._push_queue_state()
        return True

    def resume_queue(self) -> bool:
        self._core.queue.resume_queue()
        self._core._push_queue_state()
        return False

    def pause_item(self, item_id: str) -> bool:
        return self._core.queue.pause_item(item_id)

    def resume_item(self, item_id: str) -> bool:
        return self._core.queue.resume_item(item_id)

    def cancel_item(self, item_id: str) -> bool:
        return self._core.queue.cancel_item(item_id)

    def delete_item(self, item_id: str) -> bool:
        return self._core.queue.delete_item(item_id)

    def move_top(self, item_id: str) -> bool:
        return self._core.queue.move_top(item_id)

    def move_up(self, item_id: str) -> bool:
        return self._core.queue.move_up(item_id)

    def retry_item(self, item_id: str) -> bool:
        return self._core.queue.retry(item_id) is not None

    def clear_completed(self) -> None:
        self._core.queue.clear_completed()

    def open_quick_dir(self) -> None:
        self._core.abrir_pasta_rapidos()

    def open_clients_dir(self) -> None:
        self._core.abrir_pasta_clientes()

    def open_folder(self, path: str) -> None:
        if path and Path(path).exists():
            os.startfile(path)

    def open_explore(self) -> None:
        self._core.abrir_explorar()

    def pick_quick_dir(self) -> str:
        win = self._get_window()
        if not win:
            return ""
        try:
            res = win.create_file_dialog(webview.FileDialog.FOLDER, directory=str(config.get_quick_dir(self._core.cfg)))
            if res and len(res) > 0:
                escolhida = str(res[0])
                self.update_config({"quick_download_dir": escolhida})
                return escolhida
        except Exception:
            pass
        return ""

    def update_config(self, patch: dict[str, Any]) -> dict[str, Any]:
        self._core.cfg.update(patch or {})
        config.save_config(self._core.cfg)
        if "max_concurrent_downloads" in (patch or {}):
            self._core.queue.set_max_workers(self._core.cfg["max_concurrent_downloads"])
        if "fallback_direct_audio" in (patch or {}):
            self._core.queue.set_fallback_direct_audio(self._core.cfg["fallback_direct_audio"])
        self._core.tray.refresh_menu()
        self._core._push_config()
        return self._core.cfg


def main() -> None:
    if not _garantir_instancia_unica():
        return

    win_holder = [None]
    core = AppCore(lambda: win_holder[0])
    api = AppAPI(core, lambda: win_holder[0])

    win = webview.create_window(
        APP_TITLE,
        url=UI_INDEX.as_uri(),
        width=1060,
        height=730,
        min_size=(860, 600),
        js_api=api,
    )
    win_holder[0] = win

    def on_loaded() -> None:
        core._ui_ready = True
        threading.Timer(0.15, lambda: _aplicar_dwm_e_icone(APP_TITLE, BASE / "app.ico")).start()

    def on_closing() -> bool:
        if core._encerrando:
            return True
        if core.queue.count_active() > 0 or core.cfg.get("close_to_tray", True):
            win.hide()
            msg = (
                "Downloads em andamento — continuando na bandeja."
                if core.queue.count_active() > 0
                else "Captura Ctrl+C segue ativa na bandeja."
            )
            core.tray.notify("LanAPP em segundo plano", msg)
            return False
        core.sair_definitivo()
        return True

    win.events.loaded += on_loaded
    win.events.closing += on_closing
    webview.start(gui="edgechromium", private_mode=False)


if __name__ == "__main__":
    main()
