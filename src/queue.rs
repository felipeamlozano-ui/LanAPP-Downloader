use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, Mutex, Notify, Semaphore};
use uuid::Uuid;

use crate::config::EnvConfig;
use crate::downloader::{self, CookieSource, DownloadError, ProgressFn};
use crate::url_utils;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemStatus {
    #[serde(rename = "NA FILA")]
    Aguardando,
    #[serde(rename = "PAUSADO")]
    Pausado,
    #[serde(rename = "BAIXANDO")]
    Baixando,
    #[serde(rename = "CONCLUÍDO")]
    Concluido,
    #[serde(rename = "ERRO")]
    Erro,
    #[serde(rename = "CANCELADO")]
    Cancelado,
    #[serde(rename = "DUPLICADO")]
    Duplicado,
}

impl ItemStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ItemStatus::Aguardando => "NA FILA",
            ItemStatus::Pausado => "PAUSADO",
            ItemStatus::Baixando => "BAIXANDO",
            ItemStatus::Concluido => "CONCLUÍDO",
            ItemStatus::Erro => "ERRO",
            ItemStatus::Cancelado => "CANCELADO",
            ItemStatus::Duplicado => "DUPLICADO",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            ItemStatus::Aguardando | ItemStatus::Baixando | ItemStatus::Pausado
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadItemSnapshot {
    pub id: String,
    pub url: String,
    pub pasta: String,
    pub cliente: String,
    pub formato: String,
    pub origem: String,
    pub plataforma: String,
    pub status: ItemStatus,
    pub progresso: f32,
    pub mensagem: String,
    pub arquivo_final: Option<String>,
}

struct QueueItem {
    id: String,
    url: String,
    pasta: String,
    cliente: String,
    formato: String,
    origem: String,
    plataforma: String,
    status: ItemStatus,
    progresso: f32,
    mensagem: String,
    arquivo_final: Option<PathBuf>,
    paused: bool,
    cancel: Arc<AtomicBool>,
}

