use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub clipboard_mode: String,
    pub quick_download_dir: String,
    pub clients_dir: String,
    pub default_quick_format: String,
    pub popup_timeout_sec: u64,
    pub close_to_tray: bool,
    pub fallback_direct_audio: bool,
    pub max_concurrent_downloads: usize,
    pub theme: String,
    pub mp3_bitrate: String,
    pub mp4_max_height: u32,
    pub agy_model: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let base = default_base_dir();
        Self::default_with_base(&base)
    }
}

impl AppConfig {
    pub fn default_with_base(base: &Path) -> Self {
        let output_dir_env = std::env::var("OUTPUT_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "./clientes".to_string());

        let clients_path = {
            let p = PathBuf::from(&output_dir_env);
            if p.is_absolute() {
                p
            } else {
                base.join(p)
            }
        };

        Self {
            clipboard_mode: "popup".to_string(),
            quick_download_dir: base.join("downloads_rapidos").to_string_lossy().into_owned(),
            clients_dir: clients_path.to_string_lossy().into_owned(),
            default_quick_format: "MP3".to_string(),
            popup_timeout_sec: 8,
            close_to_tray: true,
            fallback_direct_audio: true,
            max_concurrent_downloads: 2,
            theme: "light".to_string(),
            mp3_bitrate: "192k".to_string(),
            mp4_max_height: 720,
            agy_model: String::new(),
        }
    }

    pub fn normalize(&mut self) {
        match self.clipboard_mode.as_str() {
            "popup" | "silent" | "off" => {}
            _ => self.clipboard_mode = "popup".to_string(),
        }
        let fmt = self.default_quick_format.to_uppercase();
        if fmt == "MP3" || fmt == "MP4" {
            self.default_quick_format = fmt;
        } else {
            self.default_quick_format = "MP3".to_string();
        }
        self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 3);
        self.popup_timeout_sec = self.popup_timeout_sec.clamp(3, 30);
        if self.theme != "dark" {
            self.theme = "light".to_string();
        }
        if self.mp3_bitrate != "320k" {
            self.mp3_bitrate = "192k".to_string();
        }
        if self.mp4_max_height != 1080 {
            self.mp4_max_height = 720;
        }
        self.agy_model = self.agy_model.trim().to_string();
    }

    pub fn load(path: &Path, base: &Path) -> Self {
        let mut cfg = Self::default_with_base(base);
        if path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(path) {
                if let Ok(parsed) = serde_json::from_str::<AppConfig>(&raw) {
                    cfg = parsed;
                } else if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    cfg.apply_patch(Value::Object(map));
                }
            }
        }
        cfg.normalize();
        cfg
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let mut cloned = self.clone();
        cloned.normalize();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("Falha ao criar pasta de config: {}", parent.display()))?;
            }
        }
        let json = serde_json::to_string_pretty(&cloned)?;
        std::fs::write(path, json)
            .with_context(|| format!("Falha ao salvar config em {}", path.display()))?;
        Ok(())
    }

    pub fn apply_patch(&mut self, patch: Value) {
        let Some(obj) = patch.as_object() else {
            return;
        };
        if let Some(v) = obj.get("clipboard_mode").and_then(|v| v.as_str()) {
            self.clipboard_mode = v.to_string();
        }
        if let Some(v) = obj.get("quick_download_dir").and_then(|v| v.as_str()) {
            self.quick_download_dir = v.to_string();
        }
        if let Some(v) = obj.get("clients_dir").and_then(|v| v.as_str()) {
            self.clients_dir = v.to_string();
        }
        if let Some(v) = obj.get("default_quick_format").and_then(|v| v.as_str()) {
            self.default_quick_format = v.to_string();
        }
        if let Some(v) = obj.get("popup_timeout_sec").and_then(|v| v.as_u64()) {
            self.popup_timeout_sec = v;
        }
        if let Some(v) = obj.get("close_to_tray").and_then(|v| v.as_bool()) {
            self.close_to_tray = v;
        }
        if let Some(v) = obj.get("fallback_direct_audio").and_then(|v| v.as_bool()) {
            self.fallback_direct_audio = v;
        }
        if let Some(v) = obj.get("max_concurrent_downloads").and_then(|v| v.as_u64()) {
            self.max_concurrent_downloads = v as usize;
        }
        if let Some(v) = obj.get("theme").and_then(|v| v.as_str()) {
            self.theme = v.to_string();
        }
        if let Some(v) = obj.get("mp3_bitrate").and_then(|v| v.as_str()) {
            self.mp3_bitrate = v.to_string();
        }
        if let Some(v) = obj.get("mp4_max_height").and_then(|v| v.as_u64()) {
            self.mp4_max_height = v as u32;
        }
        if let Some(v) = obj.get("agy_model").and_then(|v| v.as_str()) {
            self.agy_model = v.to_string();
        }
        self.normalize();
    }

    pub fn quick_dir(&self, base: &Path) -> anyhow::Result<PathBuf> {
        resolve_dir(&self.quick_download_dir, &base.join("downloads_rapidos"), base)
    }

    pub fn clients_dir_path(&self, base: &Path) -> anyhow::Result<PathBuf> {
        resolve_dir(&self.clients_dir, &base.join("clientes"), base)
    }
}

