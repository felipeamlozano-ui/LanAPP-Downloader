"""Extração de metadados, identificação da música e download em MP3/MP4 com proteção de SSD."""
import asyncio
import json
import logging
import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
import unicodedata
from pathlib import Path
from typing import Any, Callable, Optional

import yt_dlp

import url_utils

log = logging.getLogger("downloader")

BASE_DIR = Path(__file__).resolve().parent
TEMP_DIR = BASE_DIR / "_temp"

GENERICOS = ("áudio original", "audio original", "original audio", "original sound", "som original")
MODELOS_GEMINI = ["gemini-2.5-flash-lite", "gemini-2.5-flash"]
_GEMINI_LOCK = threading.Lock()
_FFMPEG_LOCK = threading.Semaphore(1)
_ENCODER_LOCK = threading.Lock()
_ENCODER_H264_CACHE: Optional[str] = None
_ENCODERS_H264_GPU = ("h264_amf", "h264_nvenc", "h264_qsv", "h264_mf")
_ULTIMA_REQ_GEMINI = 0.0
_INTERVALO_GEMINI = 4.5
_NO_VIDEO_FLAGS = ("no video", "there is no video", "no formats", "requested format is not available")
_LOGIN_FLAGS = (
    "empty media response",
    "login",
    "cookies",
    "rate-limit",
    "restricted",
    "sign in",
    "confirm you're not a bot",
    "age",
    "http error 403",
    "http error 429",
    "http error 401",
    "http error 400",
    "private",
)
_PENALIZADOS_YT = ("react", "reaction", "karaoke", "playback", "tutorial", "cover")
_PROC_FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000) | getattr(
    subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0x00004000
)

ProgressCallback = Optional[Callable[[float, str], None]]


class DownloadCancelled(Exception):
    """Sinaliza cancelamento limpo do download pelo usuário."""


def limpar_temp() -> None:
    """Remove resíduos temporários de execuções anteriores sem falhar se algo estiver em uso."""
    if not TEMP_DIR.exists():
        return
    for item in TEMP_DIR.iterdir():
        try:
            if item.is_dir():
                shutil.rmtree(item, ignore_errors=True)
            else:
                item.unlink(missing_ok=True)
        except Exception:
            pass


def _garantir_temp_dir() -> Path:
    TEMP_DIR.mkdir(parents=True, exist_ok=True)
    return TEMP_DIR


def sanitizar_texto(texto: str) -> str:
    """Remove acentos, emojis e caracteres especiais (mantém letras, números, espaço e hífen)."""
    texto = unicodedata.normalize("NFKD", texto or "")
    texto = texto.encode("ascii", "ignore").decode("ascii")
    texto = re.sub(r"[^A-Za-z0-9 \-]", "", texto)
    texto = re.sub(r"\s+", " ", texto).strip()
    return texto[:120].strip()


def traduzir_erro(exc: Exception) -> str:
    """Converte erros técnicos do yt-dlp em mensagens claras em português."""
    msg = str(exc or "").lower()
    if "sign in" in msg or "bot" in msg or "cookies" in msg or "login" in msg:
        return "Site exigiu login/verificação — entre na sua conta na aba Explorar e tente de novo"
    if "private" in msg or "members-only" in msg or "unavailable" in msg:
        return "Vídeo privado, exclusivo para membros ou indisponível"
    if "age" in msg:
        return "Conteúdo com restrição de idade — faça login na aba Explorar"
    if "429" in msg or "rate-limit" in msg:
        return "Limite temporário de requisições (429) — aguarde alguns instantes e tente de novo"
    if "403" in msg or "401" in msg:
        return "Acesso bloqueado pelo servidor (403/401) — tente via navegador Explorar"
    if "unsupported url" in msg:
        return "URL não suportada pelo extrator"
    if "timed out" in msg or "timeout" in msg:
        return "Tempo esgotado na conexão; verifique a internet e tente novamente"
    return f"Falha no download: {str(exc)[:110]}"


def _eh_generico(valor: Optional[str]) -> bool:
    if not valor or not valor.strip():
        return True
    v = valor.strip().lower()
    return any(g in v for g in GENERICOS)


def _opcoes_cookies() -> dict[str, Any]:
    """Retorna opções de cookies do yt-dlp se configuradas no ambiente ou em cookies.txt."""
    arquivo_env = (os.getenv("COOKIES_FILE") or "").strip()
    if arquivo_env and Path(arquivo_env).is_file():
        return {"cookiefile": arquivo_env}
    padrao = BASE_DIR / "cookies.txt"
    if padrao.is_file() and padrao.stat().st_size > 0:
        return {"cookiefile": str(padrao)}
    navegador = (os.getenv("COOKIES_FROM_BROWSER") or "").strip()
    if navegador:
        return {"cookiesfrombrowser": (navegador,)}
    return {}


