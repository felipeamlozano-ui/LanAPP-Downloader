use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tracing::{info, warn};

use webhook_musicas::config::{AppConfig, EnvConfig};
use webhook_musicas::db::Database;
use webhook_musicas::downloader;
use webhook_musicas::queue::DownloadQueue;
use webhook_musicas::url_utils;

pub type ConfigCallback = Arc<dyn Fn(&AppConfig) + Send + Sync>;
pub type ToastCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone)]
pub struct WebhookState {
    pub queue: Arc<DownloadQueue>,
    pub db: Database,
    pub env: EnvConfig,
    pub config: Arc<RwLock<AppConfig>>,
    pub config_path: PathBuf,
    pub base_dir: PathBuf,
    pub on_config_changed: Option<ConfigCallback>,
    pub on_toast: Option<ToastCallback>,
}

#[derive(Debug, Deserialize)]
pub struct EnqueuePayload {
    pub url: String,
    #[serde(default = "default_mp3")]
    pub formato: String,
    #[serde(default)]
    pub is_playlist: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn default_mp3() -> String {
    "MP3".to_string()
}

#[derive(Debug, Deserialize)]
pub struct PopupActionPayload {
    pub url: String,
    pub action: String,
}

#[derive(Debug, Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

pub fn ipc_router(state: WebhookState) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/enqueue", post(enqueue_handler))
        .route("/popup_action", post(popup_action_handler))
        .with_state(state)
}

pub fn webhook_router(state: WebhookState) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/webhook", get(verify_webhook_handler).post(receive_webhook_handler))
        .with_state(state)
}

pub async fn start_servers(state: WebhookState) -> anyhow::Result<u16> {
    let ipc_listener = TcpListener::bind("127.0.0.1:0").await?;
    let ipc_port = ipc_listener.local_addr()?.port();
    let ipc_app = ipc_router(state.clone());

    tokio::spawn(async move {
        if let Err(err) = axum::serve(ipc_listener, ipc_app).await {
            warn!("Servidor IPC encerrado com erro: {err}");
        }
    });
    info!("Servidor IPC interno ativo em http://127.0.0.1:{ipc_port}");

    if state.env.verify_token.is_some() {
        let addr = SocketAddr::from(([0, 0, 0, 0], state.env.port));
        match TcpListener::bind(addr).await {
            Ok(wh_listener) => {
                let wh_app = webhook_router(state);
                tokio::spawn(async move {
                    if let Err(err) = axum::serve(wh_listener, wh_app).await {
                        warn!("Servidor Webhook WhatsApp encerrado com erro: {err}");
                    }
                });
                info!("Webhook WhatsApp ativo em http://0.0.0.0:{}", addr.port());
            }
            Err(err) => {
                warn!("Não foi possível abrir Webhook WhatsApp na porta {}: {err}", addr.port());
            }
        }
    }

    Ok(ipc_port)
}

async fn health_handler() -> Json<OkResponse> {
    Json(OkResponse { ok: true })
}

