"""Gerenciador do ícone na bandeja do sistema (System Tray) via pystray."""
import threading
from pathlib import Path
from typing import Callable, Optional

import pystray
from PIL import Image, ImageDraw


def _carregar_icone(ico_path: Path) -> Image.Image:
    if ico_path.is_file():
        try:
            return Image.open(ico_path).convert("RGBA")
        except Exception:
            pass
    img = Image.new("RGBA", (64, 64), (37, 99, 235, 255))
    draw = ImageDraw.Draw(img)
    draw.ellipse((14, 14, 50, 50), fill=(255, 255, 255, 255))
    draw.polygon([(28, 22), (28, 42), (44, 32)], fill=(37, 99, 235, 255))
    return img


class TrayManager:
    def __init__(
        self,
        ico_path: Path,
        get_mode: Callable[[], str],
        on_open_app: Callable[[], None],
        on_open_browser: Callable[[], None],
        on_open_quick_dir: Callable[[], None],
        on_open_clients_dir: Callable[[], None],
        on_set_mode: Callable[[str], None],
        on_exit: Callable[[], None],
    ):
        self.ico_path = ico_path
        self.get_mode = get_mode
        self.on_open_app = on_open_app
        self.on_open_browser = on_open_browser
        self.on_open_quick_dir = on_open_quick_dir
        self.on_open_clients_dir = on_open_clients_dir
        self.on_set_mode = on_set_mode
        self.on_exit = on_exit
        self._icon: Optional[pystray.Icon] = None
        self._thread: Optional[threading.Thread] = None

    def _build_menu(self) -> pystray.Menu:
        mode_menu = pystray.Menu(
            pystray.MenuItem(
                "Mini-Popup Flutuante",
                lambda _icon, _item: self.on_set_mode("popup"),
                checked=lambda _item: self.get_mode() == "popup",
                radio=True,
            ),
            pystray.MenuItem(
                "Modo Silencioso (Automático)",
                lambda _icon, _item: self.on_set_mode("silent"),
                checked=lambda _item: self.get_mode() == "silent",
                radio=True,
            ),
            pystray.MenuItem(
                "Desligado",
                lambda _icon, _item: self.on_set_mode("off"),
                checked=lambda _item: self.get_mode() == "off",
                radio=True,
            ),
        )
        return pystray.Menu(
            pystray.MenuItem("Abrir LanAPP", lambda _i, _it: self.on_open_app(), default=True),
            pystray.MenuItem("🌐 Abrir Navegador Explorar", lambda _i, _it: self.on_open_browser()),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("⚡ Pasta Downloads Rápidos", lambda _i, _it: self.on_open_quick_dir()),
            pystray.MenuItem("📁 Pasta de Clientes", lambda _i, _it: self.on_open_clients_dir()),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("Captura Ctrl+C", mode_menu),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("Sair", lambda _i, _it: self.on_exit()),
        )

    def start(self) -> None:
        if self._icon is not None:
            return
        img = _carregar_icone(self.ico_path)
        self._icon = pystray.Icon("LanAPP", img, "LanAPP - Músicas & Vídeos", menu=self._build_menu())
        self._thread = threading.Thread(target=self._icon.run, daemon=True, name="tray-icon")
        self._thread.start()

    def refresh_menu(self) -> None:
        if self._icon is not None:
            try:
                self._icon.update_menu()
            except Exception:
                pass

    def notify(self, title: str, message: str) -> None:
        if self._icon is None:
            return
        try:
            self._icon.notify(message[:200], title[:60])
        except Exception:
            pass

    def stop(self) -> None:
        if self._icon is not None:
            try:
                self._icon.stop()
            except Exception:
                pass
            self._icon = None
