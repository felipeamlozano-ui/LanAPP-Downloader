"""Servidor Webhook somente leitura para a WhatsApp Cloud API (Meta).

Nunca envia mensagens: apenas recebe eventos e baixa as músicas em segundo plano.
"""
import asyncio
import logging
import os
import re
import sqlite3
import threading
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any, Dict, List, Optional

import uvicorn
from dotenv import load_dotenv
from fastapi import FastAPI, Query, Request
from fastapi.responses import JSONResponse, PlainTextResponse

load_dotenv()

import downloader  # noqa: E402  (precisa vir após load_dotenv)

logging.basicConfig(
    level=logging.INFO,
    format="%(asctime)s [%(levelname)s] %(message)s",
    datefmt="%H:%M:%S",
)
log = logging.getLogger("webhook")

OUTPUT_DIR = Path(os.getenv("OUTPUT_DIR", "./clientes"))
DB_PATH = Path(__file__).parent / "processados.db"

INSTAGRAM_RE = re.compile(
    r"https?://(?:www\.)?(?:instagram\.com/(?:reels?|p|tv)/[\w\-]+|instagr\.am/[\w\-/]+)[^\s]*",
    re.IGNORECASE,
)
YOUTUBE_RE = re.compile(
    r"https?://(?:(?:www\.|m\.|music\.)?youtube\.com/[^\s]+|youtu\.be/[^\s]+)",
    re.IGNORECASE,
)

# ---------------- Deduplicação (SQLite) ----------------
_db_lock = threading.Lock()


def _init_db() -> None:
    with _db_lock, sqlite3.connect(DB_PATH) as con:
        con.execute("CREATE TABLE IF NOT EXISTS processados (id TEXT PRIMARY KEY)")


def ja_processado(message_id: str) -> bool:
    """Registra o id; retorna True se já existia."""
    with _db_lock, sqlite3.connect(DB_PATH) as con:
        cur = con.execute("INSERT OR IGNORE INTO processados (id) VALUES (?)", (message_id,))
        return cur.rowcount == 0


# ---------------- Fila em segundo plano ----------------
fila: "asyncio.Queue[Dict[str, Any]]" = asyncio.Queue()


async def worker() -> None:
    while True:
        tarefa = await fila.get()
        try:
            await asyncio.to_thread(
                downloader.processar_link,
                tarefa["url"],
                tarefa["pasta"],
                tarefa["cliente"],
            )
        except Exception as exc:  # noqa: BLE001
            log.error("Falha ao processar %s: %s", tarefa["url"], exc)
        finally:
            fila.task_done()


@asynccontextmanager
async def lifespan(app: FastAPI):
    _init_db()
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    task = asyncio.create_task(worker())
    log.info("Servidor pronto. Aguardando mensagens do WhatsApp...")
    yield
    task.cancel()


app = FastAPI(title="Webhook Músicas WhatsApp (somente leitura)", lifespan=lifespan)


def sanitizar_nome_pasta(nome: str) -> str:
    nome = downloader.sanitizar_texto(nome) or "Cliente"
    return nome.strip()


def extrair_links(texto: str) -> List[str]:
    links: List[str] = []
    for regex in (INSTAGRAM_RE, YOUTUBE_RE):
        for m in regex.findall(texto or ""):
            m = m.rstrip(".,;:!?)>]\"'")
            if m not in links:
                links.append(m)
    return links


@app.get("/webhook")
async def verificar(
    hub_mode: Optional[str] = Query(None, alias="hub.mode"),
    hub_verify_token: Optional[str] = Query(None, alias="hub.verify_token"),
    hub_challenge: Optional[str] = Query(None, alias="hub.challenge"),
):
    token = os.getenv("VERIFY_TOKEN")
    if hub_mode == "subscribe" and token and hub_verify_token == token and hub_challenge:
        log.info("Webhook verificado com sucesso pela Meta.")
        try:
            return int(hub_challenge)
        except ValueError:
            return PlainTextResponse(hub_challenge, status_code=200)
    log.warning("Falha na verificação do webhook (token inválido).")
    return PlainTextResponse("Forbidden", status_code=403)


@app.post("/webhook")
async def receber(request: Request):
    try:
        payload = await request.json()
    except Exception:  # noqa: BLE001
        return JSONResponse({"status": "ignorado"}, status_code=200)

    try:
        for entry in payload.get("entry", []) or []:
            for change in entry.get("changes", []) or []:
                value = change.get("value", {}) or {}
                mensagens = value.get("messages") or []
                contatos = value.get("contacts") or []
                if not mensagens:
                    continue  # status de entrega etc.

                nome = "Cliente"
                if contatos:
                    nome = (contatos[0].get("profile") or {}).get("name") or "Cliente"

                for msg in mensagens:
                    msg_id = msg.get("id")
                    if not msg_id:
                        continue
                    if ja_processado(msg_id):
                        log.info("Mensagem duplicada ignorada: %s", msg_id)
                        continue
                    if msg.get("type") != "text":
                        continue
                    wa_id = msg.get("from") or (contatos[0].get("wa_id") if contatos else "desconhecido")
                    corpo = (msg.get("text") or {}).get("body", "")

                    pasta = OUTPUT_DIR / f"{sanitizar_nome_pasta(nome)} - {wa_id}"
                    pasta.mkdir(parents=True, exist_ok=True)
                    log.info("Cliente identificado: %s (%s)", nome, wa_id)

                    for link in extrair_links(corpo):
                        log.info("Link detectado: %s", link)
                        await fila.put({"url": link, "pasta": str(pasta), "cliente": nome})
    except Exception as exc:  # noqa: BLE001
        log.error("Erro ao interpretar payload: %s", exc)

    return JSONResponse({"status": "ok"}, status_code=200)


if __name__ == "__main__":
    uvicorn.run("main:app", host="0.0.0.0", port=8000)