def _opcoes_ytdlp(base: dict[str, Any], usar_cookies: bool = True) -> dict[str, Any]:
    opts: dict[str, Any] = {
        "concurrent_fragment_downloads": 1,
        "buffersize": 1024 * 1024,
        "retries": 3,
        "fragment_retries": 3,
        "socket_timeout": 20,
    }
    node_path = shutil.which("node")
    if node_path:
        opts["js_runtimes"] = {"node": {"path": node_path}}
        opts["remote_components"] = ["ejs:github"]
    opts.update(base)
    if usar_cookies:
        opts.update(_opcoes_cookies())
    return opts


def _criar_progress_hook(
    on_progress: ProgressCallback,
    base_pct: float = 0.0,
    span_pct: float = 0.8,
    cancel_event: Optional[threading.Event] = None,
):
    def _hook(d: dict[str, Any]) -> None:
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()
        if not on_progress:
            return
        st = d.get("status")
        if st == "downloading":
            total = d.get("total_bytes") or d.get("total_bytes_estimate") or 0
            baixado = d.get("downloaded_bytes") or 0
            frac = min(1.0, baixado / total) if total > 0 else 0.2
            pct = base_pct + frac * span_pct
            vel = d.get("_speed_str") or ""
            msg = f"Baixando... {int(frac * 100)}%" + (f" ({vel.strip()})" if vel else "")
            on_progress(pct, msg)
        elif st == "finished":
            on_progress(base_pct + span_pct, "Convertendo arquivo...")

    return _hook


def _precisa_retry_auth(exc: Exception) -> bool:
    msg = str(exc or "").lower()
    return any(flag in msg for flag in _LOGIN_FLAGS) or ("could not copy" in msg and "cookie" in msg)


def _opcoes_mp3_sem_post(destino: Path, nome_base: str, usar_cookies: bool = False, extra: Optional[dict] = None) -> dict[str, Any]:
    base: dict[str, Any] = {
        "format": "bestaudio/best",
        "outtmpl": str(destino / f"{nome_base}.%(ext)s"),
        "noplaylist": True,
        "quiet": True,
        "no_warnings": True,
    }
    if extra:
        base.update(extra)
    return _opcoes_ytdlp(base, usar_cookies=usar_cookies)


def _converter_para_mp3(origem: Path, destino_mp3: Path) -> bool:
    """Converte áudio bruto para MP3 192k sob semáforo de disco/CPU e baixa prioridade."""
    cmd = [
        "ffmpeg", "-y", "-i", str(origem),
        "-vn", "-codec:a", "libmp3lame", "-b:a", "192k", "-threads", "2",
        str(destino_mp3),
    ]
    with _FFMPEG_LOCK:
        res = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=_PROC_FLAGS)
    return res.returncode == 0 and destino_mp3.is_file() and destino_mp3.stat().st_size > 0


def _montar_tentativas_ytdlp(eh_yt: bool) -> list[tuple[bool, dict[str, Any]]]:
    """Monta sequência resiliente de tentativas: sem cookies, com cookies e player_client."""
    tem_cookies = bool(_opcoes_cookies())
    tentativas: list[tuple[bool, dict[str, Any]]] = [(False, {})]
    if tem_cookies:
        tentativas.append((True, {}))
    if eh_yt:
        yt_args = {"extractor_args": {"youtube": {"player_client": ["mweb", "tv_simply"]}}}
        tentativas.append((tem_cookies, yt_args))
        if tem_cookies:
            tentativas.append((False, yt_args))
    return tentativas


def _baixar_mp3(
    alvo: str,
    pasta: Path,
    nome_fallback: str,
    on_progress: ProgressCallback = None,
    cancel_event: Optional[threading.Event] = None,
) -> Optional[Path]:
    """Baixa alvo (URL ou ytsearch1:) e converte para MP3 com fallbacks de cookies e player_client."""
    pasta.mkdir(parents=True, exist_ok=True)
    tmp_root = _garantir_temp_dir()
    eh_yt = alvo.startswith("ytsearch") or url_utils.eh_youtube(alvo)
    tentativas = _montar_tentativas_ytdlp(eh_yt)

    with tempfile.TemporaryDirectory(dir=tmp_root) as tmp:
        tmp_path = Path(tmp)
        info = None
        ultimo_erro: Optional[Exception] = None

        for idx, (usar_cookies, extra) in enumerate(tentativas):
            if cancel_event and cancel_event.is_set():
                raise DownloadCancelled()
            for antigo in tmp_path.glob("dl.*"):
                antigo.unlink(missing_ok=True)
            opts = _opcoes_mp3_sem_post(tmp_path, "dl", usar_cookies=usar_cookies, extra=extra)
            if on_progress or cancel_event:
                opts["progress_hooks"] = [_criar_progress_hook(on_progress, 0.05, 0.75, cancel_event=cancel_event)]
            try:
                with yt_dlp.YoutubeDL(opts) as ydl:
                    info = ydl.extract_info(alvo, download=True)
                ultimo_erro = None
                break
            except yt_dlp.utils.DownloadError as exc:
                ultimo_erro = exc
                if idx + 1 < len(tentativas) and (_precisa_retry_auth(exc) or "format" in str(exc).lower()):
                    log.info("Tentativa %d falhou (%s); tentando estratégia alternativa...", idx + 1, exc)
                    continue
                raise

        if ultimo_erro:
            raise ultimo_erro
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()

        if info and "entries" in info:
            entradas = [e for e in info["entries"] if e]
            info = entradas[0] if entradas else None

        brutos = [p for p in tmp_path.glob("dl.*") if p.is_file() and p.stat().st_size > 0]
        if not brutos:
            return None

        if on_progress:
            on_progress(0.82, "Convertendo áudio para MP3...")

        mp3_tmp = tmp_path / "saida.mp3"
        if brutos[0].suffix.lower() == ".mp3":
            mp3_tmp = brutos[0]
        elif not _converter_para_mp3(brutos[0], mp3_tmp):
            return None

        nome = sanitizar_texto(nome_fallback or (info or {}).get("title", "")) or "musica"
        final = pasta / f"{nome}.mp3"
        contador = 1
        while final.exists():
            contador += 1
            final = pasta / f"{nome} {contador}.mp3"
        shutil.move(str(mp3_tmp), str(final))
        if on_progress:
            on_progress(1.0, f"Salvo: {final.name}")
        return final