impl QueueItem {
    fn snapshot(&self) -> DownloadItemSnapshot {
        DownloadItemSnapshot {
            id: self.id.clone(),
            url: self.url.clone(),
            pasta: self.pasta.clone(),
            cliente: self.cliente.clone(),
            formato: self.formato.clone(),
            origem: self.origem.clone(),
            plataforma: self.plataforma.clone(),
            status: self.status,
            progresso: self.progresso,
            mensagem: self.mensagem.clone(),
            arquivo_final: self
                .arquivo_final
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

#[derive(Debug, Clone)]
pub enum QueueEvent {
    ItemAdded(DownloadItemSnapshot),
    ItemUpdated(DownloadItemSnapshot),
    ItemRemoved(String),
    OrderChanged(Vec<String>),
    ItemDone(DownloadItemSnapshot),
    QueuePausedChanged(bool),
}

struct QueueState {
    items: HashMap<String, QueueItem>,
    history_order: Vec<String>,
    pending: VecDeque<String>,
    paused_global: bool,
    shutdown: bool,
    max_concurrent: usize,
    active_workers: usize,
    fallback_direct_audio: bool,
}

impl QueueState {
    fn ordered_ids(&self) -> Vec<String> {
        let mut ativos = Vec::new();
        for iid in &self.history_order {
            if let Some(it) = self.items.get(iid) {
                if it.status == ItemStatus::Baixando {
                    ativos.push(iid.clone());
                }
            }
        }

        let mut pendentes = Vec::new();
        for iid in &self.pending {
            if self.items.contains_key(iid) {
                pendentes.push(iid.clone());
            }
        }

        let mut restantes = Vec::new();
        for iid in self.history_order.iter().rev() {
            if self.items.contains_key(iid)
                && !ativos.contains(iid)
                && !pendentes.contains(iid)
            {
                restantes.push(iid.clone());
            }
        }

        let mut out = Vec::with_capacity(ativos.len() + pendentes.len() + restantes.len());
        out.extend(ativos);
        out.extend(pendentes);
        out.extend(restantes);
        out
    }

    fn ordered_snapshots(&self) -> Vec<DownloadItemSnapshot> {
        self.ordered_ids()
            .into_iter()
            .filter_map(|id| self.items.get(&id).map(QueueItem::snapshot))
            .collect()
    }
}

pub struct DownloadQueue {
    state: Mutex<QueueState>,
    semaphore: Mutex<Arc<Semaphore>>,
    notify: Notify,
    events_tx: broadcast::Sender<QueueEvent>,
    base_dir: PathBuf,
    env: EnvConfig,
    cookies: CookieSource,
    http_client: reqwest::Client,
}

impl DownloadQueue {
    pub fn new(
        max_concurrent_downloads: usize,
        fallback_direct_audio: bool,
        base_dir: PathBuf,
        env: EnvConfig,
    ) -> Arc<Self> {
        let max_c = max_concurrent_downloads.clamp(1, 3);
        let cookies = CookieSource::detect(&base_dir, &env);
        let (events_tx, _) = broadcast::channel(256);

        let queue = Arc::new(Self {
            state: Mutex::new(QueueState {
                items: HashMap::new(),
                history_order: Vec::new(),
                pending: VecDeque::new(),
                paused_global: false,
                shutdown: false,
                max_concurrent: max_c,
                active_workers: 0,
                fallback_direct_audio,
            }),
            semaphore: Mutex::new(Arc::new(Semaphore::new(max_c))),
            notify: Notify::new(),
            events_tx,
            base_dir,
            env,
            cookies,
            http_client: reqwest::Client::new(),
        });

        let weak = Arc::downgrade(&queue);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                while let Some(q) = weak.upgrade() {
                    if !q.dispatch_step().await {
                        break;
                    }
                }
            });
        }

        queue
    }

    pub fn subscribe(&self) -> broadcast::Receiver<QueueEvent> {
        self.events_tx.subscribe()
    }

    fn emit(&self, ev: QueueEvent) {
        let _ = self.events_tx.send(ev);
    }

    pub async fn set_max_concurrent_downloads(&self, n: usize) {
        let clamped = n.clamp(1, 3);
        {
            let mut st = self.state.lock().await;
            st.max_concurrent = clamped;
        }
        {
            let mut sem = self.semaphore.lock().await;
            *sem = Arc::new(Semaphore::new(clamped));
        }
        self.notify.notify_waiters();
    }

    pub async fn set_fallback_direct_audio(&self, enabled: bool) {
        let mut st = self.state.lock().await;
        st.fallback_direct_audio = enabled;
    }

    pub async fn is_paused(&self) -> bool {
        self.state.lock().await.paused_global
    }

    pub async fn pause_queue(&self) {
        {
            let mut st = self.state.lock().await;
            st.paused_global = true;
        }
        self.emit(QueueEvent::QueuePausedChanged(true));
        self.notify.notify_waiters();
    }

    pub async fn resume_queue(&self) {
        {
            let mut st = self.state.lock().await;
            st.paused_global = false;
        }
        self.emit(QueueEvent::QueuePausedChanged(false));
        self.notify.notify_waiters();
    }

    pub async fn get_item(&self, item_id: &str) -> Option<DownloadItemSnapshot> {
        let st = self.state.lock().await;
        st.items.get(item_id).map(QueueItem::snapshot)
    }

    pub async fn get_ordered_ids(&self) -> Vec<String> {
        self.state.lock().await.ordered_ids()
    }

    pub async fn get_ordered_items(&self) -> Vec<DownloadItemSnapshot> {
        self.state.lock().await.ordered_snapshots()
    }

    pub async fn count_active(&self) -> usize {
        let st = self.state.lock().await;
        st.items.values().filter(|it| it.status.is_active()).count()
    }

