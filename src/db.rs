use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

const TITLE_CACHE_TTL_SEC: i64 = 30 * 24 * 60 * 60;
const TITLE_CACHE_MAX_ROWS: i64 = 2000;

fn now_unix_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingQueueRecord {
    pub id: String,
    pub url: String,
    pub pasta: String,
    pub cliente: String,
    pub formato: String,
    pub origem: String,
    pub paused: bool,
}

#[derive(Debug, Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("Falha ao abrir banco SQLite em {}", path.display()))?;
        Self::init_conn(conn)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(conn)
    }

    fn init_conn(conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-4000;
             PRAGMA journal_size_limit=1048576;
             PRAGMA wal_autocheckpoint=200;
             CREATE TABLE IF NOT EXISTS processados (id TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS title_cache (
                 url TEXT PRIMARY KEY,
                 musica TEXT,
                 titulo_fallback TEXT,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS fila_pendente (
                 id TEXT PRIMARY KEY,
                 url TEXT NOT NULL,
                 pasta TEXT NOT NULL,
                 cliente TEXT NOT NULL,
                 formato TEXT NOT NULL,
                 origem TEXT NOT NULL,
                 paused INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS photo_cache (
                 cache_key TEXT PRIMARY KEY,
                 analysis_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        )
        .context("Falha ao inicializar schema/PRAGMAs SQLite")?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Registra o `message_id` na tabela `processados`.
    /// Retorna `true` se o ID já existia (mensagem duplicada).
    pub fn ja_processado(&self, message_id: &str) -> anyhow::Result<bool> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Mutex do banco SQLite envenenado"))?;
        let changed = guard.execute(
            "INSERT OR IGNORE INTO processados (id) VALUES (?1)",
            params![message_id],
        )?;
        Ok(changed == 0)
    }

    pub fn existe(&self, message_id: &str) -> anyhow::Result<bool> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Mutex do banco SQLite envenenado"))?;
        let mut stmt = guard.prepare("SELECT 1 FROM processados WHERE id = ?1 LIMIT 1")?;
        let found = stmt.exists(params![message_id])?;
        Ok(found)
    }

    pub fn count(&self) -> anyhow::Result<i64> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Mutex do banco SQLite envenenado"))?;
        let total: i64 = guard.query_row("SELECT COUNT(*) FROM processados", [], |row| row.get(0))?;
        Ok(total)
    }

    /// Compacta o WAL e libera memória de cache ociosa do SQLite (ótimo para SSD e RAM).
    pub fn checkpoint_and_trim(&self) {
        if let Ok(guard) = self.conn.lock() {
            let cutoff = now_unix_sec() - TITLE_CACHE_TTL_SEC;
            let _ = guard.execute("DELETE FROM title_cache WHERE updated_at < ?1", params![cutoff]);
            let _ = guard.execute("DELETE FROM photo_cache WHERE updated_at < ?1", params![cutoff]);
            let _ = guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;");
        }
    }

    pub fn get_photo_cache(&self, cache_key: &str) -> Option<String> {
        let guard = self.conn.lock().ok()?;
        let cutoff = now_unix_sec() - TITLE_CACHE_TTL_SEC;
        guard
            .query_row(
                "SELECT analysis_json FROM photo_cache WHERE cache_key = ?1 AND updated_at >= ?2 LIMIT 1",
                params![cache_key, cutoff],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn put_photo_cache(&self, cache_key: &str, analysis_json: &str) {
        if let Ok(guard) = self.conn.lock() {
            let ts = now_unix_sec();
            let _ = guard.execute(
                "INSERT INTO photo_cache (cache_key, analysis_json, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(cache_key) DO UPDATE SET
                   analysis_json = excluded.analysis_json,
                   updated_at = excluded.updated_at",
                params![cache_key, analysis_json, ts],
            );
            let total: i64 = guard
                .query_row("SELECT COUNT(*) FROM photo_cache", [], |r| r.get(0))
                .unwrap_or(0);
            if total > TITLE_CACHE_MAX_ROWS {
                let excess = total - TITLE_CACHE_MAX_ROWS;
                let _ = guard.execute(
                    "DELETE FROM photo_cache WHERE cache_key IN (SELECT cache_key FROM photo_cache ORDER BY updated_at ASC LIMIT ?1)",
                    params![excess],
                );
            }
        }
    }

    pub fn get_cached_title(&self, url: &str) -> Option<(Option<String>, Option<String>)> {
        let guard = self.conn.lock().ok()?;
        let cutoff = now_unix_sec() - TITLE_CACHE_TTL_SEC;
        guard
            .query_row(
                "SELECT musica, titulo_fallback FROM title_cache WHERE url = ?1 AND updated_at >= ?2 LIMIT 1",
                params![url, cutoff],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn put_cached_title(&self, url: &str, musica: Option<&str>, titulo_fallback: Option<&str>) {
        if let Ok(guard) = self.conn.lock() {
            let ts = now_unix_sec();
            let _ = guard.execute(
                "INSERT INTO title_cache (url, musica, titulo_fallback, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET
                   musica = excluded.musica,
                   titulo_fallback = excluded.titulo_fallback,
                   updated_at = excluded.updated_at",
                params![url, musica, titulo_fallback, ts],
            );
            let total: i64 = guard
                .query_row("SELECT COUNT(*) FROM title_cache", [], |r| r.get(0))
                .unwrap_or(0);
            if total > TITLE_CACHE_MAX_ROWS {
                let excess = total - TITLE_CACHE_MAX_ROWS;
                let _ = guard.execute(
                    "DELETE FROM title_cache WHERE url IN (SELECT url FROM title_cache ORDER BY updated_at ASC LIMIT ?1)",
                    params![excess],
                );
            }
        }
    }

    pub fn save_pending_item(&self, rec: &PendingQueueRecord) {
        if let Ok(guard) = self.conn.lock() {
            let ts = now_unix_sec();
            let _ = guard.execute(
                "INSERT INTO fila_pendente (id, url, pasta, cliente, formato, origem, paused, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                   paused = excluded.paused",
                params![
                    rec.id,
                    rec.url,
                    rec.pasta,
                    rec.cliente,
                    rec.formato,
                    rec.origem,
                    if rec.paused { 1i64 } else { 0i64 },
                    ts
                ],
            );
        }
    }

    pub fn set_pending_paused(&self, id: &str, paused: bool) {
        if let Ok(guard) = self.conn.lock() {
            let _ = guard.execute(
                "UPDATE fila_pendente SET paused = ?2 WHERE id = ?1",
                params![id, if paused { 1i64 } else { 0i64 }],
            );
        }
    }

    pub fn remove_pending_item(&self, id: &str) {
        if let Ok(guard) = self.conn.lock() {
            let _ = guard.execute("DELETE FROM fila_pendente WHERE id = ?1", params![id]);
        }
    }

    pub fn load_pending_items(&self) -> Vec<PendingQueueRecord> {
        let Ok(guard) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = guard.prepare(
            "SELECT id, url, pasta, cliente, formato, origem, paused FROM fila_pendente ORDER BY created_at ASC",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |row| {
            Ok(PendingQueueRecord {
                id: row.get(0)?,
                url: row.get(1)?,
                pasta: row.get(2)?,
                cliente: row.get(3)?,
                formato: row.get(4)?,
                origem: row.get(5)?,
                paused: row.get::<_, i64>(6)? != 0,
            })
        })
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deduplicacao_in_memory() {
        let db = Database::open_in_memory().unwrap();
        assert!(!db.ja_processado("wamid.123").unwrap());
        assert!(db.ja_processado("wamid.123").unwrap());
        assert!(!db.ja_processado("wamid.456").unwrap());
        assert!(db.existe("wamid.123").unwrap());
        assert_eq!(db.count().unwrap(), 2);
    }

    #[test]
    fn test_wal_e_persistencia_arquivo() {
        let dir = std::env::temp_dir().join("webhook_musicas_db_test");
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("processados.db");

        {
            let db = Database::open(&db_path).unwrap();
            let mode: String = db
                .conn
                .lock()
                .unwrap()
                .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode.to_lowercase(), "wal");
            assert!(!db.ja_processado("msg-1").unwrap());
        }

        {
            let db2 = Database::open(&db_path).unwrap();
            assert!(db2.ja_processado("msg-1").unwrap());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_title_cache_e_fila_pendente() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.get_cached_title("https://instagram.com/reel/abc").is_none());
        db.put_cached_title(
            "https://instagram.com/reel/abc",
            Some("Evidencias - Chitaozinho e Xororo"),
            Some("Fallback"),
        );
        let hit = db.get_cached_title("https://instagram.com/reel/abc").unwrap();
        assert_eq!(hit.0.as_deref(), Some("Evidencias - Chitaozinho e Xororo"));
        assert_eq!(hit.1.as_deref(), Some("Fallback"));

        let rec = PendingQueueRecord {
            id: "abc123".to_string(),
            url: "https://youtu.be/xyz".to_string(),
            pasta: "clientes/Joao".to_string(),
            cliente: "Joao".to_string(),
            formato: "MP3".to_string(),
            origem: "manual".to_string(),
            paused: false,
        };
        db.save_pending_item(&rec);
        db.set_pending_paused("abc123", true);
        let loaded = db.load_pending_items();
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].paused);
        db.remove_pending_item("abc123");
        assert!(db.load_pending_items().is_empty());

        assert!(db.get_photo_cache("sha256:v1:3x4:print_sharp").is_none());
        db.put_photo_cache("sha256:v1:3x4:print_sharp", r#"{"exposure_ev":0.2}"#);
        assert_eq!(
            db.get_photo_cache("sha256:v1:3x4:print_sharp").as_deref(),
            Some(r#"{"exposure_ev":0.2}"#)
        );
    }
}