def expandir_playlist(url: str, limite: Optional[int] = None) -> tuple[str, list[str]]:
    """Extrai o título e a lista de URLs de uma playlist sem baixar os arquivos."""
    base: dict[str, Any] = {
        "quiet": True,
        "no_warnings": True,
        "extract_flat": "in_playlist",
        "noplaylist": False,
        "ignoreerrors": True,
    }
    if limite and int(limite) > 0:
        base["playlistend"] = int(limite)

    opts = _opcoes_ytdlp(base, usar_cookies=True)
    with yt_dlp.YoutubeDL(opts) as ydl:
        info = ydl.extract_info(url, download=False) or {}

    titulo = sanitizar_texto(info.get("title") or "") or "Playlist"
    entradas = info.get("entries") or []
    urls: list[str] = []
    vistos: set[str] = set()
    for e in entradas:
        if not isinstance(e, dict):
            continue
        u = e.get("webpage_url") or e.get("url") or ""
        if not u and e.get("id"):
            u = f"https://www.youtube.com/watch?v={e['id']}"
        elif u and not u.startswith("http"):
            u = f"https://www.youtube.com/watch?v={u}"
        if u and u not in vistos:
            vistos.add(u)
            urls.append(u)
        if limite and int(limite) > 0 and len(urls) >= int(limite):
            break
    return titulo, urls


def _escolher_candidatos_youtube(termo: str) -> list[str]:
    """Busca até 3 resultados no YouTube e prioriza músicas com duração compatível (1–10 min)."""
    opts = {
        "quiet": True,
        "no_warnings": True,
        "extract_flat": "in_playlist",
        "noplaylist": True,
        "socket_timeout": 15,
    }
    try:
        with yt_dlp.YoutubeDL(opts) as ydl:
            res = ydl.extract_info(f"ytsearch3:{termo}", download=False) or {}
        entradas = [e for e in (res.get("entries") or []) if e and (e.get("url") or e.get("id"))]
    except Exception as exc:  # noqa: BLE001
        log.debug("Busca ytsearch3 falhou (%s); usando ytsearch1.", exc)
        return [f"ytsearch1:{termo}"]

    if not entradas:
        return [f"ytsearch1:{termo}"]

    termo_low = termo.lower()

    def _score(entry: dict[str, Any]) -> tuple[int, int]:
        dur = entry.get("duration") or 0
        titulo = (entry.get("title") or "").lower()
        penal = 0
        if dur and (dur < 45 or dur > 600):
            penal += 2
        if any(p in titulo and p not in termo_low for p in _PENALIZADOS_YT):
            penal += 3
        return (penal, 0 if 90 <= dur <= 420 else 1)

    entradas.sort(key=_score)
    urls: list[str] = []
    for e in entradas:
        u = e.get("webpage_url") or e.get("url") or ""
        if u and not u.startswith("http"):
            u = f"https://www.youtube.com/watch?v={u}"
        if u and u not in urls:
            urls.append(u)
    return urls or [f"ytsearch1:{termo}"]


def _baixar_mp3_youtube(
    termo: str,
    pasta: Path,
    on_progress: ProgressCallback = None,
    cancel_event: Optional[threading.Event] = None,
) -> Optional[Path]:
    """Tenta baixar a melhor correspondência no YouTube com fallback entre os 3 primeiros resultados."""
    for candidato in _escolher_candidatos_youtube(termo):
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()
        try:
            arq = _baixar_mp3(candidato, pasta, termo, on_progress=on_progress, cancel_event=cancel_event)
            if arq:
                return arq
        except DownloadCancelled:
            raise
        except Exception as exc:  # noqa: BLE001
            log.warning("Falha ao baixar candidato '%s' (%s); tentando próximo...", candidato, exc)
    return None


