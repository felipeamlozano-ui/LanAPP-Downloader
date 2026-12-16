"""Fila assíncrona ordenada com pausa, cancelamento, exclusão e priorização."""
import logging
import threading
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Optional

import downloader


@dataclass
class DownloadItem:
    id: str
    url: str
    pasta: str
    cliente: str
    formato: str
    origem: str = "manual"  # "manual" | "clipboard" | "browser"
    status: str = "NA FILA"  # "NA FILA" | "PAUSADO" | "BAIXANDO" | "CONCLUÍDO" | "ERRO" | "CANCELADO"
    progresso: float = 0.0
    mensagem: str = "Aguardando na fila..."
    arquivo_final: Optional[Path] = None
    paused: bool = False
    cancel_event: threading.Event = field(default_factory=threading.Event, repr=False)
    extra_lock: threading.Lock = field(default_factory=threading.Lock, repr=False)


class _ItemLogCapture(logging.Handler):
    """Captura o último erro/aviso emitido na thread do worker para exibir no card."""

    def __init__(self, thread_id: int):
        super().__init__(logging.WARNING)
        self.thread_id = thread_id
        self.ultima_msg = ""

    def emit(self, record: logging.LogRecord) -> None:
        if record.thread == self.thread_id:
            self.ultima_msg = record.getMessage()


