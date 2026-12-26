use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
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

#[derive(Debug, Deserialize)]
pub struct MobileEnqueuePayload {
    pub url: String,
    #[serde(default = "default_mp3")]
    pub formato: String,
    #[serde(default)]
    pub cliente: Option<String>,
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
    let mobile = mobile_api_router(state.clone());
    Router::new()
        .route("/health", get(health_handler))
        .route("/webhook", get(verify_webhook_handler).post(receive_webhook_handler))
        .with_state(state)
        .merge(mobile)
}

/// Read `LANAPP_MOBILE_TOKEN` from the environment (trimmed; `None` if unset or empty).
pub fn read_mobile_token_from_env() -> Option<String> {
    std::env::var("LANAPP_MOBILE_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Mobile Companion REST API router (`/api/v1/*`), using `LANAPP_MOBILE_TOKEN` from env.
pub fn mobile_api_router(state: WebhookState) -> Router {
    mobile_api_router_with_token(state, read_mobile_token_from_env())
}

/// Mobile Companion REST API router (`/api/v1/*`) with an explicit optional Bearer token.
pub fn mobile_api_router_with_token(state: WebhookState, mobile_token: Option<String>) -> Router {
    let expected = mobile_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Router::new()
        .route("/api/v1/status", get(mobile_status_handler))
        .route("/api/v1/queue", get(mobile_queue_handler))
        .route("/api/v1/enqueue", post(mobile_enqueue_handler))
        .route("/api/v1/clients", get(mobile_clients_handler))
        .route_layer(middleware::from_fn_with_state(
            expected,
            mobile_auth_middleware,
        ))
        .with_state(state)
}

async fn mobile_auth_middleware(
    State(expected_token): State<Option<String>>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(expected) = expected_token.as_deref() {
        let auth_header = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let provided = auth_header.and_then(|h| {
            h.strip_prefix("Bearer ")
                .or_else(|| h.strip_prefix("bearer "))
                .map(str::trim)
        });
        match provided {
            Some(tok) if constant_time_eq(tok.as_bytes(), expected.as_bytes()) => {
                next.run(req).await
            }
            _ => (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "ok": false,
                    "error": "Unauthorized",
                    "hint": "Provide a valid Authorization: Bearer <LANAPP_MOBILE_TOKEN> header."
                })),
            )
                .into_response(),
        }
    } else {
        let is_loopback = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip().is_loopback())
            .unwrap_or(false);
        if is_loopback {
            next.run(req).await
        } else {
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "ok": false,
                    "error": "Remote access requires LANAPP_MOBILE_TOKEN",
                    "hint": "Set the LANAPP_MOBILE_TOKEN environment variable on the host to allow remote Mobile Companion connections."
                })),
            )
                .into_response()
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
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
                    if let Err(err) = axum::serve(
                        wh_listener,
                        wh_app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .await
                    {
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

fn is_valid_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

async fn mobile_status_handler(State(state): State<WebhookState>) -> impl IntoResponse {
    let (active, queued) = state.queue.counts_summary().await;
    let paused = state.queue.is_paused().await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "active": active,
            "queued": queued,
            "paused": paused,
            "ready": true,
        })),
    )
}

async fn mobile_queue_handler(State(state): State<WebhookState>) -> impl IntoResponse {
    let items = state.queue.get_ordered_items().await;
    let paused = state.queue.is_paused().await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "paused": paused,
            "items": items,
        })),
    )
}

async fn mobile_enqueue_handler(
    State(state): State<WebhookState>,
    Json(payload): Json<MobileEnqueuePayload>,
) -> impl IntoResponse {
    let url = payload.url.trim().to_string();
    if url.is_empty() || !is_valid_http_url(&url) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "URL inválida" })),
        );
    }

    let fmt = normalize_format(&payload.formato);
    let safe_client = payload
        .cliente
        .as_deref()
        .map(url_utils::sanitizar_texto)
        .map(|s| s.replace(['/', '\\'], "").trim().to_string())
        .filter(|s| !s.is_empty() && s != "." && s != "..");

    let (target_dir, client_label) = if let Some(ref c) = safe_client {
        let dir = resolve_clients_dir(&state).join(c);
        let _ = std::fs::create_dir_all(&dir);
        (dir, c.clone())
    } else {
        let label = if payload.is_playlist {
            "Mobile Playlist".to_string()
        } else {
            "Mobile".to_string()
        };
        (resolve_quick_dir(&state), label)
    };

    if payload.is_playlist {
        let limit = payload.limit.filter(|&n| n > 0);
        let st = state.clone();
        let label_bg = client_label.clone();
        let fmt_bg = fmt.clone();
        tokio::spawn(async move {
            emit_toast(&st, "Lendo playlist...");
            match st
                .queue
                .enqueue_playlist(&url, &target_dir, &label_bg, &fmt_bg, "mobile", limit)
                .await
            {
                Ok((titulo, added)) => {
                    emit_toast(
                        &st,
                        &format!("Playlist '{titulo}': {} itens na fila ({fmt_bg}).", added.len()),
                    );
                }
                Err(err) => {
                    let msg = downloader::traduzir_erro(&err.to_string());
                    emit_toast(&st, &msg);
                }
            }
        });
        return (
            StatusCode::ACCEPTED,
            Json(json!({
                "ok": true,
                "is_playlist": true,
                "formato": fmt,
                "cliente": client_label,
            })),
        );
    }

    let pasta = target_dir.to_string_lossy().into_owned();
    let item = state
        .queue
        .enqueue(url, pasta, client_label, fmt, "mobile")
        .await;

    (StatusCode::OK, Json(json!({ "ok": true, "item": item })))
}

