use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, Semaphore};
use tracing::{debug, info, warn};

use crate::config::EnvConfig;
use crate::db::Database;
use crate::url_utils;

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub mp3_bitrate: String,
    pub mp4_max_height: u32,
    pub agy_model: Option<String>,
    pub db: Option<Database>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            mp3_bitrate: "192k".to_string(),
            mp4_max_height: 720,
            agy_model: None,
            db: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SystemDiagnostics {
    pub agy_ok: bool,
    pub agy_detail: String,
    pub ytdlp_ok: bool,
    pub ytdlp_detail: String,
    pub ffmpeg_ok: bool,
    pub ffmpeg_detail: String,
    pub node_ok: bool,
    pub gpu_encoder: String,
}

#[cfg(windows)]
const PROC_FLAGS: u32 = 0x0800_0000 | 0x0000_4000; // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS

const GENERICOS: &[&str] = &[
    "áudio original",
    "audio original",
    "original audio",
    "original sound",
    "som original",
];

#[cfg(target_os = "windows")]
const ENCODERS_H264_GPU: &[&str] = &["h264_amf", "h264_nvenc", "h264_qsv", "h264_mf"];
#[cfg(target_os = "macos")]
const ENCODERS_H264_GPU: &[&str] = &["h264_videotoolbox"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const ENCODERS_H264_GPU: &[&str] = &["h264_nvenc", "h264_qsv", "h264_vaapi"];

const LOGIN_FLAGS: &[&str] = &[
    "empty media response",
    "only works when logged-in",
    "login",
    "cookies",
    "rate-limit",
    "restricted",
    "sign in",
    "confirm you're not a bot",
    "confirm you\u{2019}re not a bot",
    "confirm your age",
    "age-restricted",
    "age restricted",
    "http error 403",
    "http error 429",
    "http error 401",
    "http error 400",
    "private",
];

const NO_VIDEO_FLAGS: &[&str] = &[
    "no video could be found",
    "no video",
    "there is no video",
    "no formats",
    "requested format is not available",
];

const MIN_MEDIA_BYTES: u64 = 1024;
const VALID_MEDIA_EXTS: &[&str] = &[
    "mp3", "mp4", "m4a", "webm", "mkv", "ogg", "opus", "wav", "flac", "aac", "mov",
];
const YTDLP_JSON_TIMEOUT: Duration = Duration::from_secs(45);
const YTDLP_STALL_TIMEOUT: Duration = Duration::from_secs(90);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(15 * 60);

const PENALIZADOS_YT: &[&str] = &[
    "react",
    "reaction",
    "karaoke",
    "playback",
    "tutorial",
    "cover",
];

static FFMPEG_SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
static AGY_SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
static YTDLP_UPDATE_SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
static YTDLP_EXEC_LOCK: OnceLock<tokio::sync::RwLock<()>> = OnceLock::new();
static YTDLP_LAST_UPDATE_TRY: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
static GPU_ENCODER_CACHE: OnceLock<String> = OnceLock::new();
static TITLE_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
static IMPERSONATE_CHROME_CACHE: OnceLock<bool> = OnceLock::new();
static INVALIDATED_SESSIONS: OnceLock<std::sync::Mutex<HashSet<String>>> = OnceLock::new();

const MAX_STDERR_BYTES: usize = 16 * 1024;
const MAX_TITLE_CACHE_ENTRIES: usize = 256;
const YTDLP_UPDATE_COOLDOWN: Duration = Duration::from_secs(30 * 60);

const EXTRACTION_RETRY_FLAGS: &[&str] = &[
    "format",
    "no formats",
    "requested format is not available",
    "sabr",
    "n challenge",
    "signature",
    "unable to extract",
    "missing a url",
    "player",
    "ejs",
    "http error 403",
    "http error 404",
    "http error 500",
    "http error 503",
    "empty media response",
];

fn invalidated_sessions() -> &'static std::sync::Mutex<HashSet<String>> {
    INVALIDATED_SESSIONS.get_or_init(|| std::sync::Mutex::new(HashSet::new()))
}

#[derive(Debug, Clone, Serialize)]
pub struct CookieSessionStatus {
    pub plataforma: String,
    pub status: String, // "ok" | "anonimo" | "sem_sessao" | "expirada"
    pub detalhe: String,
}

/// Marca uma plataforma como tendo sessão invalidada em memória (quando o servidor rejeita
/// autenticação mesmo com cookies presentes).
pub fn marcar_sessao_invalidada(plataforma: &str) {
    let key = plataforma.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut set) = invalidated_sessions().lock() {
        set.insert(key);
    }
}

fn sessao_esta_invalidada(plataforma: &str) -> bool {
    let key = plataforma.trim().to_ascii_lowercase();
    invalidated_sessions()
        .lock()
        .map(|set| set.contains(&key))
        .unwrap_or(false)
}

/// Diagnostica o estado de sessão do `cookies.txt` em 2 camadas (estrutura + invalidação reativa)
/// SEM expor valores de cookies.
pub fn diagnosticar_sessoes_cookies(base_dir: &Path) -> Vec<CookieSessionStatus> {
    struct PlatformRule {
        nome: &'static str,
        dominios: &'static [&'static str],
        chaves_any: &'static [&'static str],
        chaves_all: &'static [&'static str],
    }

    const RULES: &[PlatformRule] = &[
        PlatformRule {
            nome: "YouTube",
            dominios: &["youtube.com"],
            chaves_any: &["SID", "SAPISID", "LOGIN_INFO"],
            chaves_all: &[],
        },
        PlatformRule {
            nome: "Instagram",
            dominios: &["instagram.com"],
            chaves_any: &["sessionid", "ds_user_id"],
            chaves_all: &[],
        },
        PlatformRule {
            nome: "Facebook",
            dominios: &["facebook.com"],
            chaves_any: &[],
            chaves_all: &["c_user", "xs"],
        },
        PlatformRule {
            nome: "TikTok",
            dominios: &["tiktok.com"],
            chaves_any: &["sessionid"],
            chaves_all: &[],
        },
        PlatformRule {
            nome: "X",
            dominios: &["x.com", "twitter.com"],
            chaves_any: &["auth_token"],
            chaves_all: &[],
        },
        PlatformRule {
            nome: "Vimeo",
            dominios: &["vimeo.com"],
            chaves_any: &["vuid", "vimeo"],
            chaves_all: &[],
        },
    ];

    let cookies_path = base_dir.join("cookies.txt");
    let content = std::fs::read_to_string(&cookies_path).unwrap_or_default();
    let now_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Coleta (dominio_lower, nome_cookie, expirado) sem armazenar o valor do cookie
    let mut entries: Vec<(String, String, bool)> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || (trimmed.starts_with('#') && !trimmed.starts_with("#HttpOnly_")) {
            continue;
        }
        let cleaned = trimmed.strip_prefix("#HttpOnly_").unwrap_or(trimmed);
        let cols: Vec<&str> = cleaned.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0].trim_start_matches('.').to_ascii_lowercase();
        let expiry = cols[4].trim().parse::<i64>().unwrap_or(0);
        let name = cols[5].trim().to_string();
        let value_nonempty = !cols[6].trim().is_empty();
        if name.is_empty() || !value_nonempty {
            continue;
        }
        let expired = expiry > 0 && now_epoch > 0 && expiry < now_epoch;
        entries.push((domain, name, expired));
    }

    let file_missing = content.trim().is_empty();
    let mut out = Vec::with_capacity(RULES.len());

    for rule in RULES {
        if file_missing {
            out.push(CookieSessionStatus {
                plataforma: rule.nome.to_string(),
                status: "sem_sessao".to_string(),
                detalhe: "cookies.txt ausente ou vazio".to_string(),
            });
            continue;
        }

        let domain_entries: Vec<&(String, String, bool)> = entries
            .iter()
            .filter(|(d, _, _)| {
                rule.dominios
                    .iter()
                    .any(|rd| d == rd || d.ends_with(&format!(".{rd}")))
            })
            .collect();

        if domain_entries.is_empty() {
            out.push(CookieSessionStatus {
                plataforma: rule.nome.to_string(),
                status: "sem_sessao".to_string(),
                detalhe: "Nenhum cookie encontrado para este domínio".to_string(),
            });
            continue;
        }

        let has_valid_key = |k: &str| {
            domain_entries
                .iter()
                .any(|(_, name, expired)| name == k && !*expired)
        };
        let has_any_key = |k: &str| domain_entries.iter().any(|(_, name, _)| name == k);

        let present_ok = if !rule.chaves_all.is_empty() {
            rule.chaves_all.iter().all(|k| has_valid_key(k))
        } else {
            rule.chaves_any.iter().any(|k| has_valid_key(k))
        };
        let present_expired = !present_ok
            && if !rule.chaves_all.is_empty() {
                rule.chaves_all.iter().all(|k| has_any_key(k))
            } else {
                rule.chaves_any.iter().any(|k| has_any_key(k))
            };

        if present_ok {
            if sessao_esta_invalidada(rule.nome) {
                out.push(CookieSessionStatus {
                    plataforma: rule.nome.to_string(),
                    status: "expirada".to_string(),
                    detalhe: "Sessão rejeitada pelo servidor — faça login novamente na aba Explorar".to_string(),
                });
            } else {
                out.push(CookieSessionStatus {
                    plataforma: rule.nome.to_string(),
                    status: "ok".to_string(),
                    detalhe: "Cookies de sessão presentes".to_string(),
                });
            }
        } else if present_expired {
            out.push(CookieSessionStatus {
                plataforma: rule.nome.to_string(),
                status: "expirada".to_string(),
                detalhe: "Cookies de sessão expirados — renove na aba Explorar".to_string(),
            });
        } else {
            out.push(CookieSessionStatus {
                plataforma: rule.nome.to_string(),
                status: "anonimo".to_string(),
                detalhe: "Apenas cookies anônimos — faça login na aba Explorar se necessário".to_string(),
            });
        }
    }

    out
}

fn supports_impersonate_chrome() -> bool {
    *IMPERSONATE_CHROME_CACHE.get_or_init(|| {
        let ytdlp_bin = tool_bin_or_name("yt-dlp");
        let mut cmd = std::process::Command::new(&ytdlp_bin);
        cmd.arg("--list-impersonate-targets")
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        configure_std_cmd_flags(&mut cmd);
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return false;
                    }
                    let mut buf = String::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        use std::io::Read;
                        let _ = stdout.read_to_string(&mut buf);
                    }
                    return buf.to_ascii_lowercase().contains("chrome");
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return false,
            }
        }
    })
}

fn ytdlp_update_semaphore() -> &'static Arc<Semaphore> {
    YTDLP_UPDATE_SEM.get_or_init(|| Arc::new(Semaphore::new(1)))
}

fn ytdlp_exec_lock() -> &'static tokio::sync::RwLock<()> {
    YTDLP_EXEC_LOCK.get_or_init(|| tokio::sync::RwLock::new(()))
}

fn ytdlp_last_update_try() -> &'static Mutex<Option<Instant>> {
    YTDLP_LAST_UPDATE_TRY.get_or_init(|| Mutex::new(None))
}

fn ffmpeg_semaphore() -> &'static Arc<Semaphore> {
    FFMPEG_SEM.get_or_init(|| Arc::new(Semaphore::new(1)))
}

fn agy_semaphore() -> &'static Arc<Semaphore> {
    AGY_SEM.get_or_init(|| Arc::new(Semaphore::new(2)))
}

fn title_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    TITLE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone)]
pub enum DownloadError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Cancelled => write!(f, "Download cancelado pelo usuário"),
            DownloadError::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for DownloadError {}

pub type ProgressFn = Arc<dyn Fn(f32, String) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct CookieSource {
    pub cookie_file: Option<PathBuf>,
    pub cookies_from_browser: Option<String>,
}

impl CookieSource {
    pub fn detect(base_dir: &Path, env: &EnvConfig) -> Self {
        if let Some(ref cf) = env.cookies_file {
            let p = PathBuf::from(cf);
            if p.is_file() {
                return Self {
                    cookie_file: Some(p),
                    cookies_from_browser: None,
                };
            }
        }
        let default_cookies = base_dir.join("cookies.txt");
        if default_cookies.is_file() {
            if let Ok(meta) = std::fs::metadata(&default_cookies) {
                if meta.len() > 0 {
                    return Self {
                        cookie_file: Some(default_cookies),
                        cookies_from_browser: None,
                    };
                }
            }
        }
        if let Some(ref browser) = env.cookies_from_browser {
            return Self {
                cookie_file: None,
                cookies_from_browser: Some(browser.clone()),
            };
        }
        Self::default()
    }

    pub fn is_available(&self) -> bool {
        self.cookie_file.is_some() || self.cookies_from_browser.is_some()
    }