class DownloadQueue:
    def __init__(
        self,
        max_workers: int = 2,
        fallback_direct_audio: bool = True,
        on_added: Optional[Callable[[DownloadItem], None]] = None,
        on_update: Optional[Callable[[DownloadItem], None]] = None,
        on_done: Optional[Callable[[DownloadItem], None]] = None,
        on_removed: Optional[Callable[[str], None]] = None,
        on_order_changed: Optional[Callable[[list[str]], None]] = None,
    ):
        self._max_workers = max(1, min(3, int(max_workers)))
        self.fallback_direct_audio = fallback_direct_audio
        self.on_added = on_added
        self.on_update = on_update
        self.on_done = on_done
        self.on_removed = on_removed
        self.on_order_changed = on_order_changed

        self._cond = threading.Condition()
        self._items: dict[str, DownloadItem] = {}
        self._history_order: list[str] = []  # itens não pendentes (ativos ou finalizados)
        self._pending: list[str] = []  # fila ordenada de IDs aguardando execução
        self._paused_global = False
        self._shutdown = False
        self._active_workers = 0
        self._workers: list[threading.Thread] = []

        for idx in range(self._max_workers):
            self._spawn_worker(idx)

    def _spawn_worker(self, idx: int) -> None:
        t = threading.Thread(target=self._worker_loop, daemon=True, name=f"dl-worker-{idx}")
        self._workers.append(t)
        t.start()

    def set_max_workers(self, n: int) -> None:
        n = max(1, min(3, int(n)))
        with self._cond:
            old = self._max_workers
            self._max_workers = n
            if n > old and not self._shutdown:
                for idx in range(old, n):
                    self._spawn_worker(idx)
            self._cond.notify_all()

    def set_fallback_direct_audio(self, enabled: bool) -> None:
        self.fallback_direct_audio = bool(enabled)

    def is_paused(self) -> bool:
        with self._cond:
            return self._paused_global

    def pause_queue(self) -> None:
        with self._cond:
            self._paused_global = True
            self._cond.notify_all()

    def resume_queue(self) -> None:
        with self._cond:
            self._paused_global = False
            self._cond.notify_all()

    def get_item(self, item_id: str) -> Optional[DownloadItem]:
        with self._cond:
            return self._items.get(item_id)

    def get_ordered_ids(self) -> list[str]:
        with self._cond:
            ativos = [iid for iid in self._history_order if iid in self._items and self._items[iid].status == "BAIXANDO"]
            pendentes = [iid for iid in self._pending if iid in self._items]
            restantes = [
                iid for iid in reversed(self._history_order)
                if iid in self._items and iid not in ativos and iid not in pendentes
            ]
            return ativos + pendentes + restantes

    def get_ordered_items(self) -> list[DownloadItem]:
        with self._cond:
            ativos = [self._items[iid] for iid in self._history_order if iid in self._items and self._items[iid].status == "BAIXANDO"]
            pendentes = [self._items[iid] for iid in self._pending if iid in self._items]
            restantes = [
                self._items[iid] for iid in reversed(self._history_order)
                if iid in self._items and self._items[iid].status != "BAIXANDO" and iid not in self._pending
            ]
            return ativos + pendentes + restantes

    def count_active(self) -> int:
        with self._cond:
            return sum(
                1 for it in self._items.values()
                if it.status in ("NA FILA", "BAIXANDO", "PAUSADO")
            )

    def enqueue(
        self,
        url: str,
        pasta: str,
        cliente: str,
        formato: str,
        origem: str = "manual",
    ) -> DownloadItem:
        item = DownloadItem(
            id=uuid.uuid4().hex[:10],
            url=url,
            pasta=pasta,
            cliente=cliente,
            formato=(formato or "MP3").upper(),
            origem=origem,
            mensagem=f"Na fila • {(formato or 'MP3').upper()}",
        )
        with self._cond:
            self._items[item.id] = item
            self._pending.append(item.id)
            self._cond.notify_all()
        if self.on_added:
            self.on_added(item)
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())
        return item

    def pause_item(self, item_id: str) -> bool:
        with self._cond:
            item = self._items.get(item_id)
            if not item or item.status != "NA FILA":
                return False
            item.paused = True
            item.status = "PAUSADO"
            item.mensagem = "Pausado na fila"
            self._cond.notify_all()
        if self.on_update:
            self.on_update(item)
        return True

    def resume_item(self, item_id: str) -> bool:
        with self._cond:
            item = self._items.get(item_id)
            if not item or item.status != "PAUSADO":
                return False
            item.paused = False
            item.status = "NA FILA"
            item.mensagem = f"Na fila • {item.formato}"
            if item_id not in self._pending:
                self._pending.append(item_id)
            self._cond.notify_all()
        if self.on_update:
            self.on_update(item)
        return True

    def cancel_item(self, item_id: str) -> bool:
        with self._cond:
            item = self._items.get(item_id)
            if not item:
                return False
            if item.status in ("CONCLUÍDO", "CANCELADO"):
                return False
            item.cancel_event.set()
            if item_id in self._pending:
                self._pending.remove(item_id)
                if item_id not in self._history_order:
                    self._history_order.append(item_id)
                item.status = "CANCELADO"
                item.progresso = 0.0
                item.mensagem = "Cancelado pelo usuário"
                notificar = True
            else:
                item.mensagem = "Cancelando..."
                notificar = True
            self._cond.notify_all()
        if notificar and self.on_update:
            self.on_update(item)
        return True

    def delete_item(self, item_id: str) -> bool:
        with self._cond:
            item = self._items.get(item_id)
            if not item:
                return False
            item.cancel_event.set()
            if item_id in self._pending:
                self._pending.remove(item_id)
            if item_id in self._history_order:
                self._history_order.remove(item_id)
            self._items.pop(item_id, None)
            self._cond.notify_all()
        if self.on_removed:
            self.on_removed(item_id)
        return True

    def move_top(self, item_id: str) -> bool:
        with self._cond:
            if item_id not in self._pending:
                return False
            self._pending.remove(item_id)
            self._pending.insert(0, item_id)
            self._cond.notify_all()
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())
        return True

    def move_up(self, item_id: str) -> bool:
        with self._cond:
            if item_id not in self._pending:
                return False
            idx = self._pending.index(item_id)
            if idx == 0:
                return False
            self._pending[idx - 1], self._pending[idx] = self._pending[idx], self._pending[idx - 1]
            self._cond.notify_all()
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())
        return True

    def retry(self, item_id: str) -> Optional[DownloadItem]:
        with self._cond:
            item = self._items.get(item_id)
            if not item or item.status in ("NA FILA", "BAIXANDO") or self._shutdown:
                return None
            item.cancel_event.clear()
            item.paused = False
            item.status = "NA FILA"
            item.progresso = 0.0
            item.mensagem = f"Na fila (nova tentativa) • {item.formato}"
            item.arquivo_final = None
            if item_id in self._history_order:
                self._history_order.remove(item_id)
            if item_id not in self._pending:
                self._pending.append(item_id)
            self._cond.notify_all()
        if self.on_update:
            self.on_update(item)
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())
        return item

    def clear_completed(self) -> list[str]:
        removidos: list[str] = []
        with self._cond:
            for iid, it in list(self._items.items()):
                if it.status in ("CONCLUÍDO", "CANCELADO"):
                    self._items.pop(iid, None)
                    if iid in self._history_order:
                        self._history_order.remove(iid)
                    removidos.append(iid)
        for iid in removidos:
            if self.on_removed:
                self.on_removed(iid)
        return removidos

    def _worker_loop(self) -> None:
        while True:
            item_id: Optional[str] = None
            with self._cond:
                while not self._shutdown:
                    if not self._paused_global and self._active_workers < self._max_workers:
                        candidato = next(
                            (
                                iid for iid in self._pending
                                if iid in self._items
                                and not self._items[iid].paused
                                and not self._items[iid].cancel_event.is_set()
                            ),
                            None,
                        )
                        if candidato:
                            self._pending.remove(candidato)
                            if candidato not in self._history_order:
                                self._history_order.append(candidato)
                            self._active_workers += 1
                            item_id = candidato
                            break
                    self._cond.wait(timeout=0.5)

                if self._shutdown and not item_id:
                    return

            if item_id:
                try:
                    self._processar(item_id)
                finally:
                    with self._cond:
                        self._active_workers = max(0, self._active_workers - 1)
                        self._cond.notify_all()

    def _processar(self, item_id: str) -> None:
        item = self.get_item(item_id)
        if not item:
            return
        if item.cancel_event.is_set():
            with item.extra_lock:
                item.status = "CANCELADO"
                item.progresso = 0.0
                item.mensagem = "Cancelado pelo usuário"
            if self.on_update:
                self.on_update(item)
            return

        with item.extra_lock:
            item.status = "BAIXANDO"
            item.progresso = 0.02
            item.mensagem = "Iniciando..."
        if self.on_update:
            self.on_update(item)
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())

        def on_progress(pct: float, msg: str) -> None:
            with item.extra_lock:
                item.progresso = max(0.0, min(1.0, float(pct)))
                item.mensagem = msg
            if self.on_update:
                self.on_update(item)

        tid = threading.get_ident()
        cap = _ItemLogCapture(tid)
        dl_log = logging.getLogger("downloader")
        dl_log.setLevel(logging.INFO)
        dl_log.addHandler(cap)

        arquivo: Optional[Path] = None
        cancelado = False
        try:
            arquivo = downloader.processar_link(
                item.url,
                item.pasta,
                item.cliente,
                item.formato,
                fallback_direct_audio=self.fallback_direct_audio,
                on_progress=on_progress,
                cancel_event=item.cancel_event,
            )
        except downloader.DownloadCancelled:
            cancelado = True
        finally:
            dl_log.removeHandler(cap)

        # Item pode ter sido excluído durante o download
        if not self.get_item(item_id):
            return

        with item.extra_lock:
            if cancelado or item.cancel_event.is_set():
                item.status = "CANCELADO"
                item.progresso = 0.0
                item.mensagem = "Cancelado pelo usuário"
            elif arquivo and arquivo.exists():
                item.status = "CONCLUÍDO"
                item.progresso = 1.0
                item.arquivo_final = arquivo
                item.mensagem = f"Salvo: {arquivo.name}"
            else:
                item.status = "ERRO"
                item.progresso = 0.0
                item.mensagem = cap.ultima_msg or "Falha ao processar link"

        if self.on_update:
            self.on_update(item)
        if self.on_order_changed:
            self.on_order_changed(self.get_ordered_ids())
        if self.on_done and item.status in ("CONCLUÍDO", "ERRO"):
            self.on_done(item)

    def shutdown(self, wait: bool = False) -> None:
        with self._cond:
            self._shutdown = True
            for it in self._items.values():
                if it.status == "BAIXANDO":
                    it.cancel_event.set()
            self._cond.notify_all()
            workers = list(self._workers)
        if wait:
            for t in workers:
                t.join(timeout=3.0)