async fn mobile_clients_handler(State(state): State<WebhookState>) -> impl IntoResponse {
    let clients_dir = resolve_clients_dir(&state);
    let mut clients = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&clients_dir) {
        for entry in entries.flatten() {
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() {
                    if let Some(name) = entry.file_name().to_str() {
                        if !name.starts_with('.') {
                            clients.push(name.to_string());
                        }
                    }
                }
            }
        }
    }
    clients.sort_by_key(|a| a.to_lowercase());
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "clients": clients,
        })),
    )
}

fn resolve_clients_dir(state: &WebhookState) -> PathBuf {
    let cfg = state.config.read().unwrap();
    cfg.clients_dir_path(&state.base_dir)
        .unwrap_or_else(|_| state.base_dir.join("clientes"))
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

    async fn spawn_mobile_test_server(
        mobile_token: Option<String>,
    ) -> (String, Arc<DownloadQueue>, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "webhook_musicas_mobile_test_{}",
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
            base_dir: base.clone(),
            on_config_changed: None,
            on_toast: None,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = mobile_api_router_with_token(state, mobile_token);
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        (format!("http://127.0.0.1:{port}"), q, base)
    }

    #[tokio::test]
    async fn test_mobile_status_unauthorized_without_or_wrong_token() {
        let (base_url, q, base) = spawn_mobile_test_server(Some("tok-secret".to_string())).await;
        let client = reqwest::Client::new();

        let missing = client
            .get(format!("{base_url}/api/v1/status"))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 401);

        let wrong = client
            .get(format!("{base_url}/api/v1/status"))
            .bearer_auth("wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401);

        q.shutdown().await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_mobile_status_authorized_returns_os_and_arch() {
        let (base_url, q, base) = spawn_mobile_test_server(Some("tok-secret".to_string())).await;
        let client = reqwest::Client::new();

        let resp = client
            .get(format!("{base_url}/api/v1/status"))
            .bearer_auth("tok-secret")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["ready"], true);
        assert_eq!(body["os"], std::env::consts::OS);
        assert_eq!(body["arch"], std::env::consts::ARCH);
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(body["active"], 0);
        assert_eq!(body["queued"], 0);

        q.shutdown().await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_mobile_enqueue_validation_and_queue_snapshot() {
        let (base_url, q, base) = spawn_mobile_test_server(Some("tok-secret".to_string())).await;
        let client = reqwest::Client::new();

        let empty = client
            .post(format!("{base_url}/api/v1/enqueue"))
            .bearer_auth("tok-secret")
            .json(&json!({ "url": "   ", "formato": "MP3" }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty.status(), 400);

        let invalid = client
            .post(format!("{base_url}/api/v1/enqueue"))
            .bearer_auth("tok-secret")
            .json(&json!({ "url": "ftp://example.com/file.mp3", "formato": "MP3" }))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), 400);

        let ok = client
            .post(format!("{base_url}/api/v1/enqueue"))
            .bearer_auth("tok-secret")
            .json(&json!({
                "url": "https://youtu.be/dQw4w9WgXcQ",
                "formato": "MP4",
                "cliente": "Maria",
                "is_playlist": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        assert_eq!(q.count_active().await, 1);

        let queue_resp = client
            .get(format!("{base_url}/api/v1/queue"))
            .bearer_auth("tok-secret")
            .send()
            .await
            .unwrap();
        assert_eq!(queue_resp.status(), 200);
        let qbody: Value = queue_resp.json().await.unwrap();
        assert_eq!(qbody["ok"], true);
        assert_eq!(qbody["items"].as_array().unwrap().len(), 1);
        assert_eq!(qbody["items"][0]["formato"], "MP4");
        assert_eq!(qbody["items"][0]["cliente"], "Maria");

        q.shutdown().await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_mobile_clients_and_loopback_without_token() {
        let (base_url, q, base) = spawn_mobile_test_server(None).await;
        std::fs::create_dir_all(base.join("clientes").join("Zoe")).unwrap();
        std::fs::create_dir_all(base.join("clientes").join("Ana")).unwrap();

        let client = reqwest::Client::new();
        let resp = client
            .get(format!("{base_url}/api/v1/clients"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["clients"], json!(["Ana", "Zoe"]));

        q.shutdown().await;
        let _ = std::fs::remove_dir_all(&base);
    }
}