    /// Cria uma cópia isolada do `cookies.txt` para evitar que múltiplos `yt-dlp`
    /// concorrentes corrompam ou sobrescrevam o arquivo mestre (ex.: removendo `c_user`/`xs`).
    pub fn snapshot_cookie_file(&self) -> Option<TempCookieGuard> {
        let src = self.cookie_file.as_ref()?;
        let content = std::fs::read(src).ok()?;
        if content.is_empty() {
            return None;
        }
        let tmp_path = std::env::temp_dir().join(format!("lanapp_cookies_{}.txt", uuid::Uuid::new_v4().simple()));
        std::fs::write(&tmp_path, content).ok()?;
        Some(TempCookieGuard(tmp_path))
    }

    pub fn append_args(&self, args: &mut Vec<String>) {
        if let Some(ref path) = self.cookie_file {
            args.push("--cookies".to_string());
            args.push(path.to_string_lossy().into_owned());
        } else if let Some(ref browser) = self.cookies_from_browser {
            args.push("--cookies-from-browser".to_string());
            args.push(browser.clone());
        }
    }
}

pub struct TempCookieGuard(pub PathBuf);

impl Drop for TempCookieGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtdlpAttempt {
    pub use_cookies: bool,
    pub player_client: Option<&'static str>,
    pub format_override: Option<&'static str>,
}

fn contains_age_restriction(low: &str) -> bool {
    low.contains("confirm your age")
        || low.contains("age-restricted")
        || low.contains("age restricted")
}

pub fn montar_tentativas_ytdlp(eh_yt: bool, has_cookies: bool) -> Vec<YtdlpAttempt> {
    let mut attempts = Vec::new();
    if eh_yt && has_cookies {
        attempts.push(YtdlpAttempt {
            use_cookies: true,
            player_client: None,
            format_override: None,
        });
        attempts.push(YtdlpAttempt {
            use_cookies: false,
            player_client: None,
            format_override: None,
        });
    } else {
        attempts.push(YtdlpAttempt {
            use_cookies: false,
            player_client: None,
            format_override: None,
        });
        if has_cookies {
            attempts.push(YtdlpAttempt {
                use_cookies: true,
                player_client: None,
                format_override: None,
            });
        }
    }
    if eh_yt {
        attempts.push(YtdlpAttempt {
            use_cookies: has_cookies,
            player_client: Some("tv,web_safari,web"),
            format_override: None,
        });
        attempts.push(YtdlpAttempt {
            use_cookies: has_cookies,
            player_client: Some("web_safari"),
            format_override: None,
        });
        if has_cookies {
            attempts.push(YtdlpAttempt {
                use_cookies: false,
                player_client: Some("tv,web_safari,web"),
                format_override: None,
            });
        }
        attempts.push(YtdlpAttempt {
            use_cookies: has_cookies,
            player_client: Some("web_embedded"),
            format_override: None,
        });
        attempts.push(YtdlpAttempt {
            use_cookies: has_cookies,
            player_client: None,
            format_override: Some("best"),
        });
    } else if has_cookies {
        attempts.push(YtdlpAttempt {
            use_cookies: has_cookies,
            player_client: None,
            format_override: Some("best"),
        });
        attempts.push(YtdlpAttempt {
            use_cookies: false,
            player_client: None,
            format_override: Some("best"),
        });
    }
    attempts
}

pub fn precisa_retry_extracao(msg: &str) -> bool {
    if precisa_retry_auth(msg) {
        return true;
    }
    let low = msg.to_ascii_lowercase();
    EXTRACTION_RETRY_FLAGS.iter().any(|f| low.contains(f))
}

pub fn erro_elegivel_update_ytdlp(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    if low.contains("private")
        || low.contains("members-only")
        || low.contains("429")
        || low.contains("rate-limit")
        || low.contains("no video found")
        || low.contains("no video could be found")
        || low.contains("there is no video")
        || low.contains("confirm your age")
        || low.contains("only works when logged-in")
    {
        return false;
    }
    EXTRACTION_RETRY_FLAGS.iter().any(|f| low.contains(f))
        || low.contains("sign in")
        || low.contains("confirm you're not a bot")
        || low.contains("confirm you\u{2019}re not a bot")
}

pub fn precisa_retry_auth(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    LOGIN_FLAGS.iter().any(|f| low.contains(f))
        || (low.contains("could not copy") && low.contains("cookie"))
}

pub fn eh_erro_cookie_ou_sessao(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    (low.contains("could not copy") && low.contains("cookie"))
        || low.contains("http error 400")
        || low.contains("http error 401")
}

pub fn traduzir_erro(raw: &str) -> String {
    let msg = raw.to_ascii_lowercase();
    if contains_age_restriction(&msg) {
        return "Conteúdo com restrição de idade — faça login na aba Explorar".to_string();
    }
    if msg.contains("empty media response") {
        return "Instagram retornou resposta vazia — o post pode ter sido removido ou exige login na aba Explorar".to_string();
    }
    if msg.contains("only works when logged-in") {
        return "Este vídeo do Vimeo exige login — entre na sua conta na aba Explorar e tente de novo".to_string();
    }
    if msg.contains("sign in") || msg.contains("bot") || msg.contains("cookies") || msg.contains("login") {
        return "Site exigiu login/verificação — entre na sua conta na aba Explorar e tente de novo".to_string();
    }
    if msg.contains("private") || msg.contains("members-only") || msg.contains("unavailable") {
        return "Vídeo privado, exclusivo para membros ou indisponível".to_string();
    }
    if msg.contains("429") || msg.contains("rate-limit") {
        return "Limite temporário de requisições (429) — aguarde alguns instantes e tente de novo".to_string();
    }
    if msg.contains("403") || msg.contains("401") {
        return "Acesso bloqueado pelo servidor (403/401) — tente via navegador Explorar".to_string();
    }
    if msg.contains("no video could be found")
        || msg.contains("no video found")
        || msg.contains("there is no video")
    {
        return "Nenhum vídeo encontrado nesse link (post sem vídeo ou requer login na aba Explorar)".to_string();
    }
    if msg.contains("requested format is not available") || msg.contains("no formats") {
        return "Formato indisponível — atualize o yt-dlp ou renove os cookies na aba Explorar".to_string();
    }
    if msg.contains("unsupported url") {
        return "URL não suportada pelo extrator".to_string();
    }
    if msg.contains("timed out") || msg.contains("timeout") {
        return "Tempo esgotado na conexão; verifique a internet e tente novamente".to_string();
    }
    let truncated: String = raw.chars().take(110).collect();
    format!("Falha no download: {truncated}")
}

pub(crate) fn configure_cmd_flags(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(PROC_FLAGS);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn configure_ytdlp_env(cmd: &mut Command) {
    cmd.env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
}

fn configure_std_cmd_flags(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(PROC_FLAGS);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn candidate_tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            dirs.push(exe_dir.join("bin"));
            dirs.push(exe_dir.to_path_buf());
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("bin"));
        dirs.push(cwd);
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            dirs.push(dir);
        }
    }

    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
            dirs.push(local.join("LanAPP").join("bin"));

            let winget_pkgs = local.join("Microsoft").join("WinGet").join("Packages");
            if let Ok(entries) = std::fs::read_dir(&winget_pkgs) {
                for entry in entries.flatten() {
                    let pkg_dir = entry.path();
                    if !pkg_dir.is_dir() {
                        continue;
                    }
                    let pkg_name = pkg_dir
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if pkg_name.contains("ffmpeg") || pkg_name.contains("yt-dlp") || pkg_name.contains("ytdlp") {
                        dirs.push(pkg_dir.clone());
                        if let Ok(subentries) = std::fs::read_dir(&pkg_dir) {
                            for sub in subentries.flatten() {
                                let sub_path = sub.path();
                                if sub_path.is_dir() {
                                    dirs.push(sub_path.join("bin"));
                                    dirs.push(sub_path);
                                }
                            }
                        }
                    }
                }
            }

            let py_root = local.join("Programs").join("Python");
            if let Ok(entries) = std::fs::read_dir(&py_root) {
                for entry in entries.flatten() {
                    let scripts = entry.path().join("Scripts");
                    if scripts.is_dir() {
                        dirs.push(scripts);
                    }
                }
            }
        }

        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(profile.join("scoop").join("shims"));
            dirs.push(profile.join(".local").join("bin"));
        }

        if let Some(pf) = std::env::var_os("PROGRAMFILES").map(PathBuf::from) {
            dirs.push(pf.join("nodejs"));
            dirs.push(pf.join("ffmpeg").join("bin"));
        }

        dirs.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin"));
        dirs.push(PathBuf::from(r"C:\ffmpeg\bin"));
    }

    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local").join("bin"));
            dirs.push(home.join(".agy").join("bin"));
        }
        dirs.push(PathBuf::from("/Applications/Antigravity.app/Contents/Resources/bin"));
    }

    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local").join("bin"));
        }
        dirs.push(PathBuf::from("/snap/bin"));
        dirs.push(PathBuf::from("/home/linuxbrew/.linuxbrew/bin"));
    }

    dirs
}

/// Procura um executável em `<exe_dir>/bin`, `<cwd>/bin`, `PATH` e locais padrão do Windows (WinGet, Python, Scoop, Node).
pub fn find_tool_bin(tool: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) && !tool.ends_with(".exe") {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    };

    for dir in candidate_tool_dirs() {
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
        if cfg!(windows) && exe_name != tool {
            let plain = dir.join(tool);
            if plain.is_file() {
                return Some(plain);
            }
        }
    }
    None
}

fn tool_bin_or_name(tool: &str) -> PathBuf {
    find_tool_bin(tool).unwrap_or_else(|| PathBuf::from(tool))
}