async fn enqueue_handler(
    State(state): State<WebhookState>,
    Json(payload): Json<EnqueuePayload>,
) -> impl IntoResponse {
    let url = payload.url.trim().to_string();
    if !url.starts_with("http") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "URL inválida" })));
    }

    let fmt = normalize_format(&payload.formato);
    let quick_dir = resolve_quick_dir(&state);

    if payload.is_playlist {
        let limit = payload.limit.filter(|&n| n > 0);
        let st = state.clone();
        tokio::spawn(async move {
            emit_toast(&st, "Lendo playlist...");
            match st
                .queue
                .enqueue_playlist(&url, &quick_dir, "Explorar Playlist", &fmt, "browser", limit)
                .await
            {
                Ok((titulo, added)) => {
                    emit_toast(
                        &st,
                        &format!("Playlist '{titulo}': {} itens na fila ({fmt}).", added.len()),
                    );
                }
                Err(err) => {
                    let msg = downloader::traduzir_erro(&err.to_string());
                    emit_toast(&st, &msg);
                }
            }
        });
    } else {
        let pasta = quick_dir.to_string_lossy().into_owned();
        state
            .queue
            .enqueue(url, pasta, "Captura Rápida", fmt, "browser")
            .await;
    }

    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn popup_action_handler(
    State(state): State<WebhookState>,
    Json(payload): Json<PopupActionPayload>,
) -> impl IntoResponse {
    let url = payload.url.trim().to_string();
    let action = payload.action.trim().to_string();

    if action.eq_ignore_ascii_case("ignore") || action.eq_ignore_ascii_case("close") {
        return (StatusCode::OK, Json(json!({ "ok": true })));
    }

    if !url.starts_with("http") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "URL inválida" })));
    }

    let quick_dir = resolve_quick_dir(&state);
    let default_fmt = {
        let cfg = state.config.read().unwrap();
        cfg.default_quick_format.clone()
    };

    if action.eq_ignore_ascii_case("silent") {
        {
            let mut cfg = state.config.write().unwrap();
            cfg.clipboard_mode = "silent".to_string();
            let _ = cfg.save(&state.config_path);
            if let Some(cb) = &state.on_config_changed {
                cb(&cfg);
            }
        }
        state
            .queue
            .enqueue(
                url,
                quick_dir.to_string_lossy().into_owned(),
                "Captura Rápida",
                default_fmt,
                "clipboard",
            )
            .await;
        return (StatusCode::OK, Json(json!({ "ok": true })));
    }

    if action.eq_ignore_ascii_case("playlist") {
        let st = state.clone();
        tokio::spawn(async move {
            emit_toast(&st, "Lendo playlist...");
            match st
                .queue
                .enqueue_playlist(&url, &quick_dir, "Playlist Rápida", &default_fmt, "clipboard", None)
                .await
            {
                Ok((titulo, added)) => {
                    emit_toast(
                        &st,
                        &format!("Playlist '{titulo}': {} itens na fila.", added.len()),
                    );
                }
                Err(err) => {
                    let msg = downloader::traduzir_erro(&err.to_string());
                    emit_toast(&st, &msg);
                }
            }
        });
        return (StatusCode::OK, Json(json!({ "ok": true })));
    }

    let fmt = normalize_format(&action);
    state
        .queue
        .enqueue(
            url,
            quick_dir.to_string_lossy().into_owned(),
            "Captura Rápida",
            fmt,
            "clipboard",
        )
        .await;

    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn verify_webhook_handler(
    State(state): State<WebhookState>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let mode = params.get("hub.mode").map(String::as_str);
    let verify_token = params.get("hub.verify_token").map(String::as_str);
    let challenge = params.get("hub.challenge").cloned();

    if mode == Some("subscribe") {
        if let (Some(expected), Some(got), Some(ch)) =
            (state.env.verify_token.as_deref(), verify_token, challenge)
        {
            if !expected.is_empty() && got == expected && !ch.is_empty() {
                info!("Webhook WhatsApp verificado com sucesso.");
                return (StatusCode::OK, ch);
            }
        }
    }

    warn!("Falha na verificação do webhook WhatsApp (token inválido).");
    (StatusCode::FORBIDDEN, "Forbidden".to_string())
}

async fn receive_webhook_handler(
    State(state): State<WebhookState>,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::OK, Json(json!({ "status": "ignorado" })));
    };

    let clients_dir = {
        let cfg = state.config.read().unwrap();
        cfg.clients_dir_path(&state.base_dir)
            .unwrap_or_else(|_| state.base_dir.join("clientes"))
    };

    let Some(entries) = payload.get("entry").and_then(|v| v.as_array()) else {
        return (StatusCode::OK, Json(json!({ "status": "ok" })));
    };

    for entry in entries {
        let Some(changes) = entry.get("changes").and_then(|v| v.as_array()) else {
            continue;
        };
        for change in changes {
            let Some(value) = change.get("value") else {
                continue;
            };
            let Some(messages) = value.get("messages").and_then(|v| v.as_array()) else {
                continue;
            };
            if messages.is_empty() {
                continue;
            }
            let contacts = value.get("contacts").and_then(|v| v.as_array());
            let contact_name = contacts
                .and_then(|c| c.first())
                .and_then(|c| c.get("profile"))
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("Cliente");
            let contact_wa_id = contacts
                .and_then(|c| c.first())
                .and_then(|c| c.get("wa_id"))
                .and_then(|w| w.as_str())
                .unwrap_or("desconhecido");

            for msg in messages {
                let Some(msg_id) = msg.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                match state.db.ja_processado(msg_id) {
                    Ok(true) => {
                        info!("Mensagem WhatsApp duplicada ignorada: {msg_id}");
                        continue;
                    }
                    Err(err) => {
                        warn!("Erro SQLite deduplicação ({msg_id}): {err}");
                        continue;
                    }
                    Ok(false) => {}
                }

                if msg.get("type").and_then(|v| v.as_str()) != Some("text") {
                    continue;
                }

                let wa_id = msg
                    .get("from")
                    .and_then(|v| v.as_str())
                    .unwrap_or(contact_wa_id);
                let texto = msg
                    .get("text")
                    .and_then(|t| t.get("body"))
                    .and_then(|b| b.as_str())
                    .unwrap_or("");

                let links = url_utils::extrair_links(texto, false);
                if links.is_empty() {
                    continue;
                }

                let safe_name = {
                    let s = url_utils::sanitizar_texto(contact_name);
                    if s.is_empty() { "Cliente".to_string() } else { s }
                };
                let pasta = clients_dir.join(format!("{safe_name} - {wa_id}"));
                let _ = std::fs::create_dir_all(&pasta);
                let pasta_str = pasta.to_string_lossy().into_owned();

                for link in links {
                    info!("Webhook WhatsApp -> enfileirando {link} para {safe_name}");
                    state
                        .queue
                        .enqueue(link, pasta_str.clone(), safe_name.clone(), "MP3", "whatsapp")
                        .await;
                }
            }
        }
    }

    (StatusCode::OK, Json(json!({ "status": "ok" })))
}