def _eh_erro_cookie_ou_sessao(exc: Exception) -> bool:
    msg = str(exc).lower()
    return ("could not copy" in msg and "cookie" in msg) or "http error 400" in msg or "http error 401" in msg


def _extrair_info(url: str) -> dict[str, Any]:
    """Extrai metadados via yt-dlp; se não houver vídeo (ex: foto/carrossel), tenta recuperar legenda."""
    base = {"quiet": True, "no_warnings": True, "noplaylist": True}
    opts = _opcoes_ytdlp(base)
    try:
        with yt_dlp.YoutubeDL(opts) as ydl:
            return ydl.extract_info(url, download=False) or {}
    except yt_dlp.utils.DownloadError as exc:
        if _eh_erro_cookie_ou_sessao(exc) and ("cookiesfrombrowser" in opts or "cookiefile" in opts):
            log.warning("Falha com cookies (%s); tentando extração sem cookies...", exc)
            try:
                with yt_dlp.YoutubeDL(_opcoes_ytdlp(base, usar_cookies=False)) as ydl:
                    return ydl.extract_info(url, download=False) or {}
            except yt_dlp.utils.DownloadError as exc2:
                exc = exc2
        msg = str(exc).lower()
        if any(f in msg for f in _NO_VIDEO_FLAGS):
            log.info("Post sem vídeo direto; tentando recuperar legenda/metadados...")
            with yt_dlp.YoutubeDL(_opcoes_ytdlp({**base, "ignore_no_formats_error": True}, usar_cookies=False)) as ydl:
                return ydl.extract_info(url, download=False) or {}
        if any(f in msg for f in _LOGIN_FLAGS) and not _opcoes_cookies():
            log.warning(
                "Plataforma bloqueou ou exigiu login para %s. Faça login na aba Explorar ou configure cookies.txt.",
                url,
            )
        raise


def _iterar_itens(info: dict[str, Any]) -> list[dict[str, Any]]:
    itens = [info] if info else []
    for entrada in (info or {}).get("entries") or []:
        if isinstance(entrada, dict):
            itens.append(entrada)
    return itens


def _extrair_metadados_musica(info: dict[str, Any]) -> tuple[Optional[str], Optional[str], str, str]:
    """Retorna (musica_completa, track_parcial, titulo, descricao) a partir do info e de entries."""
    track_parcial: Optional[str] = None
    titulos: list[str] = []
    descricoes: list[str] = []

    for item in _iterar_itens(info):
        track = item.get("track") or item.get("alt_title")
        artist = item.get("artist") or item.get("creator")
        if not _eh_generico(track) and not _eh_generico(artist):
            return f"{track} - {artist}", None, item.get("title") or "", item.get("description") or ""
        if not _eh_generico(track) and not track_parcial:
            track_parcial = track.strip()
        if item.get("title"):
            titulos.append(item["title"])
        if item.get("description"):
            descricoes.append(item["description"])

    titulo = titulos[0] if titulos else ""
    descricao = "\n".join(dict.fromkeys(descricoes))
    return None, track_parcial, titulo, descricao


def _aguardar_rate_limit_gemini() -> None:
    """Garante intervalo mínimo de 4.5s entre chamadas consecutivas ao Gemini."""
    global _ULTIMA_REQ_GEMINI
    with _GEMINI_LOCK:
        agora = time.monotonic()
        espera = _INTERVALO_GEMINI - (agora - _ULTIMA_REQ_GEMINI)
        if espera > 0:
            time.sleep(espera)
        _ULTIMA_REQ_GEMINI = time.monotonic()


def _limpar_resposta_gemini(bruta: str) -> Optional[str]:
    linhas = [l.strip() for l in (bruta or "").splitlines() if l.strip()]
    if not linhas:
        return None
    texto = linhas[-1].strip().strip('"\'`')
    texto = re.sub(r"^(?:m[uú]sica|song|track|silent thoughts)\s*:\s*", "", texto, flags=re.IGNORECASE).strip()
    texto = re.sub(r"^silent thoughts\b[:\-\s]*", "", texto, flags=re.IGNORECASE).strip()
    if not texto or "DESCONHECIDO" in texto.upper() or len(texto) > 80:
        return None
    return texto