fn has_node_runtime() -> bool {
    let node_bin = tool_bin_or_name("node");
    let mut cmd = std::process::Command::new(node_bin);
    cmd.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_std_cmd_flags(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn append_common_ytdlp_args(
    args: &mut Vec<String>,
    cookies: &CookieSource,
    use_cookies: bool,
    player_client: Option<&str>,
    impersonate_chrome: bool,
) {
    args.extend([
        "--concurrent-fragments".to_string(),
        "4".to_string(),
        "--buffer-size".to_string(),
        "256K".to_string(),
        "--no-mtime".to_string(),
        "--retries".to_string(),
        "3".to_string(),
        "--fragment-retries".to_string(),
        "3".to_string(),
        "--socket-timeout".to_string(),
        "20".to_string(),
        "--no-warnings".to_string(),
    ]);

    if let Some(ffmpeg_path) = find_tool_bin("ffmpeg") {
        if let Some(parent) = ffmpeg_path.parent() {
            args.push("--ffmpeg-location".to_string());
            args.push(parent.to_string_lossy().into_owned());
        }
    }

    if has_node_runtime() {
        args.push("--js-runtimes".to_string());
        if let Some(node_path) = find_tool_bin("node") {
            args.push(format!("node:{}", node_path.to_string_lossy()));
        } else {
            args.push("node".to_string());
        }
        args.push("--remote-components".to_string());
        args.push("ejs:github".to_string());
    }

    if use_cookies {
        cookies.append_args(args);
    }

    if let Some(client) = player_client {
        args.push("--extractor-args".to_string());
        args.push(format!("youtube:player-client={client}"));
    }

    if impersonate_chrome {
        args.push("--impersonate".to_string());
        args.push("chrome".to_string());
    }
}

pub fn limpar_temp(base_dir: &Path) {
    let temp_dir = base_dir.join("_temp");
    if !temp_dir.exists() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(&temp_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// Remove apenas caches efêmeros do WebView2 sem tocar em cookies ou sessões logadas.
pub fn limpar_cache_browser(base_dir: &Path) {
    let _ = limpar_dir_caches_browser(base_dir);
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            } else if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn limpar_dir_caches_browser(base_dir: &Path) -> u64 {
    let profile = base_dir.join("browser_profile");
    let mut cache_dirs: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        let eb_root = profile.join("EBWebView");
        let eb_default = eb_root.join("Default");
        cache_dirs.extend([
            eb_default.join("Cache"),
            eb_default.join("Code Cache"),
            eb_default.join("GPUCache"),
            eb_default.join("Media Cache"),
            eb_root.join("GrShaderCache"),
            eb_root.join("ShaderCache"),
        ]);
    }

    #[cfg(not(windows))]
    {
        cache_dirs.extend([
            profile.join("WebKitCache"),
            profile.join("NetworkCache"),
            profile.join("CacheStorage"),
            profile.join("GPUCache"),
            profile.join("Cache"),
            profile.join("Default").join("Cache"),
            profile.join("Default").join("Code Cache"),
        ]);
    }

    let mut freed = 0u64;
    for dir in cache_dirs {
        if dir.is_dir() {
            freed = freed.saturating_add(dir_size_bytes(&dir));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    freed
}

/// Limpa `_temp` + caches efêmeros do WebView2 e retorna o total aproximado de bytes liberados.
pub fn limpar_caches_e_calcular_economia(base_dir: &Path) -> u64 {
    let mut freed = 0u64;
    let temp_dir = base_dir.join("_temp");
    if temp_dir.is_dir() {
        freed = freed.saturating_add(dir_size_bytes(&temp_dir));
        limpar_temp(base_dir);
    }
    freed = freed.saturating_add(limpar_dir_caches_browser(base_dir));
    freed
}

async fn probe_version_line(bin: &Path, arg: &str) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.arg(arg).stdout(Stdio::piped()).stderr(Stdio::null());
    configure_cmd_flags(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn check_system_health(env: &EnvConfig) -> SystemDiagnostics {
    let (agy_ok, agy_detail) = match find_agy_bin(env) {
        Some(bin) => {
            let ver = probe_version_line(&bin, "--version")
                .await
                .unwrap_or_else(|| "instalado".to_string());
            (true, format!("v{ver}"))
        }
        None => (false, "Não encontrado (instale agy CLI)".to_string()),
    };

    let (ytdlp_ok, ytdlp_detail) = match find_tool_bin("yt-dlp") {
        Some(bin) => match probe_version_line(&bin, "--version").await {
            Some(v) => (true, v),
            None => (false, "Executável inválido ou inacessível".to_string()),
        },
        None => {
            #[cfg(target_os = "windows")]
            let hint = "Não encontrado (coloque em bin\\ ou instale via winget)";
            #[cfg(target_os = "macos")]
            let hint = "Não encontrado (instale via brew install yt-dlp)";
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let hint = "Não encontrado (instale via apt/dnf/pacman: yt-dlp)";
            (false, hint.to_string())
        }
    };

    let (ffmpeg_ok, ffmpeg_detail) = match find_tool_bin("ffmpeg") {
        Some(bin) => match probe_version_line(&bin, "-version").await {
            Some(line) => {
                let short = line.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
                (true, short)
            }
            None => (false, "Executável inválido ou inacessível".to_string()),
        },
        None => {
            #[cfg(target_os = "windows")]
            let hint = "Não encontrado (coloque em bin\\ ou instale via winget)";
            #[cfg(target_os = "macos")]
            let hint = "Não encontrado (instale via brew install ffmpeg)";
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let hint = "Não encontrado (instale via apt/dnf/pacman: ffmpeg)";
            (false, hint.to_string())
        }
    };

    let node_ok = has_node_runtime();
    let gpu_encoder = if ffmpeg_ok {
        detect_gpu_encoder().to_string()
    } else {
        "indisponível".to_string()
    };

    SystemDiagnostics {
        agy_ok,
        agy_detail,
        ytdlp_ok,
        ytdlp_detail,
        ffmpeg_ok,
        ffmpeg_detail,
        node_ok,
        gpu_encoder,
    }
}

fn ensure_temp_job_dir(base_dir: &Path) -> anyhow::Result<PathBuf> {
    let root = base_dir.join("_temp");
    std::fs::create_dir_all(&root)?;
    let job_dir = root.join(format!("job_{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&job_dir)?;
    Ok(job_dir)
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn move_file_atomic(src: &Path, dst: &Path) -> anyhow::Result<()> {
    if tokio::fs::rename(src, dst).await.is_ok() {
        return Ok(());
    }
    tokio::fs::copy(src, dst).await?;
    let _ = tokio::fs::remove_file(src).await;
    Ok(())
}

fn unique_output_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let clean_ext = ext.trim_start_matches('.');
    let mut candidate = dir.join(format!("{stem}.{clean_ext}"));
    let mut counter = 2usize;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} {counter}.{clean_ext}"));
        counter += 1;
    }
    candidate
}

/// Detecta e memoriza via `OnceLock` o primeiro encoder H.264 por GPU funcional,
/// com fallback para `libx264`.
pub fn detect_gpu_encoder() -> &'static str {
    GPU_ENCODER_CACHE.get_or_init(|| {
        let ffmpeg_bin = tool_bin_or_name("ffmpeg");
        for &enc in ENCODERS_H264_GPU {
            let mut cmd = std::process::Command::new(&ffmpeg_bin);
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=320x240:d=0.1",
                "-frames:v",
                "1",
                "-c:v",
                enc,
                "-f",
                "null",
                "-",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
            configure_std_cmd_flags(&mut cmd);

            if let Ok(status) = cmd.status() {
                if status.success() {
                    info!("Encoder H.264 selecionado: {enc}");
                    return enc.to_string();
                }
            }
        }
        info!("Encoder H.264 selecionado: libx264 (fallback CPU)");
        "libx264".to_string()
    })
}

pub fn args_encoder_h264(encoder: &str) -> Vec<&'static str> {
    match encoder {
        "h264_amf" => vec![
            "-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "23", "-qp_p", "23",
            "-pix_fmt", "yuv420p",
        ],
        "h264_nvenc" => vec![
            "-c:v", "h264_nvenc", "-preset", "p1", "-cq", "23", "-pix_fmt", "yuv420p",
        ],
        "h264_qsv" => vec![
            "-c:v", "h264_qsv", "-preset", "veryfast", "-global_quality", "23", "-pix_fmt", "yuv420p",
        ],
        "h264_mf" => vec!["-c:v", "h264_mf", "-pix_fmt", "yuv420p"],
        "h264_videotoolbox" => vec!["-c:v", "h264_videotoolbox", "-q:v", "65", "-pix_fmt", "yuv420p"],
        "h264_vaapi" => vec!["-c:v", "h264_vaapi", "-qp", "23", "-pix_fmt", "yuv420p"],
        _ => vec![
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
        ],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mp4Tier {
    Tier1ZeroCopy,
    Tier2AudioOnlyAac,
    Tier3TranscodeGpu,
}

pub fn select_mp4_tier(ext: &str, vcodec: &str, acodec: &str, height: u32) -> Mp4Tier {
    let is_mp4 = ext.eq_ignore_ascii_case("mp4");
    if is_mp4 && vcodec == "h264" && acodec == "aac" && height > 0 && height <= 1080 {
        Mp4Tier::Tier1ZeroCopy
    } else if vcodec == "h264" && height > 0 && height <= 1080 {
        Mp4Tier::Tier2AudioOnlyAac
    } else {
        Mp4Tier::Tier3TranscodeGpu
    }
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    streams: Option<Vec<FfprobeStream>>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    height: Option<u32>,
}

async fn inspecionar_codecs(path: &Path) -> Option<(String, String, u32)> {
    let mut cmd = Command::new(tool_bin_or_name("ffprobe"));
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,height",
        "-of",
        "json",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    configure_cmd_flags(&mut cmd);

    let out = match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            warn!("ffprobe falhou ao executar para '{}': {e}; usando remux/copy seguro", path.display());
            return None;
        }
        Err(_) => {
            warn!("ffprobe atingiu timeout (10s) para '{}'; usando remux/copy seguro", path.display());
            return None;
        }
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let cut: String = err.trim().chars().take(200).collect();
        warn!("ffprobe retornou erro para '{}': {cut}; usando remux/copy seguro", path.display());
        return None;
    }

    let parsed = match serde_json::from_slice::<FfprobeOutput>(&out.stdout) {
        Ok(p) => p,
        Err(e) => {
            warn!("ffprobe retornou JSON inválido para '{}': {e}; usando remux/copy seguro", path.display());
            return None;
        }
    };

    let mut vcodec = String::new();
    let mut acodec = String::new();
    let mut height = 0u32;

    for s in parsed.streams.unwrap_or_default() {
        match s.codec_type.as_deref() {
            Some("video") if vcodec.is_empty() => {
                vcodec = s.codec_name.unwrap_or_default().to_ascii_lowercase();
                height = s.height.unwrap_or(0);
            }
            Some("audio") if acodec.is_empty() => {
                acodec = s.codec_name.unwrap_or_default().to_ascii_lowercase();
            }
            _ => {}
        }
    }

    if vcodec.is_empty() && acodec.is_empty() {
        warn!("ffprobe não encontrou streams em '{}'; usando remux/copy seguro", path.display());
        return None;
    }

    Some((vcodec, acodec, height))
}

async fn run_ffmpeg_serialized(args: &[String], cancel: &AtomicBool) -> Result<(), DownloadError> {
    let _permit = ffmpeg_semaphore()
        .acquire()
        .await
        .map_err(|_| DownloadError::Failed("Semáforo do ffmpeg indisponível".to_string()))?;

    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let mut cmd = Command::new(tool_bin_or_name("ffmpeg"));
    cmd.args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure_cmd_flags(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| {
            warn!("Falha ao executar ffmpeg: {e}");
            DownloadError::Failed(format!("Falha ao iniciar ffmpeg: {e}"))
        })?;

    let stderr = child.stderr.take();
    let stderr_handle = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err);
            let mut line_buf = Vec::new();
            loop {
                line_buf.clear();
                match reader.read_until(b'\n', &mut line_buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        if buf.len() >= MAX_STDERR_BYTES {
                            continue;
                        }
                        let raw = String::from_utf8_lossy(&line_buf);
                        let line = raw.trim_end_matches(['\r', '\n']);
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        let remaining = MAX_STDERR_BYTES.saturating_sub(buf.len());
                        if line.len() <= remaining {
                            buf.push_str(line);
                        } else {
                            let cut: String = line.chars().take(remaining).collect();
                            buf.push_str(&cut);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        buf
    });

    let deadline = Instant::now() + FFMPEG_TIMEOUT;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(DownloadError::Cancelled);
        }
        if Instant::now() >= deadline {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let stderr_text = stderr_handle.await.unwrap_or_default();
            let summary = summarize_stderr(&stderr_text);
            warn!("ffmpeg atingiu timeout (15 min): {summary}");
            return Err(DownloadError::Failed(format!(
                "Conversão ffmpeg excedeu o tempo limite (15 min): {summary}"
            )));
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => tokio::time::sleep(Duration::from_millis(200)).await,
            Err(e) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(DownloadError::Failed(format!("Erro ao aguardar ffmpeg: {e}")));
            }
        }
    };

    let stderr_text = stderr_handle.await.unwrap_or_default();
    if !status.success() {
        let summary = summarize_stderr(&stderr_text);
        warn!("ffmpeg encerrou com status {:?}: {summary}", status.code());
        return Err(DownloadError::Failed(format!(
            "Falha no ffmpeg ({}): {summary}",
            status.code().map(|c| c.to_string()).unwrap_or_else(|| "sinal".to_string())
        )));
    }
    Ok(())
}

fn summarize_stderr(stderr: &str) -> String {
    let tail_lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail_lines.is_empty() {
        return "sem detalhes no stderr".to_string();
    }
    tail_lines.join(" | ").chars().take(240).collect()
}

async fn converter_para_mp3(
    origem: &Path,
    destino_mp3: &Path,
    titulo_tag: Option<&str>,
    bitrate: &str,
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    let br = if bitrate == "320k" { "320k" } else { "192k" };
    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        origem.to_string_lossy().into_owned(),
        "-vn".to_string(),
        "-codec:a".to_string(),
        "libmp3lame".to_string(),
        "-b:a".to_string(),
        br.to_string(),
        "-id3v2_version".to_string(),
        "3".to_string(),
        "-threads".to_string(),
        "2".to_string(),
    ];
    if let Some(tag) = titulo_tag.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((title, artist)) = url_utils::extrair_titulo_artista_par(tag) {
            args.push("-metadata".to_string());
            args.push(format!("title={title}"));
            args.push("-metadata".to_string());
            args.push(format!("artist={artist}"));
        } else {
            args.push("-metadata".to_string());
            args.push(format!("title={tag}"));
        }
    }
    args.push(destino_mp3.to_string_lossy().into_owned());
    run_ffmpeg_serialized(&args, cancel).await?;
    let size = tokio::fs::metadata(destino_mp3)
        .await
        .map(|m| if m.is_file() { m.len() } else { 0 })
        .unwrap_or(0);
    if size < MIN_MEDIA_BYTES {
        return Err(DownloadError::Failed(format!(
            "Arquivo MP3 convertido é inválido ou pequeno demais ({size} bytes)"
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_ytdlp_download(
    target: &str,
    extra_args: &[String],
    cookies: &CookieSource,
    attempt: &YtdlpAttempt,
    impersonate_chrome: bool,
    base_pct: f32,
    span_pct: f32,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> Result<Option<String>, DownloadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let mut extra_args_buf = Vec::new();
    let effective_args: &[String] = if let Some(fmt_override) = attempt.format_override {
        extra_args_buf.reserve(extra_args.len());
        let mut i = 0;
        while i < extra_args.len() {
            if extra_args[i] == "-f" && i + 1 < extra_args.len() {
                extra_args_buf.push("-f".to_string());
                extra_args_buf.push(fmt_override.to_string());
                i += 2;
                continue;
            }
            extra_args_buf.push(extra_args[i].clone());
            i += 1;
        }
        &extra_args_buf
    } else {
        extra_args
    };

    let _cookie_guard = if attempt.use_cookies {
        cookies.snapshot_cookie_file()
    } else {
        None
    };
    let effective_cookies = if let Some(ref g) = _cookie_guard {
        CookieSource {
            cookie_file: Some(g.0.clone()),
            cookies_from_browser: None,
        }
    } else {
        cookies.clone()
    };

    let mut args = Vec::new();
    append_common_ytdlp_args(
        &mut args,
        &effective_cookies,
        attempt.use_cookies,
        attempt.player_client,
        impersonate_chrome,
    );
    args.extend(effective_args.iter().cloned());
    args.extend([
        "--newline".to_string(),
        "--progress".to_string(),
        "--progress-template".to_string(),
        "download:__LANAPP_PROG__:%(progress.downloaded_bytes)s:%(progress.total_bytes)s:%(progress.total_bytes_estimate)s:%(progress._speed_str)s".to_string(),
        "--print".to_string(),
        "after_move:__LANAPP_TITLE__:%(title)s".to_string(),
        target.to_string(),
    ]);

    let _exec_guard = ytdlp_exec_lock().read().await;
    let ytdlp_bin = tool_bin_or_name("yt-dlp");
    let mut cmd = Command::new(&ytdlp_bin);
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_ytdlp_env(&mut cmd);
    configure_cmd_flags(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| DownloadError::Failed(format!(
            "Não foi possível iniciar yt-dlp ({e}). Execute o iniciar.bat ou coloque yt-dlp.exe na pasta bin\\."
        )))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stderr_handle = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err);
            let mut line_buf = Vec::new();
            loop {
                line_buf.clear();
                match reader.read_until(b'\n', &mut line_buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        if buf.len() >= MAX_STDERR_BYTES {
                            continue;
                        }
                        let raw = String::from_utf8_lossy(&line_buf);
                        let line = raw.trim_end_matches(['\r', '\n']);
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        let remaining = MAX_STDERR_BYTES.saturating_sub(buf.len());
                        if line.len() <= remaining {
                            buf.push_str(line);
                        } else {
                            let cut: String = line.chars().take(remaining).collect();
                            buf.push_str(&cut);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        buf
    });

    let mut title_out: Option<String> = None;
    let mut last_activity = Instant::now();

    if let Some(out) = stdout {
        let mut reader = BufReader::new(out);
        let mut line_buf = Vec::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(DownloadError::Cancelled);
            }
            if last_activity.elapsed() >= YTDLP_STALL_TIMEOUT {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(DownloadError::Failed(
                    "Tempo esgotado sem progresso (90s) durante o download".to_string(),
                ));
            }
            match tokio::time::timeout(
                Duration::from_millis(250),
                reader.read_until(b'\n', &mut line_buf),
            )
            .await
            {
                Ok(Ok(0)) => break,
                Ok(Ok(_)) => {
                    last_activity = Instant::now();
                    let raw = String::from_utf8_lossy(&line_buf);
                    let line = raw.trim_end_matches(['\r', '\n']);
                    if let Some(rest) = line.strip_prefix("__LANAPP_TITLE__:") {
                        let t = rest.trim();
                        if !t.is_empty() && t != "NA" {
                            title_out = Some(t.to_string());
                        }
                    } else if let Some(rest) = line.strip_prefix("__LANAPP_PROG__:") {
                        if let Some(cb) = on_progress {
                            let parts: Vec<&str> = rest.splitn(4, ':').collect();
                            if parts.len() >= 3 {
                                let downloaded = parts[0].trim().parse::<f64>().unwrap_or(0.0);
                                let total = parts[1]
                                    .trim()
                                    .parse::<f64>()
                                    .ok()
                                    .filter(|&v| v > 0.0)
                                    .or_else(|| {
                                        parts[2].trim().parse::<f64>().ok().filter(|&v| v > 0.0)
                                    })
                                    .unwrap_or(0.0);
                                let frac = if total > 0.0 {
                                    (downloaded / total).clamp(0.0, 1.0) as f32
                                } else {
                                    0.2
                                };
                                let speed = parts.get(3).map(|s| s.trim()).unwrap_or("");
                                let msg = if !speed.is_empty() && speed != "NA" {
                                    format!("Baixando... {}% ({speed})", (frac * 100.0) as u32)
                                } else {
                                    format!("Baixando... {}%", (frac * 100.0) as u32)
                                };
                                cb(base_pct + frac * span_pct, msg);
                            }
                        }
                    }
                    line_buf.clear();
                }
                Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(DownloadError::Cancelled);
    }

    let status = child
        .wait()
        .await
        .map_err(|e| DownloadError::Failed(format!("Erro ao aguardar yt-dlp: {e}")))?;
    let stderr_text = stderr_handle.await.unwrap_or_default();

    if !status.success() {
        let msg = if stderr_text.trim().is_empty() {
            match status.code() {
                Some(code) => format!("yt-dlp encerrou com código {code} sem detalhes"),
                None => "yt-dlp foi encerrado inesperadamente".to_string(),
            }
        } else {
            stderr_text
        };
        return Err(DownloadError::Failed(msg));
    }

    Ok(title_out)
}

async fn run_ytdlp_json(
    url: &str,
    extra_args: &[String],
    cookies: &CookieSource,
    use_cookies: bool,
) -> Result<Value, String> {
    let _cookie_guard = if use_cookies {
        cookies.snapshot_cookie_file()
    } else {
        None
    };
    let effective_cookies = if let Some(ref g) = _cookie_guard {
        CookieSource {
            cookie_file: Some(g.0.clone()),
            cookies_from_browser: None,
        }
    } else {
        cookies.clone()
    };

    let mut args = Vec::new();
    append_common_ytdlp_args(&mut args, &effective_cookies, use_cookies, None, false);
    args.push("--dump-single-json".to_string());
    args.push("--no-download".to_string());
    args.extend(extra_args.iter().cloned());
    args.push(url.to_string());

    let _exec_guard = ytdlp_exec_lock().read().await;
    let mut cmd = Command::new(tool_bin_or_name("yt-dlp"));
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_ytdlp_env(&mut cmd);
    configure_cmd_flags(&mut cmd);

    let out = tokio::time::timeout(YTDLP_JSON_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("timed out ({}s) ao obter metadados", YTDLP_JSON_TIMEOUT.as_secs()))?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    serde_json::from_slice::<Value>(&out.stdout).map_err(|e| e.to_string())
}

fn is_valid_media_ext(ext: &str) -> bool {
    let low = ext.trim_start_matches('.').to_ascii_lowercase();
    if matches!(low.as_str(), "unknown_video" | "part" | "ytdl" | "tmp") {
        return false;
    }
    VALID_MEDIA_EXTS.contains(&low.as_str())
}

fn clean_tmp_prefix(dir: &Path, prefix: &str) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn find_downloaded_file(dir: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(prefix) {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !is_valid_media_ext(&ext) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.len() >= MIN_MEDIA_BYTES {
                return Some(p);
            }
        }
    }
    None
}

async fn maybe_auto_update_ytdlp(on_progress: Option<&ProgressFn>) -> bool {
    {
        let last = ytdlp_last_update_try().lock().await;
        if let Some(ts) = *last {
            if ts.elapsed() < YTDLP_UPDATE_COOLDOWN {
                return false;
            }
        }
    }

    let Ok(_permit) = ytdlp_update_semaphore().try_acquire() else {
        return false;
    };

    // Evita rodar pip install --upgrade enquanto outros downloads estão usando yt-dlp.exe
    let Ok(_exec_write_guard) = ytdlp_exec_lock().try_write() else {
        return false;
    };

    {
        let mut last = ytdlp_last_update_try().lock().await;
        if let Some(ts) = *last {
            if ts.elapsed() < YTDLP_UPDATE_COOLDOWN {
                return false;
            }
        }
        *last = Some(Instant::now());
    }

    if let Some(cb) = on_progress {
        cb(0.08, "Atualizando yt-dlp automaticamente...".to_string());
    }

    match update_ytdlp().await {
        Ok(msg) => {
            info!("Auto-update yt-dlp: {msg}");
            let low = msg.to_ascii_lowercase();
            !low.contains("up to date") && !low.contains("up-to-date") && !low.contains("already satisfied")
        }
        Err(err) => {
            warn!("Auto-update yt-dlp falhou: {err}");
            false
        }
    }
}

/// Tenta atualizar o `yt-dlp` via `-U` e, se instalado via `pip`, faz fallback para `python -m pip install -U yt-dlp`.
pub async fn update_ytdlp() -> Result<String, String> {
    let ytdlp_bin = tool_bin_or_name("yt-dlp");

    let mut cmd = Command::new(&ytdlp_bin);
    cmd.arg("-U").stdout(Stdio::piped()).stderr(Stdio::piped());
    configure_ytdlp_env(&mut cmd);
    configure_cmd_flags(&mut cmd);

    if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(60), cmd.output()).await {
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let combined = format!("{stdout}\n{stderr}");
        let low = combined.to_ascii_lowercase();
        let installed_via_pip = low.contains("installed yt-dlp with pip")
            || low.contains("use that to update")
            || low.contains("cannot update");

        if out.status.success() && !installed_via_pip {
            return Ok(if stdout.is_empty() { "yt-dlp atualizado".to_string() } else { stdout });
        }
    }

    // Fallback: se yt-dlp está dentro de ...\Scripts\yt-dlp.exe, usa o python.exe irmão
    let py_candidate = ytdlp_bin
        .parent()
        .and_then(|scripts| scripts.parent())
        .map(|py_root| py_root.join("python.exe"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| tool_bin_or_name("python"));

    let mut pip_cmd = Command::new(&py_candidate);
    pip_cmd
        .args(["-m", "pip", "install", "--upgrade", "--quiet", "yt-dlp"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_ytdlp_env(&mut pip_cmd);
    configure_cmd_flags(&mut pip_cmd);

    let out = tokio::time::timeout(Duration::from_secs(90), pip_cmd.output())
        .await
        .map_err(|_| "Tempo esgotado ao atualizar yt-dlp".to_string())?
        .map_err(|e| format!("Falha ao executar pip: {e}"))?;

    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(if stdout.is_empty() { "yt-dlp atualizado via pip".to_string() } else { stdout })
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() { "Não foi possível atualizar o yt-dlp".to_string() } else { stderr })
    }
}

fn instagram_embed_fallback_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !host.contains("instagram.com") && !host.contains("instagr.am") {
        return None;
    }
    let path = parsed.path();
    if path.to_ascii_lowercase().contains("/embed") {
        return None;
    }
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() >= 2 && (segs[0].eq_ignore_ascii_case("reel") || segs[0].eq_ignore_ascii_case("p")) {
        let id = segs[1];
        if !id.is_empty() {
            return Some(format!("https://www.instagram.com/p/{id}/embed/"));
        }
    }
    None
}

fn facebook_mobile_fallback_url(url: &str) -> Option<String> {
    let mut parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !host.contains("facebook.com") || host == "m.facebook.com" {
        return None;
    }
    parsed.set_host(Some("m.facebook.com")).ok()?;
    Some(parsed.to_string())
}

fn eh_no_video_fatal(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    NO_VIDEO_FLAGS.iter().any(|f| low.contains(f))
}

#[allow(clippy::too_many_arguments)]
async fn run_ytdlp_with_fallbacks(
    target: &str,
    tmp_dir: &Path,
    tmp_prefix: &str,
    extra_args: &[String],
    cookies: &CookieSource,
    eh_yt: bool,
    label: &str,
    base_pct: f32,
    span_pct: f32,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> Result<Option<String>, DownloadError> {
    let has_cookies = cookies.is_available();
    let attempts = montar_tentativas_ytdlp(eh_yt, has_cookies);
    let total = attempts.len();
    let mut last_err_msg = String::new();
    let mut tried_with_cookies = false;
    let plataforma = url_utils::identificar_plataforma(target);
    let can_impersonate = !eh_yt && supports_impersonate_chrome();

    for (idx, attempt) in attempts.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        clean_tmp_prefix(tmp_dir, tmp_prefix);
        if attempt.use_cookies {
            tried_with_cookies = true;
        }
        // Usa --impersonate chrome APENAS em retry para não-YouTube quando suportado
        let use_impersonate = !eh_yt && idx > 0 && can_impersonate;
        if idx > 0 {
            if let Some(cb) = on_progress {
                let cli = if use_impersonate {
                    "impersonate chrome"
                } else {
                    attempt.player_client.unwrap_or("padrão")
                };
                cb(
                    base_pct,
                    format!("Tentando método alternativo ({}/{total}, {cli})...", idx + 1),
                );
            }
        }
        match run_ytdlp_download(
            target,
            extra_args,
            cookies,
            attempt,
            use_impersonate,
            base_pct,
            span_pct,
            on_progress,
            cancel,
        )
        .await
        {
            Ok(title) => return Ok(title),
            Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
            Err(DownloadError::Failed(err_msg)) => {
                let low = err_msg.to_ascii_lowercase();
                if attempt.use_cookies && precisa_retry_auth(&err_msg) {
                    marcar_sessao_invalidada(plataforma);
                }
                if eh_no_video_fatal(&err_msg) {
                    last_err_msg = err_msg;
                    info!("Fast-fail {label}: erro definitivo de vídeo ausente/indisponível.");
                    break;
                }
                if contains_age_restriction(&low) && (tried_with_cookies || !has_cookies) {
                    last_err_msg = err_msg;
                    info!("Fast-fail {label}: conteúdo com restrição de idade.");
                    break;
                }
                let can_retry = idx + 1 < total && precisa_retry_extracao(&err_msg);
                last_err_msg = err_msg;
                if can_retry {
                    info!(
                        "Tentativa {label} {}/{total} falhou; tentando estratégia alternativa...",
                        idx + 1
                    );
                    continue;
                }
                break;
            }
        }
    }

    // Fallback Instagram /p/<id>/embed/ quando houver "empty media response"
    if !cancel.load(Ordering::Relaxed)
        && last_err_msg.to_ascii_lowercase().contains("empty media response")
    {
        if let Some(embed_url) = instagram_embed_fallback_url(target) {
            info!("Instagram retornou empty media response; tentando fallback embed: {embed_url}");
            clean_tmp_prefix(tmp_dir, tmp_prefix);
            let embed_attempt = YtdlpAttempt {
                use_cookies: false,
                player_client: None,
                format_override: Some("best"),
            };
            match run_ytdlp_download(
                &embed_url,
                extra_args,
                cookies,
                &embed_attempt,
                can_impersonate,
                base_pct,
                span_pct,
                on_progress,
                cancel,
            )
            .await
            {
                Ok(title) => return Ok(title),
                Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
                Err(DownloadError::Failed(e2)) => {
                    warn!("Fallback Instagram embed também falhou: {e2}");
                }
            }
        }
    }

    // Fallback Facebook m.facebook.com quando as tentativas principais falharem
    if !cancel.load(Ordering::Relaxed) && plataforma == "Facebook" {
        if let Some(mobile_url) = facebook_mobile_fallback_url(target) {
            info!("Facebook falhou; tentando fallback mobile: {mobile_url}");
            clean_tmp_prefix(tmp_dir, tmp_prefix);
            let mobile_attempt = YtdlpAttempt {
                use_cookies: false,
                player_client: None,
                format_override: Some("best"),
            };
            match run_ytdlp_download(
                &mobile_url,
                extra_args,
                cookies,
                &mobile_attempt,
                can_impersonate,
                base_pct,
                span_pct,
                on_progress,
                cancel,
            )
            .await
            {
                Ok(title) => return Ok(title),
                Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
                Err(DownloadError::Failed(e2)) => {
                    warn!("Fallback m.facebook.com também falhou: {e2}");
                }
            }
        }
    }

    // Se todas as estratégias falharam por erro de extração/formato, tenta atualizar o yt-dlp e repetir uma vez
    if !cancel.load(Ordering::Relaxed)
        && erro_elegivel_update_ytdlp(&last_err_msg)
        && maybe_auto_update_ytdlp(on_progress).await
    {
        info!("yt-dlp atualizado; repetindo estratégias principais para {label}...");
        let retry_attempts: Vec<YtdlpAttempt> = attempts.into_iter().take(3).collect();
        for (idx, attempt) in retry_attempts.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            clean_tmp_prefix(tmp_dir, tmp_prefix);
            match run_ytdlp_download(
                target,
                extra_args,
                cookies,
                attempt,
                !eh_yt && idx > 0 && can_impersonate,
                base_pct,
                span_pct,
                on_progress,
                cancel,
            )
            .await
            {
                Ok(title) => return Ok(title),
                Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
                Err(DownloadError::Failed(err_msg)) => {
                    last_err_msg = err_msg;
                    if eh_no_video_fatal(&last_err_msg) {
                        break;
                    }
                    if idx + 1 < retry_attempts.len() && precisa_retry_extracao(&last_err_msg) {
                        continue;
                    }
                    break;
                }
            }
        }
    }

    Err(DownloadError::Failed(last_err_msg))
}

pub async fn baixar_mp3(
    alvo: &str,
    pasta: &Path,
    nome_fallback: &str,
    base_dir: &Path,
    cookies: &CookieSource,
    bitrate: &str,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> Result<Option<PathBuf>, DownloadError> {
    tokio::fs::create_dir_all(pasta)
        .await
        .map_err(|e| DownloadError::Failed(e.to_string()))?;

    let tmp_dir = ensure_temp_job_dir(base_dir)
        .map_err(|e| DownloadError::Failed(e.to_string()))?;
    let _guard = TempDirGuard(tmp_dir.clone());

    let eh_yt = alvo.starts_with("ytsearch") || url_utils::eh_youtube(alvo);
    let outtmpl = tmp_dir.join("dl.%(ext)s").to_string_lossy().into_owned();

    let extra_args = vec![
        "-f".to_string(),
        "bestaudio/best".to_string(),
        "-o".to_string(),
        outtmpl,
        "--no-playlist".to_string(),
        "--quiet".to_string(),
    ];

    let title_from_dl = run_ytdlp_with_fallbacks(
        alvo,
        &tmp_dir,
        "dl.",
        &extra_args,
        cookies,
        eh_yt,
        "MP3",
        0.05,
        0.75,
        on_progress,
        cancel,
    )
    .await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let Some(bruto) = find_downloaded_file(&tmp_dir, "dl.") else {
        return Err(DownloadError::Failed(
            "Nenhum arquivo de áudio válido foi baixado (arquivo ausente, inválido ou menor que 1 KB)".to_string(),
        ));
    };

    if let Some(cb) = on_progress {
        cb(0.82, "Convertendo áudio para MP3...".to_string());
    }

    let is_already_mp3 = bruto
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mp3"))
        .unwrap_or(false);

    let raw_name = if !nome_fallback.trim().is_empty() {
        nome_fallback
    } else {
        title_from_dl.as_deref().unwrap_or("")
    };
    let clean = url_utils::limpar_titulo_midia(raw_name, true);
    let stem = if clean.is_empty() || url_utils::eh_titulo_generico_plataforma(&clean) {
        "musica"
    } else {
        &clean
    };

    let mp3_src = if is_already_mp3 {
        bruto
    } else {
        let mp3_tmp = tmp_dir.join("saida.mp3");
        let tag_opt = if stem != "musica" { Some(stem) } else { None };
        converter_para_mp3(&bruto, &mp3_tmp, tag_opt, bitrate, cancel).await?;
        // Libera imediatamente o arquivo bruto do SSD antes de mover o MP3 final
        let _ = tokio::fs::remove_file(&bruto).await;
        mp3_tmp
    };

    let final_path = unique_output_path(pasta, stem, "mp3");

    move_file_atomic(&mp3_src, &final_path)
        .await
        .map_err(|e| DownloadError::Failed(e.to_string()))?;

    if let Some(cb) = on_progress {
        let fname = final_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("musica.mp3");
        cb(1.0, format!("Salvo: {fname}"));
    }

    Ok(Some(final_path))
}

pub async fn baixar_mp4_universal(
    url: &str,
    pasta: &Path,
    nome_override: &str,
    eh_musica_override: bool,
    max_height: u32,
    base_dir: &Path,
    cookies: &CookieSource,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> Result<Option<PathBuf>, DownloadError> {
    let url_low = url.to_ascii_lowercase();
    if url_low.contains("soundcloud.com") {
        return Err(DownloadError::Failed(
            "SoundCloud é uma plataforma somente de áudio — selecione o modo MP3 para baixar este link.".to_string(),
        ));
    }
    if url_low.contains("tiktok.com") && url_low.contains("/photo/") {
        return Err(DownloadError::Failed(
            "Este link do TikTok é um carrossel de fotos e não contém vídeo para download em MP4.".to_string(),
        ));
    }
    if url_low.contains("kwai.com") {
        return Err(DownloadError::Failed(
            "Kwai ainda nao e suportado pelo motor de download automatico. Use a aba Explorar para abrir o link.".to_string(),
        ));
    }

    tokio::fs::create_dir_all(pasta)
        .await
        .map_err(|e| DownloadError::Failed(e.to_string()))?;

    let tmp_dir = ensure_temp_job_dir(base_dir)
        .map_err(|e| DownloadError::Failed(e.to_string()))?;
    let _guard = TempDirGuard(tmp_dir.clone());

    let eh_yt = url_utils::eh_youtube(url);
    let outtmpl = tmp_dir.join("raw.%(ext)s").to_string_lossy().into_owned();

    let mh = if max_height == 1080 { 1080 } else { 720 };
    let max_width = if mh == 1080 { 1920 } else { 1280 };
    let format_spec = format!(
        "bestvideo[height<={mh}][vcodec^=avc1]+bestaudio[acodec^=mp4a]\
         /bestvideo[height<={mh}][vcodec^=avc1]+bestaudio\
         /best[height<={mh}][vcodec^=avc1]\
         /bestvideo[height<={mh}]+bestaudio\
         /best[height<={mh}]/bestvideo+bestaudio/best"
    );

    let extra_args = vec![
        "-f".to_string(),
        format_spec.to_string(),
        "-o".to_string(),
        outtmpl,
        "--no-playlist".to_string(),
        "--quiet".to_string(),
        "--merge-output-format".to_string(),
        "mp4".to_string(),
    ];

    let title_from_dl = run_ytdlp_with_fallbacks(
        url,
        &tmp_dir,
        "raw.",
        &extra_args,
        cookies,
        eh_yt,
        "MP4",
        0.05,
        0.70,
        on_progress,
        cancel,
    )
    .await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let Some(bruto) = find_downloaded_file(&tmp_dir, "raw.") else {
        return Err(DownloadError::Failed(
            "Nenhum arquivo de vídeo válido foi baixado (arquivo ausente, inválido ou menor que 1 KB)".to_string(),
        ));
    };

    let raw_title = if !nome_override.trim().is_empty() {
        nome_override
    } else {
        title_from_dl.as_deref().unwrap_or("")
    };
    let clean = url_utils::limpar_titulo_midia(raw_title, eh_musica_override);
    let stem = if clean.is_empty() || url_utils::eh_titulo_generico_plataforma(&clean) {
        "video"
    } else {
        &clean
    };
    let final_path = unique_output_path(pasta, stem, "mp4");

    let ext = bruto
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let tier = match inspecionar_codecs(&bruto).await {
        Some((vcodec, acodec, height)) => select_mp4_tier(&ext, &vcodec, &acodec, height),
        // Fallback seguro: tenta remux/cópia de vídeo em vez de forçar transcode pesado na GPU
        None => Mp4Tier::Tier2AudioOnlyAac,
    };

    if tier == Mp4Tier::Tier1ZeroCopy {
        move_file_atomic(&bruto, &final_path)
            .await
            .map_err(|e| DownloadError::Failed(e.to_string()))?;
        if let Some(cb) = on_progress {
            let fname = final_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("video.mp4");
            cb(1.0, format!("Salvo: {fname}"));
        }
        return Ok(Some(final_path));
    }

    let convertido = tmp_dir.join("universal.mp4");
    let mut cmd_args = vec![
        "-y".to_string(),
        "-i".to_string(),
        bruto.to_string_lossy().into_owned(),
    ];

    match tier {
        Mp4Tier::Tier1ZeroCopy => unreachable!(),
        Mp4Tier::Tier2AudioOnlyAac => {
            if let Some(cb) = on_progress {
                cb(
                    0.82,
                    "Otimizando MP4 (cópia de vídeo + áudio AAC)...".to_string(),
                );
            }
            cmd_args.extend([
                "-c:v".to_string(),
                "copy".to_string(),
                "-c:a".to_string(),
                "aac".to_string(),
                "-b:a".to_string(),
                "192k".to_string(),
                "-ar".to_string(),
                "44100".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-movflags".to_string(),
                "+faststart".to_string(),
                "-threads".to_string(),
                "2".to_string(),
                convertido.to_string_lossy().into_owned(),
            ]);
        }
        Mp4Tier::Tier3TranscodeGpu => {
            let encoder = detect_gpu_encoder();
            if let Some(cb) = on_progress {
                cb(
                    0.80,
                    format!("Convertendo vídeo para MP4 universal ({encoder})..."),
                );
            }
            cmd_args.extend(args_encoder_h264(encoder).into_iter().map(String::from));
            cmd_args.extend([
                "-vf".to_string(),
                format!("scale='min({max_width},iw)':-2"),
                "-c:a".to_string(),
                "aac".to_string(),
                "-b:a".to_string(),
                "192k".to_string(),
                "-ar".to_string(),
                "44100".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-movflags".to_string(),
                "+faststart".to_string(),
                "-threads".to_string(),
                "2".to_string(),
                convertido.to_string_lossy().into_owned(),
            ]);
        }
    }

    run_ffmpeg_serialized(&cmd_args, cancel).await?;

    let convertido_size = tokio::fs::metadata(&convertido)
        .await
        .map(|m| if m.is_file() { m.len() } else { 0 })
        .unwrap_or(0);
    if convertido_size < MIN_MEDIA_BYTES {
        return Err(DownloadError::Failed(format!(
            "Arquivo MP4 convertido é inválido ou pequeno demais ({convertido_size} bytes)"
        )));
    }

    // Libera imediatamente o arquivo bruto do SSD após conversão bem-sucedida
    let _ = tokio::fs::remove_file(&bruto).await;

    move_file_atomic(&convertido, &final_path)
        .await
        .map_err(|e| DownloadError::Failed(e.to_string()))?;

    if let Some(cb) = on_progress {
        let fname = final_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4");
        cb(1.0, format!("Salvo: {fname}"));
    }

    Ok(Some(final_path))
}

pub async fn expandir_playlist(
    url: &str,
    limite: Option<usize>,
    cookies: &CookieSource,
) -> anyhow::Result<(String, Vec<String>)> {
    let mut extra = vec![
        "--quiet".to_string(),
        "--flat-playlist".to_string(),
        "--yes-playlist".to_string(),
        "--ignore-errors".to_string(),
    ];
    if let Some(lim) = limite.filter(|&l| l > 0) {
        extra.push("--playlist-end".to_string());
        extra.push(lim.to_string());
    }

    let info = run_ytdlp_json(url, &extra, cookies, cookies.is_available())
        .await
        .map_err(|e| anyhow::anyhow!(e))?;

    let raw_title = info.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let clean_title = url_utils::sanitizar_texto(raw_title);
    let title = if clean_title.is_empty() {
        "Playlist".to_string()
    } else {
        clean_title
    };

    let mut urls = Vec::new();
    let mut vistos = HashSet::new();

    if let Some(entries) = info.get("entries").and_then(|v| v.as_array()) {
        for entry in entries {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let raw_u = obj
                .get("webpage_url")
                .and_then(|v| v.as_str())
                .or_else(|| obj.get("url").and_then(|v| v.as_str()))
                .unwrap_or("");

            let full_u = if !raw_u.is_empty() {
                if raw_u.starts_with("http") {
                    raw_u.to_string()
                } else {
                    format!("https://www.youtube.com/watch?v={raw_u}")
                }
            } else if let Some(id) = obj.get("id").and_then(|v| v.as_str()) {
                format!("https://www.youtube.com/watch?v={id}")
            } else {
                continue;
            };

            if vistos.insert(full_u.clone()) {
                urls.push(full_u);
            }
            if let Some(lim) = limite.filter(|&l| l > 0) {
                if urls.len() >= lim {
                    break;
                }
            }
        }
    }

    Ok((title, urls))
}

fn eh_generico(valor: Option<&str>) -> bool {
    let Some(v) = valor else {
        return true;
    };
    let trimmed = v.trim();
    if trimmed.is_empty() {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    GENERICOS.iter().any(|g| low.contains(g))
}

fn extrair_metadados_musica(info: &Value) -> (Option<String>, Option<String>, String, String) {
    let mut items: Vec<&Value> = vec![info];
    if let Some(entries) = info.get("entries").and_then(|v| v.as_array()) {
        for e in entries {
            if e.is_object() {
                items.push(e);
            }
        }
    }

    let mut track_parcial: Option<String> = None;
    let mut titulos = Vec::new();
    let mut descricoes = Vec::new();

    for item in items {
        let track = item
            .get("track")
            .and_then(|v| v.as_str())
            .or_else(|| item.get("alt_title").and_then(|v| v.as_str()));
        let artist = item
            .get("artist")
            .and_then(|v| v.as_str())
            .or_else(|| item.get("creator").and_then(|v| v.as_str()));

        if !eh_generico(track) && !eh_generico(artist) {
            let t = track.unwrap().trim();
            let a = artist.unwrap().trim();
            let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let desc = item
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            return (Some(format!("{t} - {a}")), None, title, desc);
        }

        if !eh_generico(track) && track_parcial.is_none() {
            track_parcial = Some(track.unwrap().trim().to_string());
        }
        if let Some(t) = item.get("title").and_then(|v| v.as_str()) {
            if !t.is_empty() {
                titulos.push(t.to_string());
            }
        }
        if let Some(d) = item.get("description").and_then(|v| v.as_str()) {
            if !d.is_empty() && !descricoes.contains(&d.to_string()) {
                descricoes.push(d.to_string());
            }
        }
    }

    let titulo = titulos.into_iter().next().unwrap_or_default();
    let descricao = descricoes.join("\n");
    (None, track_parcial, titulo, descricao)
}

pub fn limpar_resposta_agy(bruta: &str) -> Option<String> {
    let last_line = bruta
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .next_back()?;

    let mut texto = last_line
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim()
        .to_string();

    for prefix in [
        "música:",
        "musica:",
        "song:",
        "track:",
        "título:",
        "titulo:",
        "silent thoughts:",
    ] {
        if texto.to_ascii_lowercase().starts_with(prefix) {
            texto = texto[prefix.len()..]
                .trim()
                .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
                .trim()
                .to_string();
        }
    }

    if texto.is_empty()
        || texto.to_ascii_uppercase().contains("DESCONHECIDO")
        || url_utils::eh_titulo_generico_plataforma(&texto)
        || texto.chars().count() > 90
    {
        return None;
    }
    Some(texto)
}

pub fn extrair_texto_resposta_agy(stdout: &str) -> String {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(json) = serde_json::from_str::<Value>(trimmed) {
        for key in ["result", "response", "text", "output", "content", "message"] {
            if let Some(s) = json.get(key).and_then(|v| v.as_str()) {
                if !s.trim().is_empty() {
                    return s.to_string();
                }
            }
        }
        if let Some(s) = json
            .pointer("/candidates/0/content/parts/0/text")
            .and_then(|v| v.as_str())
        {
            return s.to_string();
        }
    }
    trimmed.to_string()
}

/// Localiza o executável `agy` do Antigravity CLI no PATH ou caminhos padrão do Windows.
pub fn find_agy_bin(env: &EnvConfig) -> Option<PathBuf> {
    if let Some(ref custom) = env.agy_bin {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }

    let names = if cfg!(windows) {
        vec!["agy.exe", "agy.cmd", "agy.bat", "agy"]
    } else {
        vec!["agy"]
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in &names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let l = PathBuf::from(local);
            candidates.push(l.join("Programs").join("antigravity").join("bin").join("agy.exe"));
            candidates.push(l.join("Programs").join("antigravity").join("bin").join("agy.cmd"));
            candidates.push(l.join("antigravity").join("bin").join("agy.exe"));
            candidates.push(l.join("agy").join("bin").join("agy.exe"));
            candidates.push(l.join("agy").join("agy.exe"));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let u = PathBuf::from(profile);
            candidates.push(u.join(".local").join("bin").join("agy.exe"));
            candidates.push(u.join(".local").join("bin").join("agy.cmd"));
            candidates.push(u.join(".gemini").join("antigravity").join("bin").join("agy.exe"));
            candidates.push(u.join(".gemini").join("antigravity-cli").join("bin").join("agy.exe"));
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            let a = PathBuf::from(appdata);
            candidates.push(a.join("npm").join("agy.cmd"));
        }
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut candidates = vec![
            PathBuf::from("/opt/homebrew/bin/agy"),
            PathBuf::from("/usr/local/bin/agy"),
            PathBuf::from("/Applications/Antigravity.app/Contents/Resources/bin/agy"),
        ];
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            candidates.push(home.join(".local").join("bin").join("agy"));
            candidates.push(home.join(".agy").join("bin").join("agy"));
            candidates.push(home.join(".gemini").join("antigravity").join("bin").join("agy"));
            candidates.push(home.join(".gemini").join("antigravity-cli").join("bin").join("agy"));
        }
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut candidates = vec![
            PathBuf::from("/usr/local/bin/agy"),
            PathBuf::from("/usr/bin/agy"),
            PathBuf::from("/snap/bin/agy"),
            PathBuf::from("/home/linuxbrew/.linuxbrew/bin/agy"),
        ];
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            candidates.push(home.join(".local").join("bin").join("agy"));
            candidates.push(home.join(".agy").join("bin").join("agy"));
            candidates.push(home.join(".gemini").join("antigravity").join("bin").join("agy"));
            candidates.push(home.join(".gemini").join("antigravity-cli").join("bin").join("agy"));
        }
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    None
}

async fn via_agy(
    env: &EnvConfig,
    model_override: Option<&str>,
    titulo: &str,
    descricao: &str,
    pista_track: Option<&str>,
    cancel: &AtomicBool,
) -> Option<String> {
    if titulo.trim().is_empty()
        && descricao.trim().is_empty()
        && pista_track.unwrap_or("").trim().is_empty()
    {
        return None;
    }

    let Some(agy_bin) = find_agy_bin(env) else {
        warn!("[IA: agy] CLI 'agy' não encontrado. Instale via https://antigravity.google/cli/install.ps1 e faça login.");
        return None;
    };

    let _permit = agy_semaphore().acquire().await.ok()?;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let desc_cut: String = descricao.chars().take(1200).collect();
    let extra_track = pista_track
        .map(|t| format!("\nFaixa parcial nos metadados: {t}"))
        .unwrap_or_default();

    let stdin_payload = format!("Título: {titulo}\nLegenda: {desc_cut}{extra_track}\n");

    let static_prompt = "Analise o título e a legenda enviados em stdin de um post/vídeo. \
        Se houver indicação clara do nome da música, artista ou trecho reconhecível de letra de música, \
        responda APENAS no formato 'Nome da Musica - Artista'. \
        Ignore textos genéricos como 'Video by ...' ou 'Reel by ...'. \
        Se não houver pista confiável da música, responda exatamente 'DESCONHECIDO'. \
        Responda somente com o termo, sem explicações.";

    let mut cmd = Command::new(&agy_bin);
    cmd.args(["-p", static_prompt, "--output-format", "json", "--print-timeout", "30s"]);
    let chosen_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env.agy_model.as_deref());
    if let Some(model) = chosen_model {
        cmd.args(["--model", model]);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_cmd_flags(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            warn!("[IA: agy] Falha ao iniciar '{}': {e}", agy_bin.display());
            return None;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_payload.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf).await;
        }
        buf
    });
    let stderr_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf).await;
        }
        buf
    });

    let wait_res = tokio::select! {
        res = tokio::time::timeout(Duration::from_secs(35), child.wait()) => res,
        _ = async {
            while !cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        } => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return None;
        }
    };

    match wait_res {
        Ok(Ok(status)) if status.success() => {
            let stdout_bytes = stdout_task.await.unwrap_or_default();
            let stdout = String::from_utf8_lossy(&stdout_bytes);
            let extracted = extrair_texto_resposta_agy(&stdout);
            if let Some(termo) = limpar_resposta_agy(&extracted) {
                info!("[IA: agy] Música identificada: {termo}");
                return Some(termo);
            }
            info!("[IA: agy] Retornou DESCONHECIDO.");
            None
        }
        Ok(Ok(status)) => {
            let stderr_bytes = stderr_task.await.unwrap_or_default();
            let err = String::from_utf8_lossy(&stderr_bytes);
            let cut: String = err.chars().take(180).collect();
            warn!("[IA: agy] Encerrou com status {:?}: {cut}", status.code());
            None
        }
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            warn!("[IA: agy] Erro de I/O: {e}");
            None
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            warn!("[IA: agy] Tempo esgotado (35s) aguardando resposta.");
            None
        }
    }
}