    pub async fn enqueue(
        &self,
        url: impl Into<String>,
        pasta: impl Into<String>,
        cliente: impl Into<String>,
        formato: impl Into<String>,
        origem: impl Into<String>,
    ) -> DownloadItemSnapshot {
        let url_str = url.into();
        let fmt = {
            let f = formato.into().trim().to_ascii_uppercase();
            if f.is_empty() { "MP3".to_string() } else { f }
        };
        let id = Uuid::new_v4().simple().to_string()[..10].to_string();
        let plataforma = url_utils::identificar_plataforma(&url_str).to_string();

        let item = QueueItem {
            id: id.clone(),
            url: url_str,
            pasta: pasta.into(),
            cliente: cliente.into(),
            formato: fmt.clone(),
            origem: origem.into(),
            plataforma,
            status: ItemStatus::Aguardando,
            progresso: 0.0,
            mensagem: format!("Na fila • {fmt}"),
            arquivo_final: None,
            paused: false,
            cancel: Arc::new(AtomicBool::new(false)),
        };

        let snap = item.snapshot();
        let order = {
            let mut st = self.state.lock().await;
            st.items.insert(id.clone(), item);
            st.pending.push_back(id);
            st.ordered_ids()
        };

        self.emit(QueueEvent::ItemAdded(snap.clone()));
        self.emit(QueueEvent::OrderChanged(order));
        self.notify.notify_waiters();
        snap
    }

    pub async fn enqueue_playlist(
        &self,
        url: &str,
        pasta_base: &PathBuf,
        cliente: &str,
        formato: &str,
        origem: &str,
        limite: Option<usize>,
    ) -> anyhow::Result<(String, Vec<DownloadItemSnapshot>)> {
        let (titulo, urls) = downloader::expandir_playlist(url, limite, &self.cookies).await?;
        let destino = pasta_base.join(&titulo);
        tokio::fs::create_dir_all(&destino).await?;
        let destino_str = destino.to_string_lossy().into_owned();

        let mut added = Vec::with_capacity(urls.len());
        for u in urls {
            let snap = self
                .enqueue(u, destino_str.clone(), cliente, formato, origem)
                .await;
            added.push(snap);
        }
        Ok((titulo, added))
    }

    pub async fn pause_item(&self, item_id: &str) -> bool {
        let snap = {
            let mut st = self.state.lock().await;
            let Some(item) = st.items.get_mut(item_id) else {
                return false;
            };
            if item.status != ItemStatus::Aguardando {
                return false;
            }
            item.paused = true;
            item.status = ItemStatus::Pausado;
            item.mensagem = "Pausado na fila".to_string();
            item.snapshot()
        };
        self.emit(QueueEvent::ItemUpdated(snap));
        self.notify.notify_waiters();
        true
    }

    pub async fn resume_item(&self, item_id: &str) -> bool {
        let snap = {
            let mut st = self.state.lock().await;
            let Some(item) = st.items.get_mut(item_id) else {
                return false;
            };
            if item.status != ItemStatus::Pausado {
                return false;
            }
            item.paused = false;
            item.status = ItemStatus::Aguardando;
            item.mensagem = format!("Na fila • {}", item.formato);
            let snap = item.snapshot();
            if !st.pending.iter().any(|id| id == item_id) {
                st.pending.push_back(item_id.to_string());
            }
            snap
        };
        self.emit(QueueEvent::ItemUpdated(snap));
        self.notify.notify_waiters();
        true
    }