def _via_gemini(titulo: str, descricao: str, pista_track: Optional[str] = None) -> Optional[str]:
    chave = os.getenv("GEMINI_API_KEY")
    if not chave or not (titulo or descricao or pista_track or "").strip():
        return None
    try:
        from google import genai
        from google.genai import types
    except Exception as exc:  # noqa: BLE001
        log.warning("Biblioteca google-genai indisponível: %s", exc)
        return None

    client = genai.Client(api_key=chave)
    extra_track = f"\nFaixa parcial nos metadados: {pista_track}" if pista_track else ""
    prompt = (
        "Analise o título e a legenda abaixo de um post/vídeo. Se houver indicação clara do nome da música, "
        "artista ou trecho reconhecível de letra de música, responda APENAS no formato 'Nome da Musica - Artista'. "
        "Se a legenda for apenas texto pessoal/genérico sem pista confiável da música, responda exatamente "
        "'DESCONHECIDO'. Responda somente com o termo, sem explicações.\n\n"
        f"Título: {titulo}\nLegenda: {descricao}{extra_track}"
    )
    cfg = types.GenerateContentConfig(
        thinking_config=types.ThinkingConfig(thinking_budget=0),
        temperature=0.1,
    )

    texto_relevante = len((descricao or "").strip()) > 20
    for idx, modelo in enumerate(MODELOS_GEMINI):
        try:
            _aguardar_rate_limit_gemini()
            resp = client.models.generate_content(model=modelo, contents=prompt, config=cfg)
            termo = _limpar_resposta_gemini(resp.text or "")
            if termo:
                log.info("[IA: %s] Música identificada: %s", modelo, termo)
                return termo
            log.info("[IA: %s] Retornou DESCONHECIDO.", modelo)
            if idx == 0 and not texto_relevante:
                return None
        except Exception as exc:  # noqa: BLE001
            log.warning("[IA: %s] Falha (%s); tentando próximo modelo...", modelo, exc)
    return None


def _via_heuristica_legenda(titulo: str, descricao: str) -> Optional[str]:
    """Último recurso: só aceita linha da legenda/título que já pareça 'Música - Artista'."""
    texto = f"{titulo or ''}\n{descricao or ''}"
    texto = re.sub(r"https?://\S+", " ", texto)
    texto = re.sub(r"[#@][\w\.\-]+", " ", texto)
    texto = re.sub(
        r"^(?:video|reel|post|photo|foto)\s+by\s+\S+.*$",
        " ",
        texto,
        flags=re.IGNORECASE | re.MULTILINE,
    )
    for linha in texto.splitlines():
        if " - " not in linha or any(p in linha for p in (". ", "! ", "? ")):
            continue
        limpa = sanitizar_texto(linha)
        if 6 <= len(limpa) <= 75:
            log.info("[Fallback: Legenda] Termo extraído: %s", limpa)
            return limpa
    return None


def _obter_duracao_audio(caminho: Path, duracao_info: Optional[float] = None) -> float:
    """Obtém duração em segundos via ffprobe, usando duracao_info como fallback."""
    cmd = [
        "ffprobe", "-v", "error",
        "-show_entries", "format=duration",
        "-of", "default=noprint_wrappers=1:nokey=1",
        str(caminho),
    ]
    try:
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=10, creationflags=_PROC_FLAGS)
        if res.returncode == 0 and res.stdout.strip():
            return float(res.stdout.strip())
    except Exception:  # noqa: BLE001
        pass
    return float(duracao_info or 0.0)


def _detectar_encoder_h264() -> str:
    """Detecta e memoriza o primeiro encoder H.264 por GPU funcional, com fallback para libx264."""
    global _ENCODER_H264_CACHE
    with _ENCODER_LOCK:
        if _ENCODER_H264_CACHE is not None:
            return _ENCODER_H264_CACHE
        for enc in _ENCODERS_H264_GPU:
            cmd = [
                "ffmpeg", "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=c=black:s=320x240:d=0.1",
                "-frames:v", "1", "-c:v", enc, "-f", "null", "-",
            ]
            try:
                res = subprocess.run(
                    cmd,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=8,
                    creationflags=_PROC_FLAGS,
                )
                if res.returncode == 0:
                    _ENCODER_H264_CACHE = enc
                    log.info("Encoder H.264 selecionado: %s", enc)
                    return enc
            except Exception:
                continue
        _ENCODER_H264_CACHE = "libx264"
        log.info("Encoder H.264 selecionado: libx264 (fallback CPU)")
        return _ENCODER_H264_CACHE