fn eh_segmento_metricas_facebook(seg: &str) -> bool {
    let low = seg.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    let has_digit = low.chars().any(|c| c.is_ascii_digit());
    let has_metric_word = [
        "views",
        "view",
        "visualiza",
        "reactions",
        "reaction",
        "reaç",
        "reac",
        "shares",
        "share",
        "compartilha",
        "comments",
        "comment",
        "coment",
        "curtida",
        "likes",
        "like",
    ]
    .iter()
    .any(|w| low.contains(w));
    has_digit && has_metric_word
}

pub fn via_heuristica_legenda(titulo: &str, descricao: &str) -> Option<String> {
    let combined = format!("{titulo}\n{descricao}");
    for linha in combined.lines() {
        let trimmed = linha.trim();
        if trimmed.is_empty() || url_utils::eh_titulo_generico_plataforma(trimmed) {
            continue;
        }
        // Títulos do Facebook geralmente vêm como:
        // "147K views · 3.2K reactions | Musica - Artista | Nome da Página"
        let linha_sem_metricas = if trimmed.contains('|') {
            let parts: Vec<&str> = trimmed
                .split('|')
                .map(str::trim)
                .filter(|p| !p.is_empty() && !eh_segmento_metricas_facebook(p))
                .collect();
            if let Some(best) = parts.iter().find(|p| {
                p.contains(" - ") || p.contains(" — ") || p.contains(" – ")
            }) {
                (*best).to_string()
            } else if !parts.is_empty() {
                parts[0].to_string()
            } else {
                continue;
            }
        } else {
            if eh_segmento_metricas_facebook(trimmed) {
                continue;
            }
            trimmed.to_string()
        };

        let normalized_dash = linha_sem_metricas
            .replace('—', " - ")
            .replace('–', " - ")
            .replace(" | ", " - ");
        if !normalized_dash.contains(" - ")
            || normalized_dash.contains(". ")
            || normalized_dash.contains("! ")
            || normalized_dash.contains("? ")
        {
            continue;
        }
        let cleaned_tokens: Vec<&str> = normalized_dash
            .split_whitespace()
            .filter(|tok| {
                !tok.starts_with("http://")
                    && !tok.starts_with("https://")
                    && !tok.starts_with('#')
                    && !tok.starts_with('@')
            })
            .collect();
        let limpa = url_utils::limpar_titulo_midia(&cleaned_tokens.join(" "), true);
        let len = limpa.chars().count();
        if (6..=80).contains(&len)
            && !url_utils::eh_titulo_generico_plataforma(&limpa)
            && !eh_segmento_metricas_facebook(&limpa)
        {
            info!("[Fallback: Legenda] Termo extraído: {limpa}");
            return Some(limpa);
        }
    }
    None
}