fn resolve_dir(raw: &str, fallback: &Path, base: &Path) -> anyhow::Result<PathBuf> {
    let trimmed = raw.trim();
    let mut p = if trimmed.is_empty() {
        fallback.to_path_buf()
    } else {
        PathBuf::from(trimmed)
    };
    if !p.is_absolute() {
        p = base.join(p);
    }
    std::fs::create_dir_all(&p)
        .with_context(|| format!("Falha ao criar diretório {}", p.display()))?;
    Ok(p)
}

pub fn default_base_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[derive(Debug, Clone)]
pub struct EnvConfig {
    pub port: u16,
    pub verify_token: Option<String>,
    pub whatsapp_token: Option<String>,
    pub phone_number_id: Option<String>,
    pub base_url: Option<String>,
    pub gemini_api_key: Option<String>,
    pub agy_bin: Option<String>,
    pub agy_model: Option<String>,
    pub cookies_file: Option<String>,
    pub cookies_from_browser: Option<String>,
}

impl EnvConfig {
    pub fn load_from_env(env_path: Option<&Path>) -> Self {
        if let Some(p) = env_path {
            if p.is_file() {
                let _ = dotenvy::from_path(p);
            }
        } else {
            let _ = dotenvy::dotenv();
        }

        let port = std::env::var("PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(8000);

        Self {
            port,
            verify_token: non_empty_env("VERIFY_TOKEN"),
            whatsapp_token: non_empty_env("WHATSAPP_TOKEN"),
            phone_number_id: non_empty_env("PHONE_NUMBER_ID"),
            base_url: non_empty_env("BASE_URL"),
            gemini_api_key: non_empty_env("GEMINI_API_KEY"),
            agy_bin: non_empty_env("AGY_BIN"),
            agy_model: non_empty_env("AGY_MODEL"),
            cookies_file: non_empty_env("COOKIES_FILE"),
            cookies_from_browser: non_empty_env("COOKIES_FROM_BROWSER"),
        }
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_clamps_and_validates() {
        let base = std::env::temp_dir().join("webhook_musicas_cfg_test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let cfg_path = base.join("config.json");

        std::fs::write(
            &cfg_path,
            r#"{
                "clipboard_mode": "invalid",
                "default_quick_format": "wav",
                "popup_timeout_sec": 999,
                "max_concurrent_downloads": 0,
                "close_to_tray": false
            }"#,
        )
        .unwrap();

        let mut cfg = AppConfig::load(&cfg_path, &base);
        assert_eq!(cfg.clipboard_mode, "popup");
        assert_eq!(cfg.default_quick_format, "MP3");
        assert_eq!(cfg.popup_timeout_sec, 30);
        assert_eq!(cfg.max_concurrent_downloads, 1);
        assert!(!cfg.close_to_tray);
        assert_eq!(cfg.theme, "light");
        assert_eq!(cfg.mp3_bitrate, "192k");
        assert_eq!(cfg.mp4_max_height, 720);

        cfg.apply_patch(serde_json::json!({
            "theme": "dark",
            "mp3_bitrate": "320k",
            "mp4_max_height": 1080,
            "agy_model": "gemini-3.1-pro"
        }));
        assert_eq!(cfg.theme, "dark");
        assert_eq!(cfg.mp3_bitrate, "320k");
        assert_eq!(cfg.mp4_max_height, 1080);
        assert_eq!(cfg.agy_model, "gemini-3.1-pro");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn config_save_and_reload_roundtrip() {
        let base = std::env::temp_dir().join("webhook_musicas_cfg_roundtrip");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let cfg_path = base.join("config.json");

        let mut cfg = AppConfig::default_with_base(&base);
        cfg.clipboard_mode = "silent".to_string();
        cfg.default_quick_format = "MP4".to_string();
        cfg.max_concurrent_downloads = 3;
        cfg.save(&cfg_path).unwrap();

        let loaded = AppConfig::load(&cfg_path, &base);
        assert_eq!(loaded, cfg);

        let _ = std::fs::remove_dir_all(&base);
    }
}