def _args_encoder_h264(encoder: str) -> list[str]:
    """Retorna argumentos de vídeo otimizados para o encoder H.264 escolhido."""
    presets: dict[str, list[str]] = {
        "h264_amf": ["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "23", "-qp_p", "23", "-pix_fmt", "yuv420p"],
        "h264_nvenc": ["-c:v", "h264_nvenc", "-preset", "p1", "-cq", "23", "-pix_fmt", "yuv420p"],
        "h264_qsv": ["-c:v", "h264_qsv", "-preset", "veryfast", "-global_quality", "23", "-pix_fmt", "yuv420p"],
        "h264_mf": ["-c:v", "h264_mf", "-pix_fmt", "yuv420p"],
    }
    return presets.get(
        encoder,
        ["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p"],
    )


def _inspecionar_codecs(caminho: Path) -> tuple[str, str, int]:
    """Inspeciona codecs e altura via ffprobe. Retorna (vcodec, acodec, height)."""
    cmd = [
        "ffprobe", "-v", "error",
        "-show_entries", "stream=codec_type,codec_name,height",
        "-of", "json",
        str(caminho),
    ]
    try:
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=10, creationflags=_PROC_FLAGS)
        if res.returncode != 0 or not res.stdout.strip():
            return "", "", 0
        data = json.loads(res.stdout)
        vcodec, acodec, height = "", "", 0
        for s in data.get("streams") or []:
            ctype = s.get("codec_type")
            if ctype == "video" and not vcodec:
                vcodec = (s.get("codec_name") or "").lower()
                height = int(s.get("height") or 0)
            elif ctype == "audio" and not acodec:
                acodec = (s.get("codec_name") or "").lower()
        return vcodec, acodec, height
    except Exception:
        return "", "", 0


def _calcular_janelas(duracao: float) -> list[tuple[int, int]]:
    """Define até 4 janelas de ~12s (início, pós-intro, meio e terço final) para maximizar acerto do Shazam."""
    if duracao <= 0:
        return [(0, 12)]
    if duracao <= 14:
        return [(0, max(2, int(duracao)))]

    max_inicio = max(0, int(duracao) - 12)
    candidatos = [
        0,
        min(12, max_inicio),
        min(max(0, int(duracao * 0.45) - 6), max_inicio),
        min(max(0, int(duracao * 0.75) - 6), max_inicio),
    ]
    inicios: list[int] = []
    for c in candidatos:
        if all(abs(c - existente) >= 4 for existente in inicios):
            inicios.append(c)
    return [(s, 12) for s in inicios]


def _baixar_audio_para_shazam(url: str, info: Optional[dict[str, Any]], tmp_path: Path) -> Optional[Path]:
    """Baixa o áudio completo uma única vez (reaproveitando info já extraído quando possível)."""
    base = {
        "format": "bestaudio/best",
        "outtmpl": str(tmp_path / "audio.%(ext)s"),
        "quiet": True,
        "no_warnings": True,
        "noplaylist": True,
    }

    def _executar(opts: dict[str, Any]) -> None:
        with yt_dlp.YoutubeDL(opts) as ydl:
            alvo_info = None
            for item in _iterar_itens(info or {}):
                if item.get("formats") or item.get("url"):
                    alvo_info = item
                    break
            if alvo_info:
                try:
                    ydl.process_ie_result(alvo_info, download=True)
                except Exception as exc:  # noqa: BLE001
                    log.debug("process_ie_result falhou (%s); tentando download direto.", exc)
                    ydl.download([url])
            else:
                ydl.download([url])

    opts = _opcoes_ytdlp(base)
    try:
        _executar(opts)
    except yt_dlp.utils.DownloadError as exc:
        if _eh_erro_cookie_ou_sessao(exc) and ("cookiesfrombrowser" in opts or "cookiefile" in opts):
            _executar(_opcoes_ytdlp(base, usar_cookies=False))
        else:
            raise

    arquivos = [p for p in tmp_path.glob("audio.*") if p.is_file() and p.stat().st_size > 0]
    return arquivos[0] if arquivos else None


async def _reconhecer_janelas(wavs: list[Path]) -> Optional[str]:
    """Consulta o Shazam para cada trecho WAV até encontrar uma correspondência."""
    from shazamio import Shazam

    shazam = Shazam()
    for idx, wav in enumerate(wavs):
        for tentativa in range(2):
            try:
                resultado = await shazam.recognize(str(wav))
                track = (resultado or {}).get("track") or {}
                titulo, artista = track.get("title"), track.get("subtitle")
                if titulo:
                    return f"{titulo} - {artista}" if artista else titulo
                break
            except Exception as exc:  # noqa: BLE001
                log.debug("Shazam janela %d tentativa %d falhou: %s", idx + 1, tentativa + 1, exc)
                if tentativa == 0:
                    await asyncio.sleep(1.0)
    return None


def _via_shazam(url: str, info: Optional[dict[str, Any]] = None) -> Optional[str]:
    """Identificação acústica multi-trecho: baixa o áudio uma vez e testa até 4 janelas no Shazam."""
    try:
        with tempfile.TemporaryDirectory(dir=_garantir_temp_dir()) as tmp:
            tmp_path = Path(tmp)
            audio = _baixar_audio_para_shazam(url, info, tmp_path)
            if not audio:
                return None

            duracao = _obter_duracao_audio(audio, (info or {}).get("duration"))
            janelas = _calcular_janelas(duracao)
            wavs: list[Path] = []
            for idx, (inicio, comp) in enumerate(janelas):
                wav = tmp_path / f"trecho_{idx}.wav"
                cmd = [
                    "ffmpeg", "-y", "-ss", str(inicio), "-t", str(comp),
                    "-i", str(audio), "-vn",
                    "-acodec", "pcm_s16le", "-ar", "44100", "-ac", "2", "-threads", "2",
                    str(wav),
                ]
                with _FFMPEG_LOCK:
                    res = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=_PROC_FLAGS)
                if res.returncode == 0 and wav.is_file() and wav.stat().st_size > 1024:
                    wavs.append(wav)

            if not wavs:
                return None
            return asyncio.run(_reconhecer_janelas(wavs))
    except Exception as exc:  # noqa: BLE001
        log.warning("Shazam falhou: %s", exc)
        return None