/// Quando um post (ex: Instagram) tem título genérico `"Video by ..."`, extrai a primeira
/// frase limpa da legenda para evitar nomes de arquivo inúteis.
pub fn fallback_titulo_legenda(titulo: &str, descricao: &str) -> Option<String> {
    if !url_utils::eh_titulo_generico_plataforma(titulo) {
        let clean = url_utils::limpar_titulo_midia(titulo, false);
        if !clean.is_empty() && !url_utils::eh_titulo_generico_plataforma(&clean) {
            return Some(clean);
        }
    }
    for linha in descricao.lines() {
        let trimmed = linha.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = trimmed
            .split_whitespace()
            .filter(|tok| {
                !tok.starts_with("http://")
                    && !tok.starts_with("https://")
                    && !tok.starts_with('#')
                    && !tok.starts_with('@')
            })
            .collect();
        let clean = url_utils::limpar_titulo_midia(&tokens.join(" "), false);
        if clean.chars().count() >= 4 && !url_utils::eh_titulo_generico_plataforma(&clean) {
            return Some(clean);
        }
    }
    None
}

async fn extrair_info(url: &str, cookies: &CookieSource) -> Result<Value, String> {
    let base = vec!["--quiet".to_string(), "--no-playlist".to_string()];
    match run_ytdlp_json(url, &base, cookies, cookies.is_available()).await {
        Ok(val) => Ok(val),
        Err(mut err) => {
            if eh_erro_cookie_ou_sessao(&err) && cookies.is_available() {
                warn!("Falha com cookies ({err}); tentando extração sem cookies...");
                match run_ytdlp_json(url, &base, cookies, false).await {
                    Ok(val) => return Ok(val),
                    Err(e2) => err = e2,
                }
            }
            let low = err.to_ascii_lowercase();
            if NO_VIDEO_FLAGS.iter().any(|f| low.contains(f)) {
                info!("Post sem vídeo direto; tentando recuperar legenda/metadados...");
                let mut no_fmt = base;
                no_fmt.push("--ignore-no-formats-error".to_string());
                return run_ytdlp_json(url, &no_fmt, cookies, false).await;
            }
            Err(err)
        }
    }
}