fn normalize_format(raw: &str) -> String {
    if raw.to_ascii_uppercase().contains("MP4") {
        "MP4".to_string()
    } else {
        "MP3".to_string()
    }
}

fn resolve_quick_dir(state: &WebhookState) -> PathBuf {
    let cfg = state.config.read().unwrap();
    cfg.quick_dir(&state.base_dir)
        .unwrap_or_else(|_| state.base_dir.join("downloads_rapidos"))
}

fn emit_toast(state: &WebhookState, msg: &str) {
    if let Some(cb) = &state.on_toast {
        cb(msg.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_test_server() -> (String, Arc<DownloadQueue>) {
        let base = std::env::temp_dir().join(format!(
            "webhook_musicas_wh_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&base);
        let env = EnvConfig {
            port: 0,
            verify_token: Some("secret123".to_string()),
            whatsapp_token: None,
            phone_number_id: None,
            base_url: None,
            gemini_api_key: None,
            agy_bin: None,
            agy_model: None,
            cookies_file: None,
            cookies_from_browser: None,
        };
        let cfg = AppConfig::default_with_base(&base);
        let q = DownloadQueue::new(1, true, base.clone(), env.clone());
        q.pause_queue().await;

        let state = WebhookState {
            queue: Arc::clone(&q),
            db: Database::open_in_memory().unwrap(),
            env,
            config: Arc::new(RwLock::new(cfg)),
            config_path: base.join("config.json"),
            base_dir: base,
            on_config_changed: None,
            on_toast: None,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = ipc_router(state.clone()).route(
            "/webhook",
            get(verify_webhook_handler)
                .post(receive_webhook_handler)
                .with_state(state),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://127.0.0.1:{port}"), q)
    }

    #[tokio::test]
    async fn test_webhook_verify_and_dedup_enqueue() {
        let (base_url, q) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let health = client.get(format!("{base_url}/health")).send().await.unwrap();
        assert_eq!(health.status(), 200);

        let bad = client
            .get(format!(
                "{base_url}/webhook?hub.mode=subscribe&hub.verify_token=wrong&hub.challenge=999"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), 403);

        let ok = client
            .get(format!(
                "{base_url}/webhook?hub.mode=subscribe&hub.verify_token=secret123&hub.challenge=4242"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        assert_eq!(ok.text().await.unwrap(), "4242");

        let payload = json!({
            "entry": [{
                "changes": [{
                    "value": {
                        "contacts": [{ "profile": { "name": "João" }, "wa_id": "5511999" }],
                        "messages": [{
                            "id": "wamid.abc1",
                            "from": "5511999",
                            "type": "text",
                            "text": { "body": "baixa essa https://youtu.be/dQw4w9WgXcQ" }
                        }]
                    }
                }]
            }]
        });

        let r1 = client
            .post(format!("{base_url}/webhook"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), 200);
        assert_eq!(q.count_active().await, 1);

        // Mesma mensagem novamente deve ser deduplicada
        let r2 = client
            .post(format!("{base_url}/webhook"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), 200);
        assert_eq!(q.count_active().await, 1);

        q.shutdown().await;
    }
}