def identificar_musica_instagram(url: str) -> Optional[str]:
    info: dict[str, Any] = {}
    try:
        info = _extrair_info(url)
    except Exception as exc:  # noqa: BLE001
        log.warning("Não foi possível extrair metadados: %s", exc)

    musica_meta, track_parcial, titulo, descricao = _extrair_metadados_musica(info)
    if musica_meta:
        log.info("[Metadados] Música encontrada: %s", musica_meta)
        return musica_meta

    termo = _via_gemini(titulo, descricao, track_parcial)
    if termo:
        return termo

    log.info("Tentando identificação acústica (Shazam multi-trecho)...")
    termo = _via_shazam(url, info)
    if termo:
        log.info("[Fallback: Shazam] Música identificada: %s", termo)
        return termo

    if track_parcial:
        log.info("[Metadados parciais] Usando nome da faixa: %s", track_parcial)
        return track_parcial

    return _via_heuristica_legenda(titulo, descricao)


def _baixar_mp4_universal(
    url: str,
    pasta: Path,
    on_progress: ProgressCallback = None,
    cancel_event: Optional[threading.Event] = None,
) -> Optional[Path]:
    """Baixa o vídeo disponível e faz Smart Remux (ou conversão H.264/AAC) sem travar o disco."""
    pasta.mkdir(parents=True, exist_ok=True)
    eh_yt = url_utils.eh_youtube(url)
    tentativas = _montar_tentativas_ytdlp(eh_yt)

    with tempfile.TemporaryDirectory(dir=_garantir_temp_dir()) as tmp:
        tmp_path = Path(tmp)
        base: dict[str, Any] = {
            "format": (
                "bestvideo[height<=720][vcodec^=avc1]+bestaudio[acodec^=mp4a]"
                "/bestvideo[height<=720][vcodec^=avc1]+bestaudio"
                "/best[height<=720][vcodec^=avc1]"
                "/bestvideo[height<=720]+bestaudio"
                "/best[height<=720]/bestvideo+bestaudio/best"
            ),
            "outtmpl": str(tmp_path / "raw.%(ext)s"),
            "noplaylist": True,
            "quiet": True,
            "no_warnings": True,
            "merge_output_format": "mp4",
        }
        if on_progress or cancel_event:
            base["progress_hooks"] = [_criar_progress_hook(on_progress, 0.05, 0.70, cancel_event=cancel_event)]

        info = None
        ultimo_erro: Optional[Exception] = None
        for idx, (usar_cookies, extra) in enumerate(tentativas):
            if cancel_event and cancel_event.is_set():
                raise DownloadCancelled()
            for antigo in tmp_path.glob("raw.*"):
                antigo.unlink(missing_ok=True)
            opts = _opcoes_ytdlp({**base, **extra}, usar_cookies=usar_cookies)
            try:
                with yt_dlp.YoutubeDL(opts) as ydl:
                    info = ydl.extract_info(url, download=True)
                ultimo_erro = None
                break
            except yt_dlp.utils.DownloadError as exc:
                ultimo_erro = exc
                if idx + 1 < len(tentativas) and (_precisa_retry_auth(exc) or "format" in str(exc).lower()):
                    log.info("Tentativa MP4 %d falhou (%s); tentando estratégia alternativa...", idx + 1, exc)
                    continue
                raise

        if ultimo_erro:
            raise ultimo_erro
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()

        if info and "entries" in info:
            entradas = [e for e in info["entries"] if e]
            info = entradas[0] if entradas else None

        arquivos = [
            p for p in tmp_path.glob("raw.*")
            if p.is_file() and p.stat().st_size > 0 and p.suffix not in {".part", ".ytdl"}
        ]
        if not arquivos:
            return None

        bruto = arquivos[0]
        nome = sanitizar_texto((info or {}).get("title", "")) or "video"
        final = pasta / f"{nome}.mp4"
        contador = 1
        while final.exists():
            contador += 1
            final = pasta / f"{nome} {contador}.mp4"

        convertido = tmp_path / "universal.mp4"
        vcodec, acodec, height = _inspecionar_codecs(bruto)
        if bruto.suffix.lower() == ".mp4" and vcodec == "h264" and acodec == "aac" and 0 < height <= 1080:
            # Tier 1: já é MP4 H.264/AAC <= 1080p — zero cópia extra no SSD e zero CPU
            shutil.move(str(bruto), str(final))
            if on_progress:
                on_progress(1.0, f"Salvo: {final.name}")
            return final

        if vcodec == "h264" and 0 < height <= 1080:
            # Tier 2: vídeo H.264 <= 1080p intacto; converte apenas áudio para AAC em passe único
            if on_progress:
                on_progress(0.82, "Otimizando MP4 (cópia de vídeo + áudio AAC)...")
            cmd = [
                "ffmpeg", "-y", "-i", str(bruto),
                "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-ar", "44100", "-ac", "2",
                "-threads", "2",
                str(convertido),
            ]
        else:
            # Tier 3: transcodificação de vídeo via GPU (ou fallback libx264) em passe único
            encoder = _detectar_encoder_h264()
            if on_progress:
                on_progress(0.80, f"Convertendo vídeo para MP4 universal ({encoder})...")
            cmd = [
                "ffmpeg", "-y", "-i", str(bruto),
                *_args_encoder_h264(encoder),
                "-vf", "scale='min(1280,iw)':-2",
                "-c:a", "aac", "-b:a", "192k", "-ar", "44100", "-ac", "2",
                "-threads", "2",
                str(convertido),
            ]

        with _FFMPEG_LOCK:
            res = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, creationflags=_PROC_FLAGS)

        if res.returncode != 0 or not convertido.is_file() or convertido.stat().st_size == 0:
            log.warning("Conversão universal falhou, tentando copiar vídeo original.")
            destino_bruto = final
            if bruto.suffix.lower() != ".mp4":
                ext = bruto.suffix or ".mp4"
                destino_bruto = pasta / f"{nome}{ext}"
                c = 1
                while destino_bruto.exists():
                    c += 1
                    destino_bruto = pasta / f"{nome} {c}{ext}"
            shutil.move(str(bruto), str(destino_bruto))
            if on_progress:
                on_progress(1.0, f"Salvo: {destino_bruto.name}")
            return destino_bruto

        shutil.move(str(convertido), str(final))
        if on_progress:
            on_progress(1.0, f"Salvo: {final.name}")
        return final