pub fn score_youtube_candidate(duration_sec: u64, title: &str, termo_low: &str) -> (u8, u8) {
    let title_low = title.to_ascii_lowercase();
    let mut penal = 0u8;
    if duration_sec > 0 && !(45..=600).contains(&duration_sec) {
        penal += 2;
    }
    if PENALIZADOS_YT
        .iter()
        .any(|p| title_low.contains(p) && !termo_low.contains(p))
    {
        penal += 3;
    }
    let dur_bucket = if (90..=420).contains(&duration_sec) {
        0
    } else {
        1
    };
    (penal, dur_bucket)
}

async fn escolher_candidatos_youtube(termo: &str, cookies: &CookieSource) -> Vec<String> {
    let extra = vec![
        "--quiet".to_string(),
        "--flat-playlist".to_string(),
        "--no-playlist".to_string(),
    ];
    let query = format!("ytsearch3:{termo}");
    let Ok(res) = run_ytdlp_json(&query, &extra, cookies, false).await else {
        debug!("Busca ytsearch3 falhou; usando ytsearch1.");
        return vec![format!("ytsearch1:{termo}")];
    };

    let Some(entries) = res.get("entries").and_then(|v| v.as_array()) else {
        return vec![format!("ytsearch1:{termo}")];
    };

    let termo_low = termo.to_ascii_lowercase();
    let mut scored: Vec<((u8, u8), String)> = Vec::new();

    for e in entries {
        let raw_u = e
            .get("webpage_url")
            .and_then(|v| v.as_str())
            .or_else(|| e.get("url").and_then(|v| v.as_str()))
            .or_else(|| e.get("id").and_then(|v| v.as_str()))
            .unwrap_or("");
        if raw_u.is_empty() {
            continue;
        }
        let full_u = if raw_u.starts_with("http") {
            raw_u.to_string()
        } else {
            format!("https://www.youtube.com/watch?v={raw_u}")
        };
        let dur = e.get("duration").and_then(|v| v.as_u64()).unwrap_or(0);
        let title = e.get("title").and_then(|v| v.as_str()).unwrap_or("");
        scored.push((score_youtube_candidate(dur, title, &termo_low), full_u));
    }

    if scored.is_empty() {
        return vec![format!("ytsearch1:{termo}")];
    }

    scored.sort_by_key(|(score, _)| *score);
    let mut urls = Vec::new();
    for (_, u) in scored {
        if !urls.contains(&u) {
            urls.push(u);
        }
    }
    urls
}

