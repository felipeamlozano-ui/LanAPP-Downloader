"""Detecção, classificação e normalização de URLs suportadas."""
import re
from urllib.parse import urlparse

import requests

LINK_RE = re.compile(
    r"https?://(?:www\.|m\.|music\.|vm\.|vt\.|web\.)?"
    r"(?:"
    r"youtube\.com/(?:watch\?[^\s]*v=[\w\-]+|shorts/[\w\-]+|live/[\w\-]+|playlist\?[^\s]*list=[\w\-]+)"
    r"|youtu\.be/[\w\-]+"
    r"|instagram\.com/(?:reels?|p|tv|share)/[\w\-]+"
    r"|instagr\.am/[\w\-/]+"
    r"|facebook\.com/(?:reel|watch|share(?:/[rv])?|[\w\.\-]+/videos)/[^\s]+"
    r"|fb\.watch/[\w\-]+"
    r"|tiktok\.com/(?:@[\w\.\-]+/(?:video|photo)/\d+|t/[\w\-]+)"
    r"|(?:vm|vt)\.tiktok\.com/[\w\-]+"
    r"|soundcloud\.com/[\w\-/]+"
    r"|kwai\.com/[^\s]+"
    r"|(?:x|twitter)\.com/[\w\-]+/status/\d+"
    r"|vimeo\.com/\d+"
    r"|dailymotion\.com/video/[\w\-]+"
    r")[^\s]*",
    re.IGNORECASE,
)

GENERIC_URL_RE = re.compile(r"https?://[^\s<>\"']+", re.IGNORECASE)
_SHORT_HOSTS = ("fb.watch", "vm.tiktok.com", "vt.tiktok.com", "instagr.am")


def _limpar_url(url: str) -> str:
    return url.strip().rstrip(".,;:!?)>]\"'")


def extrair_links(texto: str, permitir_genericos: bool = False) -> list[str]:
    """Extrai URLs únicas mantendo a ordem. Se permitir_genericos=True, aceita qualquer URL http(s)."""
    if not texto:
        return []
    vistos: set[str] = set()
    saida: list[str] = []
    for match in LINK_RE.findall(texto):
        u = _limpar_url(match)
        if u and u not in vistos:
            vistos.add(u)
            saida.append(u)
    if permitir_genericos:
        for match in GENERIC_URL_RE.findall(texto):
            u = _limpar_url(match)
            if u and u not in vistos:
                vistos.add(u)
                saida.append(u)
    return saida


def identificar_plataforma(url: str) -> str:
    host = (urlparse(url).netloc or "").lower()
    if "youtube.com" in host or "youtu.be" in host:
        return "YouTube"
    if "instagram.com" in host or "instagr.am" in host:
        return "Instagram"
    if "tiktok.com" in host:
        return "TikTok"
    if "facebook.com" in host or "fb.watch" in host:
        return "Facebook"
    if "soundcloud.com" in host:
        return "SoundCloud"
    if "x.com" in host or "twitter.com" in host:
        return "X"
    return "Web"


def eh_youtube(url: str) -> bool:
    return identificar_plataforma(url) == "YouTube"


def eh_playlist(url: str) -> bool:
    """Detecta se a URL aponta para playlist, álbum, set ou aba de vídeos de canal."""
    low = (url or "").lower()
    if any(tok in low for tok in ("list=", "/playlist", "/sets/", "/albums/")):
        return True
    if re.search(r"youtube\.com/(?:@[\w.\-]+|c/[\w.\-]+|channel/[\w\-]+|user/[\w.\-]+)/(?:videos|playlists|streams)", low):
        return True
    return False


def eh_link_curto(url: str) -> bool:
    low = (url or "").lower()
    host = (urlparse(low).netloc or "").lstrip("www.")
    if any(h in host for h in _SHORT_HOSTS):
        return True
    return "/share/" in low or "/t/" in low


def resolver_redirecionamento(url: str, timeout: int = 6) -> str:
    """Resolve links curtos/compartilhados (fb.watch, /share/, vm.tiktok) para a URL final."""
    if not eh_link_curto(url):
        return url
    headers = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36"}
    try:
        resp = requests.head(url, allow_redirects=True, timeout=timeout, headers=headers)
        if resp.url and resp.url.startswith("http"):
            return resp.url
    except Exception:
        pass
    try:
        resp = requests.get(url, allow_redirects=True, timeout=timeout, stream=True, headers=headers)
        resp.close()
        if resp.url and resp.url.startswith("http"):
            return resp.url
    except Exception:
        pass
    return url
