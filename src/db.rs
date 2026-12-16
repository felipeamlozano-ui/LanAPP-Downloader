use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Context;
use rusqlite::{params, Connection};

#[derive(Clone)]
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
             CREATE TABLE IF NOT EXISTS processados (id TEXT PRIMARY KEY);",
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
}