    pub async fn cancel_item(&self, item_id: &str) -> bool {
        let snap = {
            let mut st = self.state.lock().await;
            let Some(item) = st.items.get_mut(item_id) else {
                return false;
            };
            if matches!(item.status, ItemStatus::Concluido | ItemStatus::Cancelado) {
                return false;
            }
            item.cancel.store(true, Ordering::Relaxed);

            let in_pending = st.pending.iter().position(|id| id == item_id);
            if let Some(pos) = in_pending {
                st.pending.remove(pos);
                if !st.history_order.iter().any(|id| id == item_id) {
                    st.history_order.push(item_id.to_string());
                }
                let item = st.items.get_mut(item_id).unwrap();
                item.status = ItemStatus::Cancelado;
                item.progresso = 0.0;
                item.mensagem = "Cancelado pelo usuário".to_string();
                item.snapshot()
            } else {
                let item = st.items.get_mut(item_id).unwrap();
                item.mensagem = "Cancelando...".to_string();
                item.snapshot()
            }
        };
        self.emit(QueueEvent::ItemUpdated(snap));
        self.notify.notify_waiters();
        true
    }

    pub async fn delete_item(&self, item_id: &str) -> bool {
        let existed = {
            let mut st = self.state.lock().await;
            let Some(item) = st.items.remove(item_id) else {
                return false;
            };
            item.cancel.store(true, Ordering::Relaxed);
            st.pending.retain(|id| id != item_id);
            st.history_order.retain(|id| id != item_id);
            true
        };
        if existed {
            self.emit(QueueEvent::ItemRemoved(item_id.to_string()));
            self.notify.notify_waiters();
        }
        existed
    }

    pub async fn move_top(&self, item_id: &str) -> bool {
        let order = {
            let mut st = self.state.lock().await;
            let Some(pos) = st.pending.iter().position(|id| id == item_id) else {
                return false;
            };
            st.pending.remove(pos);
            st.pending.push_front(item_id.to_string());
            st.ordered_ids()
        };
        self.emit(QueueEvent::OrderChanged(order));
        self.notify.notify_waiters();
        true
    }

    pub async fn move_up(&self, item_id: &str) -> bool {
        let order = {
            let mut st = self.state.lock().await;
            let Some(pos) = st.pending.iter().position(|id| id == item_id) else {
                return false;
            };
            if pos == 0 {
                return false;
            }
            st.pending.swap(pos - 1, pos);
            st.ordered_ids()
        };
        self.emit(QueueEvent::OrderChanged(order));
        self.notify.notify_waiters();
        true
    }

    pub async fn retry_item(&self, item_id: &str) -> Option<DownloadItemSnapshot> {
        let (snap, order) = {
            let mut st = self.state.lock().await;
            if st.shutdown {
                return None;
            }
            let (fmt, snap) = {
                let item = st.items.get_mut(item_id)?;
                if matches!(item.status, ItemStatus::Aguardando | ItemStatus::Baixando) {
                    return None;
                }
                item.cancel.store(false, Ordering::Relaxed);
                item.paused = false;
                item.status = ItemStatus::Aguardando;
                item.progresso = 0.0;
                item.mensagem = format!("Na fila (nova tentativa) • {}", item.formato);
                item.arquivo_final = None;
                (item.formato.clone(), item.snapshot())
            };
            let _ = fmt;
            st.history_order.retain(|id| id != item_id);
            if !st.pending.iter().any(|id| id == item_id) {
                st.pending.push_back(item_id.to_string());
            }
            (snap, st.ordered_ids())
        };

        self.emit(QueueEvent::ItemUpdated(snap.clone()));
        self.emit(QueueEvent::OrderChanged(order));
        self.notify.notify_waiters();
        Some(snap)
    }

    pub async fn clear_completed(&self) -> Vec<String> {
        let removed = {
            let mut st = self.state.lock().await;
            let to_remove: Vec<String> = st
                .items
                .iter()
                .filter(|(_, it)| {
                    matches!(
                        it.status,
                        ItemStatus::Concluido | ItemStatus::Cancelado | ItemStatus::Duplicado
                    )
                })
                .map(|(id, _)| id.clone())
                .collect();

            for id in &to_remove {
                st.items.remove(id);
                st.history_order.retain(|hid| hid != id);
            }
            to_remove
        };

        for id in &removed {
            self.emit(QueueEvent::ItemRemoved(id.clone()));
        }
        removed
    }