def processar_link(
    url: str,
    pasta: str,
    cliente: str = "Cliente",
    formato: str = "MP3",
    fallback_direct_audio: bool = True,
    on_progress: ProgressCallback = None,
    cancel_event: Optional[threading.Event] = None,
) -> Optional[Path]:
    """Processa um link (YouTube, Instagram, Facebook, TikTok, etc.) e salva em MP3 ou MP4."""
    destino = Path(pasta)
    formato = (formato or "MP3").upper()
    try:
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()
        if on_progress:
            on_progress(0.02, "Preparando link...")
        url_resolvida = url_utils.resolver_redirecionamento(url)
        if cancel_event and cancel_event.is_set():
            raise DownloadCancelled()

        if formato == "MP4":
            log.info("[%s] Baixando e convertendo MP4 universal: %s", cliente, url_resolvida)
            arquivo = _baixar_mp4_universal(url_resolvida, destino, on_progress=on_progress, cancel_event=cancel_event)
        elif url_utils.eh_youtube(url_resolvida):
            log.info("[%s] Baixando áudio do YouTube: %s", cliente, url_resolvida)
            arquivo = _baixar_mp3(url_resolvida, destino, "", on_progress=on_progress, cancel_event=cancel_event)
        else:
            log.info("[%s] Analisando vídeo/reel: %s", cliente, url_resolvida)
            if on_progress:
                on_progress(0.10, "Identificando música...")
            termo = identificar_musica_instagram(url_resolvida)
            if cancel_event and cancel_event.is_set():
                raise DownloadCancelled()
            if termo:
                log.info("[%s] Buscando no YouTube: %s", cliente, termo)
                if on_progress:
                    on_progress(0.35, f"Identificada: {termo}")
                arquivo = _baixar_mp3_youtube(termo, destino, on_progress=on_progress, cancel_event=cancel_event)
            elif fallback_direct_audio:
                log.info("[%s] Música não identificada; extraindo áudio direto do vídeo...", cliente)
                if on_progress:
                    on_progress(0.35, "Extraindo áudio direto do vídeo...")
                arquivo = _baixar_mp3(url_resolvida, destino, "", on_progress=on_progress, cancel_event=cancel_event)
            else:
                log.warning("[%s] Música não identificada para %s", cliente, url_resolvida)
                return None

        if arquivo:
            log.info("[%s] Download concluído: %s", cliente, arquivo.name)
        else:
            log.warning("[%s] Nenhum arquivo gerado para %s", cliente, url_resolvida)
        return arquivo
    except DownloadCancelled:
        log.info("[%s] Download cancelado pelo usuário: %s", cliente, url)
        raise
    except Exception as exc:  # noqa: BLE001
        amigavel = traduzir_erro(exc)
        log.error("[%s] Erro no download de %s: %s", cliente, url, amigavel)
        return None