async fn baixar_mp3_youtube(
    termo: &str,
    pasta: &Path,
    base_dir: &Path,
    cookies: &CookieSource,
    bitrate: &str,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> Result<Option<PathBuf>, DownloadError> {
    let candidates = escolher_candidatos_youtube(termo, cookies).await;
    for candidato in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        match baixar_mp3(
            &candidato,
            pasta,
            termo,
            base_dir,
            cookies,
            bitrate,
            on_progress,
            cancel,
        )
        .await
        {
            Ok(Some(path)) => return Ok(Some(path)),
            Ok(None) => continue,
            Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
            Err(DownloadError::Failed(e)) => {
                warn!("Falha ao baixar candidato '{candidato}' ({e}); tentando próximo...");
            }
        }
    }
    Ok(None)
}

struct IdentificacaoMidia {
    musica: Option<String>,
    titulo_fallback: Option<String>,
}

async fn identificar_musica_nao_youtube(
    url: &str,
    cookies: &CookieSource,
    env: &EnvConfig,
    opts: &DownloadOptions,
    on_progress: Option<&ProgressFn>,
    cancel: &AtomicBool,
) -> IdentificacaoMidia {
    if let Some(cached) = title_cache().lock().await.get(url).cloned() {
        debug!("[Cache RAM] Resultado reaproveitado para {url}");
        return IdentificacaoMidia {
            musica: cached,
            titulo_fallback: None,
        };
    }
    if let Some(ref db) = opts.db {
        if let Some((musica, titulo_fallback)) = db.get_cached_title(url) {
            debug!("[Cache SQLite] Título reaproveitado para {url}");
            if musica.is_some() || titulo_fallback.is_some() {
                title_cache().lock().await.insert(url.to_string(), musica.clone());
                return IdentificacaoMidia {
                    musica,
                    titulo_fallback,
                };
            }
        }
    }

    let info = extrair_info(url, cookies).await.unwrap_or(Value::Null);
    let (musica_meta, track_parcial, titulo, descricao) = extrair_metadados_musica(&info);
    let titulo_fallback = fallback_titulo_legenda(&titulo, &descricao);

    let identified = if let Some(m) = musica_meta {
        info!("[Metadados] Música encontrada: {m}");
        Some(m)
    } else {
        if let Some(cb) = on_progress {
            cb(0.18, "Identificando música via agy...".to_string());
        }
        if let Some(termo) = via_agy(
            env,
            opts.agy_model.as_deref(),
            &titulo,
            &descricao,
            track_parcial.as_deref(),
            cancel,
        )
        .await
        {
            Some(termo)
        } else if let Some(tp) = track_parcial {
            info!("[Metadados parciais] Usando nome da faixa: {tp}");
            Some(tp)
        } else {
            via_heuristica_legenda(&titulo, &descricao)
        }
    };

    {
        let mut cache = title_cache().lock().await;
        if cache.len() >= MAX_TITLE_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(url.to_string(), identified.clone());
    }
    if let Some(ref db) = opts.db {
        db.put_cached_title(url, identified.as_deref(), titulo_fallback.as_deref());
    }

    IdentificacaoMidia {
        musica: identified,
        titulo_fallback,
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn processar_link(
    url: &str,
    pasta: &Path,
    cliente: &str,
    formato: &str,
    fallback_direct_audio: bool,
    base_dir: &Path,
    cookies: &CookieSource,
    http_client: &reqwest::Client,
    env: &EnvConfig,
    opts: &DownloadOptions,
    on_progress: Option<ProgressFn>,
    cancel: Arc<AtomicBool>,
) -> Result<Option<PathBuf>, DownloadError> {
    let fmt = if formato.trim().is_empty() {
        "MP3".to_string()
    } else {
        formato.trim().to_ascii_uppercase()
    };

    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    if let Some(ref cb) = on_progress {
        cb(0.02, "Preparando link...".to_string());
    }

    let url_resolvida = url_utils::resolver_redirecionamento(url, http_client).await;
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let eh_yt = url_utils::eh_youtube(&url_resolvida);

    let result = if fmt == "MP4" {
        let (nome_override, eh_musica_override) = if eh_yt {
            (String::new(), false)
        } else {
            if let Some(ref cb) = on_progress {
                cb(0.06, "Obtendo metadados...".to_string());
            }
            let ident = identificar_musica_nao_youtube(
                &url_resolvida,
                cookies,
                env,
                opts,
                on_progress.as_ref(),
                &cancel,
            )
            .await;
            if let Some(m) = ident.musica {
                (m, true)
            } else {
                (ident.titulo_fallback.unwrap_or_default(), false)
            }
        };
        info!("[{cliente}] Baixando e convertendo MP4 universal ({}p): {url_resolvida}", opts.mp4_max_height);
        baixar_mp4_universal(
            &url_resolvida,
            pasta,
            &nome_override,
            eh_musica_override,
            opts.mp4_max_height,
            base_dir,
            cookies,
            on_progress.as_ref(),
            &cancel,
        )
        .await
    } else if eh_yt {
        info!("[{cliente}] Baixando áudio do YouTube ({}): {url_resolvida}", opts.mp3_bitrate);
        baixar_mp3(
            &url_resolvida,
            pasta,
            "",
            base_dir,
            cookies,
            &opts.mp3_bitrate,
            on_progress.as_ref(),
            &cancel,
        )
        .await
    } else {
        info!("[{cliente}] Analisando vídeo/reel: {url_resolvida}");
        if let Some(ref cb) = on_progress {
            cb(0.10, "Obtendo metadados...".to_string());
        }
        let ident = identificar_musica_nao_youtube(
            &url_resolvida,
            cookies,
            env,
            opts,
            on_progress.as_ref(),
            &cancel,
        )
        .await;
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        if let Some(t) = ident.musica {
            info!("[{cliente}] Buscando no YouTube: {t}");
            if let Some(ref cb) = on_progress {
                cb(0.35, format!("Identificada: {t}"));
            }
            let yt_res = baixar_mp3_youtube(
                &t,
                pasta,
                base_dir,
                cookies,
                &opts.mp3_bitrate,
                on_progress.as_ref(),
                &cancel,
            )
            .await;
            match yt_res {
                Ok(None) if fallback_direct_audio && !cancel.load(Ordering::Relaxed) => {
                    info!("[{cliente}] Não encontrada no YouTube ('{t}'); extraindo áudio direto do vídeo...");
                    if let Some(ref cb) = on_progress {
                        cb(0.35, "Não achou no YouTube — extraindo áudio direto...".to_string());
                    }
                    let fallback_name = ident.titulo_fallback.as_deref().unwrap_or(&t);
                    baixar_mp3(
                        &url_resolvida,
                        pasta,
                        fallback_name,
                        base_dir,
                        cookies,
                        &opts.mp3_bitrate,
                        on_progress.as_ref(),
                        &cancel,
                    )
                    .await
                }
                other => other,
            }
        } else if fallback_direct_audio {
            info!("[{cliente}] Música não identificada; extraindo áudio direto do vídeo...");
            if let Some(ref cb) = on_progress {
                cb(0.35, "Extraindo áudio direto do vídeo...".to_string());
            }
            let fallback_name = ident.titulo_fallback.as_deref().unwrap_or("");
            baixar_mp3(
                &url_resolvida,
                pasta,
                fallback_name,
                base_dir,
                cookies,
                &opts.mp3_bitrate,
                on_progress.as_ref(),
                &cancel,
            )
            .await
        } else {
            warn!("[{cliente}] Música não identificada para {url_resolvida}");
            Ok(None)
        }
    };

    match result {
        Ok(Some(path)) => {
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("arquivo");
            info!("[{cliente}] Download concluído: {fname}");
            Ok(Some(path))
        }
        Ok(None) => {
            warn!("[{cliente}] Nenhum arquivo gerado para {url_resolvida}");
            Ok(None)
        }
        Err(DownloadError::Cancelled) => {
            info!("[{cliente}] Download cancelado pelo usuário: {url}");
            Err(DownloadError::Cancelled)
        }
        Err(DownloadError::Failed(raw)) => {
            let amigavel = traduzir_erro(&raw);
            Err(DownloadError::Failed(amigavel))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_montar_tentativas_ytdlp() {
        let yt_no_cookies = montar_tentativas_ytdlp(true, false);
        assert!(yt_no_cookies.len() >= 5);
        assert_eq!(
            yt_no_cookies[0],
            YtdlpAttempt { use_cookies: false, player_client: None, format_override: None }
        );
        assert!(yt_no_cookies.iter().any(|a| a.player_client == Some("tv,web_safari,web")));
        assert!(yt_no_cookies.iter().any(|a| a.player_client == Some("web_safari")));
        assert!(yt_no_cookies.iter().any(|a| a.format_override == Some("best")));

        let yt_with_cookies = montar_tentativas_ytdlp(true, true);
        assert!(yt_with_cookies.len() >= 7);
        assert!(yt_with_cookies[0].use_cookies);
        assert!(!yt_with_cookies[1].use_cookies);
        assert_eq!(yt_with_cookies[2].player_client, Some("tv,web_safari,web"));
        assert!(yt_with_cookies[2].use_cookies);
        assert!(yt_with_cookies.iter().any(|a| !a.use_cookies && a.player_client == Some("tv,web_safari,web")));
        assert!(yt_with_cookies.iter().any(|a| a.format_override == Some("best")));

        let ig_no_cookies = montar_tentativas_ytdlp(false, false);
        assert_eq!(ig_no_cookies.len(), 1);
        let ig_with_cookies = montar_tentativas_ytdlp(false, true);
        assert_eq!(ig_with_cookies.len(), 4);
        assert!(!ig_with_cookies[0].use_cookies);
        assert!(ig_with_cookies[1].use_cookies);
        assert!(ig_with_cookies[2].use_cookies && ig_with_cookies[2].format_override == Some("best"));
        assert!(!ig_with_cookies[3].use_cookies && ig_with_cookies[3].format_override == Some("best"));
    }

    #[test]
    fn test_select_mp4_tier() {
        assert_eq!(
            select_mp4_tier("mp4", "h264", "aac", 720),
            Mp4Tier::Tier1ZeroCopy
        );
        assert_eq!(
            select_mp4_tier("mp4", "h264", "opus", 1080),
            Mp4Tier::Tier2AudioOnlyAac
        );
        assert_eq!(
            select_mp4_tier("mkv", "h264", "aac", 720),
            Mp4Tier::Tier2AudioOnlyAac
        );
        assert_eq!(
            select_mp4_tier("mp4", "vp9", "opus", 720),
            Mp4Tier::Tier3TranscodeGpu
        );
        assert_eq!(
            select_mp4_tier("mp4", "h264", "aac", 2160),
            Mp4Tier::Tier3TranscodeGpu
        );
    }

    #[test]
    fn test_args_encoder_h264() {
        for enc in [
            "h264_amf",
            "h264_nvenc",
            "h264_qsv",
            "h264_mf",
            "h264_videotoolbox",
            "h264_vaapi",
            "libx264",
        ] {
            let args = args_encoder_h264(enc);
            assert_eq!(args[0], "-c:v");
            assert_eq!(args[1], enc);
            assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]), "missing yuv420p for {enc}");
        }
        let fallback = args_encoder_h264("unknown_encoder");
        assert_eq!(fallback[1], "libx264");
        assert!(fallback.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
    }

    #[test]
    fn test_traduzir_erro_e_retry_flags() {
        assert!(precisa_retry_auth("HTTP Error 403: Forbidden"));
        assert!(precisa_retry_auth("Sign in to confirm you're not a bot"));
        assert!(precisa_retry_auth("Sign in to confirm you\u{2019}re not a bot"));
        assert!(precisa_retry_extracao("ERROR: [youtube] PtxMOL7R8oc: Sign in to confirm you\u{2019}re not a bot"));
        assert!(!precisa_retry_auth("File not found"));

        assert!(traduzir_erro("HTTP Error 429: Too Many Requests").contains("429"));
        assert!(traduzir_erro("Sign in to confirm you're not a bot").contains("login"));
        assert!(traduzir_erro("ERROR: [youtube] 6v8iaDNgP6E: Requested format is not available").contains("Formato indisponível"));
        assert!(precisa_retry_extracao("Requested format is not available"));
        assert!(precisa_retry_extracao("SABR-only streaming experiment"));
        assert_eq!(
            via_heuristica_legenda(
                "147K views · 3.2K reactions | You Are My Light - Caelan Reeve 🤍🕊️ | Caelan ReeveMusic",
                ""
            )
            .as_deref(),
            Some("You Are My Light - Caelan Reeve")
        );
        assert_eq!(
            via_heuristica_legenda("9.6K reactions · 1.2K shares | Musica | Alexsandra Onofre", ""),
            None
        );
        assert!(erro_elegivel_update_ytdlp("Requested format is not available"));
        assert!(erro_elegivel_update_ytdlp("Sign in to confirm you're not a bot"));
        assert!(erro_elegivel_update_ytdlp("Sign in to confirm you\u{2019}re not a bot"));
        assert!(!erro_elegivel_update_ytdlp("Video is private"));
        assert!(!erro_elegivel_update_ytdlp("HTTP Error 429: Too Many Requests"));
        assert!(!erro_elegivel_update_ytdlp("ERROR: [facebook] 123: No video found."));
        assert!(!erro_elegivel_update_ytdlp("ERROR: [facebook] 123: No video could be found in this webpage"));
        assert!(!erro_elegivel_update_ytdlp("Sign in to confirm your age. This video may be inappropriate"));
        assert!(!erro_elegivel_update_ytdlp("This video only works when logged-in"));
        assert!(traduzir_erro("ERROR: [facebook] 123: No video found.").contains("Nenhum vídeo encontrado"));
        assert!(traduzir_erro("ERROR: [facebook] 123: No video could be found in this webpage").contains("Nenhum vídeo encontrado"));

        // "page" contém "age" mas NÃO deve virar erro de restrição de idade
        assert!(!traduzir_erro("HTTP Error 404 on page").to_ascii_lowercase().contains("idade"));
        assert!(!precisa_retry_auth("HTTP Error 404 on page"));

        // "confirm your age" deve ter prioridade sobre "sign in"
        let age_msg = traduzir_erro("Sign in to confirm your age. This video may be inappropriate");
        assert!(age_msg.to_ascii_lowercase().contains("idade"), "got: {age_msg}");

        // Instagram empty media response e Vimeo logged-in
        assert!(traduzir_erro("Instagram sent an empty media response").to_ascii_lowercase().contains("instagram"));
        assert!(traduzir_erro("This video only works when logged-in").to_ascii_lowercase().contains("vimeo"));

        // Formato indisponível sem citar apenas YouTube
        let fmt_msg = traduzir_erro("Requested format is not available");
        assert!(!fmt_msg.contains("YouTube"), "got: {fmt_msg}");

        // EXTRACTION_RETRY_FLAGS não deve conter "no video"
        assert!(!precisa_retry_extracao("No video could be found in this webpage"));
        assert!(!precisa_retry_extracao("There is no video in this post"));
    }

    #[test]
    fn test_find_downloaded_file_strict() {
        let dir = std::env::temp_dir().join(format!("lanapp_test_find_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();

        let unknown = dir.join("dl.unknown_video");
        std::fs::write(&unknown, vec![0u8; 4096]).unwrap();
        assert_eq!(find_downloaded_file(&dir, "dl."), None);
        let _ = std::fs::remove_file(&unknown);

        let tiny_mp4 = dir.join("dl.mp4");
        std::fs::write(&tiny_mp4, vec![0u8; 56]).unwrap();
        assert_eq!(find_downloaded_file(&dir, "dl."), None);
        let _ = std::fs::remove_file(&tiny_mp4);

        let part_file = dir.join("dl.part");
        std::fs::write(&part_file, vec![0u8; 4096]).unwrap();
        assert_eq!(find_downloaded_file(&dir, "dl."), None);
        let _ = std::fs::remove_file(&part_file);

        let valid_mp3 = dir.join("dl.mp3");
        std::fs::write(&valid_mp3, vec![0u8; 2048]).unwrap();
        assert_eq!(find_downloaded_file(&dir, "dl."), Some(valid_mp3.clone()));
        let _ = std::fs::remove_file(&valid_mp3);

        let valid_mp4 = dir.join("dl.mp4");
        std::fs::write(&valid_mp4, vec![0u8; 1024]).unwrap();
        assert_eq!(find_downloaded_file(&dir, "dl."), Some(valid_mp4));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_diagnosticar_sessoes_cookies() {
        let dir = std::env::temp_dir().join(format!("lanapp_test_cookies_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();

        // Sem cookies.txt
        let empty = diagnosticar_sessoes_cookies(&dir);
        assert!(empty.iter().all(|s| s.status == "sem_sessao"));

        // Com cookies sintéticos (sem valores reais)
        let future = 4_102_444_800i64; // ano 2100
        let past = 1_577_836_800i64;   // ano 2020
        let sample = format!(
            "# Netscape HTTP Cookie File\n\
             .youtube.com\tTRUE\t/\tTRUE\t{future}\tSID\tSECRET_YT_VAL\n\
             .instagram.com\tTRUE\t/\tTRUE\t{future}\tcsrftoken\tANON_IG_VAL\n\
             .facebook.com\tTRUE\t/\tTRUE\t{future}\tc_user\t123456\n\
             .facebook.com\tTRUE\t/\tTRUE\t{future}\txs\tSECRET_FB_XS\n\
             .tiktok.com\tTRUE\t/\tTRUE\t{past}\tsessionid\tEXPIRED_TT_VAL\n\
             .vimeo.com\tTRUE\t/\tTRUE\t0\tvuid\tSECRET_VIMEO_VAL\n"
        );
        std::fs::write(dir.join("cookies.txt"), sample).unwrap();

        let status = diagnosticar_sessoes_cookies(&dir);
        let find = |p: &str| status.iter().find(|s| s.plataforma == p).unwrap();

        assert_eq!(find("YouTube").status, "ok");
        assert_eq!(find("Instagram").status, "anonimo");
        assert_eq!(find("Facebook").status, "ok");
        assert_eq!(find("TikTok").status, "expirada");
        assert_eq!(find("X").status, "sem_sessao");
        assert_eq!(find("Vimeo").status, "ok");

        // Nenhum valor de cookie pode vazar em detalhe
        for s in &status {
            assert!(!s.detalhe.contains("SECRET_"));
            assert!(!s.detalhe.contains("ANON_"));
            assert!(!s.detalhe.contains("EXPIRED_"));
        }

        // Invalidação reativa em memória
        marcar_sessao_invalidada("Vimeo");
        let after = diagnosticar_sessoes_cookies(&dir);
        assert_eq!(
            after.iter().find(|s| s.plataforma == "Vimeo").unwrap().status,
            "expirada"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fallback_urls() {
        assert_eq!(
            instagram_embed_fallback_url("https://www.instagram.com/reel/ABC123/?igsh=foo"),
            Some("https://www.instagram.com/p/ABC123/embed/".to_string())
        );
        assert_eq!(
            instagram_embed_fallback_url("https://www.instagram.com/p/XYZ789/"),
            Some("https://www.instagram.com/p/XYZ789/embed/".to_string())
        );
        assert_eq!(
            instagram_embed_fallback_url("https://www.instagram.com/p/XYZ789/embed/"),
            None
        );
        assert_eq!(
            facebook_mobile_fallback_url("https://www.facebook.com/watch/?v=123"),
            Some("https://m.facebook.com/watch/?v=123".to_string())
        );
        assert_eq!(
            facebook_mobile_fallback_url("https://m.facebook.com/watch/?v=123"),
            None
        );
    }

    #[test]
    fn test_heuristica_e_agy_cleanup() {
        assert_eq!(
            via_heuristica_legenda("Video by fulano", "Bohemian Rhapsody - Queen\n#rock"),
            Some("Bohemian Rhapsody - Queen".to_string())
        );
        assert_eq!(
            fallback_titulo_legenda("Video by fulano", "Show incrível na praia ontem #verao"),
            Some("Show incrivel na praia ontem".to_string())
        );
        assert_eq!(
            limpar_resposta_agy("Música: `Shape of You - Ed Sheeran`"),
            Some("Shape of You - Ed Sheeran".to_string())
        );
        assert_eq!(
            extrair_texto_resposta_agy(r#"{"result":"Evidencias - Chitaozinho e Xororo"}"#),
            "Evidencias - Chitaozinho e Xororo"
        );
        assert_eq!(limpar_resposta_agy("Video by fulano"), None);
        assert_eq!(limpar_resposta_agy("DESCONHECIDO"), None);
    }

    #[test]
    fn test_score_youtube_candidate() {
        let good = score_youtube_candidate(210, "Ed Sheeran - Shape of You", "shape of you");
        let bad_react = score_youtube_candidate(210, "Shape of You REACTION", "shape of you");
        let bad_len = score_youtube_candidate(20, "Shape of You clip", "shape of you");
        assert!(good < bad_react);
        assert!(good < bad_len);
    }
}