    pub async fn shutdown(&self) {
        {
            let mut st = self.state.lock().await;
            st.shutdown = true;
            for it in st.items.values() {
                if it.status == ItemStatus::Baixando {
                    it.cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        self.notify.notify_waiters();
    }

    async fn dispatch_step(self: &Arc<Self>) -> bool {
        let candidate = {
            let mut st = self.state.lock().await;
            if st.shutdown {
                return false;
            }
            if !st.paused_global && st.active_workers < st.max_concurrent {
                let pos = st.pending.iter().position(|iid| {
                    st.items
                        .get(iid)
                        .map(|it| !it.paused && !it.cancel.load(Ordering::Relaxed))
                        .unwrap_or(false)
                });
                if let Some(p) = pos {
                    let iid = st.pending.remove(p).unwrap();
                    if !st.history_order.iter().any(|id| id == &iid) {
                        st.history_order.push(iid.clone());
                    }
                    st.active_workers += 1;
                    Some(iid)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(item_id) = candidate {
            let sem = self.semaphore.lock().await.clone();
            let permit = sem.acquire_owned().await;
            let queue = Arc::clone(self);
            tokio::spawn(async move {
                let _permit = permit;
                queue.process_item(&item_id).await;
                {
                    let mut st = queue.state.lock().await;
                    st.active_workers = st.active_workers.saturating_sub(1);
                }
                queue.notify.notify_waiters();
            });
            return true;
        }

        self.notify.notified().await;
        true
    }

    async fn process_item(self: &Arc<Self>, item_id: &str) {
        let (url, pasta, cliente, formato, cancel, fallback_direct_audio, start_snap, order) = {
            let mut st = self.state.lock().await;
            let fallback_direct_audio = st.fallback_direct_audio;
            let Some(item) = st.items.get_mut(item_id) else {
                return;
            };
            if item.cancel.load(Ordering::Relaxed) {
                item.status = ItemStatus::Cancelado;
                item.progresso = 0.0;
                item.mensagem = "Cancelado pelo usuário".to_string();
                let snap = item.snapshot();
                drop(st);
                self.emit(QueueEvent::ItemUpdated(snap));
                return;
            }
            item.status = ItemStatus::Baixando;
            item.progresso = 0.02;
            item.mensagem = "Iniciando...".to_string();
            let tup = (
                item.url.clone(),
                item.pasta.clone(),
                item.cliente.clone(),
                item.formato.clone(),
                Arc::clone(&item.cancel),
                fallback_direct_audio,
                item.snapshot(),
            );
            let order = st.ordered_ids();
            (tup.0, tup.1, tup.2, tup.3, tup.4, tup.5, tup.6, order)
        };

        self.emit(QueueEvent::ItemUpdated(start_snap));
        self.emit(QueueEvent::OrderChanged(order));

        let queue_for_cb = Arc::clone(self);
        let id_for_cb = item_id.to_string();
        let on_progress: ProgressFn = Arc::new(move |pct: f32, msg: String| {
            let q = Arc::clone(&queue_for_cb);
            let id = id_for_cb.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let snap = {
                        let mut st = q.state.lock().await;
                        let Some(it) = st.items.get_mut(&id) else {
                            return;
                        };
                        it.progresso = pct.clamp(0.0, 1.0);
                        it.mensagem = msg;
                        it.snapshot()
                    };
                    q.emit(QueueEvent::ItemUpdated(snap));
                });
            }
        });

        let outcome = downloader::processar_link(
            &url,
            &PathBuf::from(&pasta),
            &cliente,
            &formato,
            fallback_direct_audio,
            &self.base_dir,
            &self.cookies,
            &self.http_client,
            &self.env,
            Some(on_progress),
            Arc::clone(&cancel),
        )
        .await;

        let (final_snap, order, is_done) = {
            let mut st = self.state.lock().await;
            let Some(item) = st.items.get_mut(item_id) else {
                return;
            };
            match outcome {
                Err(DownloadError::Cancelled) => {
                    item.status = ItemStatus::Cancelado;
                    item.progresso = 0.0;
                    item.mensagem = "Cancelado pelo usuário".to_string();
                }
                Ok(Some(path)) => {
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("arquivo")
                        .to_string();
                    item.status = ItemStatus::Concluido;
                    item.progresso = 1.0;
                    item.arquivo_final = Some(path);
                    item.mensagem = format!("Salvo: {fname}");
                }
                Ok(None) => {
                    item.status = ItemStatus::Erro;
                    item.progresso = 0.0;
                    item.mensagem = "Falha ao processar link".to_string();
                }
                Err(DownloadError::Failed(msg)) => {
                    item.status = ItemStatus::Erro;
                    item.progresso = 0.0;
                    item.mensagem = msg;
                }
            }
            let snap = item.snapshot();
            let done = matches!(item.status, ItemStatus::Concluido | ItemStatus::Erro);
            let order = st.ordered_ids();
            (snap, order, done)
        };

        self.emit(QueueEvent::ItemUpdated(final_snap.clone()));
        self.emit(QueueEvent::OrderChanged(order));
        if is_done {
            self.emit(QueueEvent::ItemDone(final_snap));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env() -> EnvConfig {
        EnvConfig {
            port: 8000,
            verify_token: None,
            whatsapp_token: None,
            phone_number_id: None,
            base_url: None,
            gemini_api_key: None,
            cookies_file: None,
            cookies_from_browser: None,
        }
    }

    #[tokio::test]
    async fn test_queue_pause_order_cancel_and_retry() {
        let base = std::env::temp_dir().join("webhook_musicas_q_test");
        let q = DownloadQueue::new(2, true, base, test_env());

        // Pausa global antes de enfileirar para testar manipulação de fila determinística
        q.pause_queue().await;
        assert!(q.is_paused().await);

        let a = q
            .enqueue("https://youtu.be/aaa", "./clientes", "A", "MP3", "manual")
            .await;
        let b = q
            .enqueue("https://youtu.be/bbb", "./clientes", "B", "MP4", "manual")
            .await;
        let c = q
            .enqueue("https://youtu.be/ccc", "./clientes", "C", "MP3", "manual")
            .await;

        assert_eq!(q.count_active().await, 3);
        assert_eq!(q.get_ordered_ids().await, vec![a.id.clone(), b.id.clone(), c.id.clone()]);

        assert!(q.move_up(&c.id).await);
        assert_eq!(q.get_ordered_ids().await, vec![a.id.clone(), c.id.clone(), b.id.clone()]);

        assert!(q.move_top(&b.id).await);
        assert_eq!(q.get_ordered_ids().await, vec![b.id.clone(), a.id.clone(), c.id.clone()]);

        assert!(q.pause_item(&b.id).await);
        assert_eq!(q.get_item(&b.id).await.unwrap().status, ItemStatus::Pausado);
        assert!(q.resume_item(&b.id).await);
        assert_eq!(q.get_item(&b.id).await.unwrap().status, ItemStatus::Aguardando);

        assert!(q.cancel_item(&a.id).await);
        assert_eq!(q.get_item(&a.id).await.unwrap().status, ItemStatus::Cancelado);

        let retried = q.retry_item(&a.id).await.unwrap();
        assert_eq!(retried.status, ItemStatus::Aguardando);

        assert!(q.cancel_item(&a.id).await);
        let cleared = q.clear_completed().await;
        assert_eq!(cleared, vec![a.id.clone()]);
        assert!(q.get_item(&a.id).await.is_none());

        q.shutdown().await;
    }
}
