"""Gerenciamento de configurações persistentes do LanAPP."""
import json
import os
from pathlib import Path
from typing import Any

from dotenv import load_dotenv

BASE = Path(__file__).resolve().parent
load_dotenv(BASE / ".env")
CONFIG_PATH = BASE / "config.json"


def _default_clients_dir() -> str:
    env_dir = (os.getenv("OUTPUT_DIR") or "./clientes").strip()
    p = Path(env_dir)
    if not p.is_absolute():
        p = BASE / p
    return str(p)


def default_config() -> dict[str, Any]:
    return {
        "clipboard_mode": "popup",  # "popup" | "silent" | "off"
        "quick_download_dir": str(BASE / "downloads_rapidos"),
        "clients_dir": _default_clients_dir(),
        "default_quick_format": "MP3",  # "MP3" | "MP4"
        "popup_timeout_sec": 8,
        "close_to_tray": True,
        "fallback_direct_audio": True,
        "max_concurrent_downloads": 2,
    }


def load_config(path: Path = CONFIG_PATH) -> dict[str, Any]:
    cfg = default_config()
    if path.is_file():
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                cfg.update(data)
        except Exception:
            pass
    if cfg.get("clipboard_mode") not in ("popup", "silent", "off"):
        cfg["clipboard_mode"] = "popup"
    if cfg.get("default_quick_format") not in ("MP3", "MP4"):
        cfg["default_quick_format"] = "MP3"
    try:
        cfg["max_concurrent_downloads"] = max(1, min(3, int(cfg.get("max_concurrent_downloads", 2))))
    except Exception:
        cfg["max_concurrent_downloads"] = 2
    try:
        cfg["popup_timeout_sec"] = max(3, min(30, int(cfg.get("popup_timeout_sec", 8))))
    except Exception:
        cfg["popup_timeout_sec"] = 8
    return cfg


def save_config(cfg: dict[str, Any], path: Path = CONFIG_PATH) -> None:
    merged = default_config()
    merged.update(cfg)
    path.write_text(json.dumps(merged, indent=2, ensure_ascii=False), encoding="utf-8")


def _resolve_dir(raw: str, fallback: Path) -> Path:
    p = Path((raw or "").strip() or fallback)
    if not p.is_absolute():
        p = BASE / p
    p.mkdir(parents=True, exist_ok=True)
    return p


def get_quick_dir(cfg: dict[str, Any]) -> Path:
    return _resolve_dir(cfg.get("quick_download_dir", ""), BASE / "downloads_rapidos")


def get_clients_dir(cfg: dict[str, Any]) -> Path:
    return _resolve_dir(cfg.get("clients_dir", ""), BASE / "clientes")
