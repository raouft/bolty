use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

pub struct DeviceRow {
    pub id: String,
    pub push_endpoint: Option<String>,
}

/// Oldest devices beyond this per account are evicted on registration.
const MAX_DEVICES_PER_EMAIL: i64 = 10;
/// Oldest tracked mail beyond this per account stops being tracked.
const MAX_PIXELS_PER_EMAIL: i64 = 20_000;
const MAX_OPENS_PER_PIXEL: i64 = 100;
/// Loads closer together than this are one open: clients often fetch a picture twice.
const OPEN_GAP_SECS: i64 = 30;
const OPENS_PAGE: i64 = 500;

pub struct OpenRow {
    pub id: i64,
    pub token_hash: String,
    pub at: i64,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS devices (
                 id TEXT PRIMARY KEY,
                 email_hash BLOB NOT NULL,
                 secret_hash BLOB NOT NULL,
                 push_endpoint TEXT,
                 seen_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS devices_email_hash ON devices (email_hash);
             -- Mail sent with view tracking: a hash of its pixel's token and whose it is.
             CREATE TABLE IF NOT EXISTS pixels (
                 token_hash TEXT PRIMARY KEY,
                 email_hash BLOB NOT NULL,
                 created_at INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS pixels_email_hash ON pixels (email_hash, created_at);
             CREATE TABLE IF NOT EXISTS opens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 token_hash TEXT NOT NULL REFERENCES pixels(token_hash) ON DELETE CASCADE,
                 email_hash BLOB NOT NULL,
                 at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS opens_email_hash ON opens (email_hash, id);
             CREATE INDEX IF NOT EXISTS opens_token ON opens (token_hash, at);
             PRAGMA foreign_keys = ON;",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T> {
        let conn = self.conn.clone();
        Ok(tokio::task::spawn_blocking(move || f(&conn.lock().unwrap())).await??)
    }

    pub async fn insert(
        &self,
        id: String,
        email_hash: Vec<u8>,
        secret_hash: Vec<u8>,
        push_endpoint: Option<String>,
        now: i64,
    ) -> Result<()> {
        self.call(move |c| {
            let tx = c.unchecked_transaction()?;
            if let Some(endpoint) = &push_endpoint {
                tx.execute(
                    "DELETE FROM devices WHERE email_hash = ?1 AND push_endpoint = ?2",
                    params![email_hash, endpoint],
                )?;
            }
            tx.execute(
                "INSERT INTO devices (id, email_hash, secret_hash, push_endpoint, seen_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, email_hash, secret_hash, push_endpoint, now],
            )?;
            tx.execute(
                "DELETE FROM devices WHERE email_hash = ?1 AND id NOT IN
                 (SELECT id FROM devices WHERE email_hash = ?1 ORDER BY seen_at DESC, rowid DESC LIMIT ?2)",
                params![email_hash, MAX_DEVICES_PER_EMAIL],
            )?;
            tx.commit()
        })
        .await?;
        Ok(())
    }

    pub async fn secret_hash(&self, id: String) -> Result<Option<Vec<u8>>> {
        self.call(move |c| {
            c.query_row(
                "SELECT secret_hash FROM devices WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
        })
        .await
    }

    pub async fn touch(&self, id: String, now: i64) -> Result<()> {
        self.call(move |c| {
            c.execute(
                "UPDATE devices SET seen_at = ?2 WHERE id = ?1",
                params![id, now],
            )
        })
        .await?;
        Ok(())
    }

    pub async fn set_push_endpoint(
        &self,
        id: String,
        endpoint: Option<String>,
        now: i64,
    ) -> Result<()> {
        self.call(move |c| {
            c.execute(
                "UPDATE devices SET push_endpoint = ?2, seen_at = ?3 WHERE id = ?1",
                params![id, endpoint, now],
            )
        })
        .await?;
        Ok(())
    }

    /// Only clears the endpoint if the device hasn't replaced it meanwhile.
    pub async fn drop_push_endpoint(&self, id: String, endpoint: String) -> Result<()> {
        self.call(move |c| {
            c.execute(
                "UPDATE devices SET push_endpoint = NULL WHERE id = ?1 AND push_endpoint = ?2",
                params![id, endpoint],
            )
        })
        .await?;
        Ok(())
    }

    pub async fn delete(&self, id: String) -> Result<()> {
        self.call(move |c| c.execute("DELETE FROM devices WHERE id = ?1", [id]))
            .await?;
        Ok(())
    }

    pub async fn devices_for(&self, email_hash: Vec<u8>) -> Result<Vec<DeviceRow>> {
        self.call(move |c| {
            c.prepare_cached("SELECT id, push_endpoint FROM devices WHERE email_hash = ?1")?
                .query_map([email_hash], |row| {
                    Ok(DeviceRow {
                        id: row.get(0)?,
                        push_endpoint: row.get(1)?,
                    })
                })?
                .collect()
        })
        .await
    }

    pub async fn email_hash(&self, device_id: String) -> Result<Option<Vec<u8>>> {
        self.call(move |c| {
            c.query_row(
                "SELECT email_hash FROM devices WHERE id = ?1",
                [device_id],
                |row| row.get(0),
            )
            .optional()
        })
        .await
    }

    pub async fn insert_pixel(
        &self,
        token_hash: String,
        email_hash: Vec<u8>,
        now: i64,
    ) -> Result<()> {
        self.call(move |c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT OR IGNORE INTO pixels (token_hash, email_hash, created_at) VALUES (?1, ?2, ?3)",
                params![token_hash, email_hash, now],
            )?;
            tx.execute(
                "DELETE FROM pixels WHERE token_hash IN (SELECT token_hash FROM pixels WHERE email_hash = ?1
                 ORDER BY created_at DESC LIMIT -1 OFFSET ?2)",
                params![email_hash, MAX_PIXELS_PER_EMAIL],
            )?;
            tx.commit()
        })
        .await
    }

    /// Records an open and returns whose mail it was, or None if it isn't tracked, was just
    /// counted or has been opened too often.
    pub async fn record_open(&self, token_hash: String, now: i64) -> Result<Option<Vec<u8>>> {
        self.call(move |c| {
            c.query_row(
                "INSERT INTO opens (token_hash, email_hash, at)
                 SELECT p.token_hash, p.email_hash, ?2 FROM pixels p WHERE p.token_hash = ?1
                   AND NOT EXISTS (SELECT 1 FROM opens o WHERE o.token_hash = ?1 AND o.at > ?2 - ?3)
                   AND (SELECT COUNT(*) FROM opens o WHERE o.token_hash = ?1) < ?4
                 RETURNING email_hash",
                params![token_hash, now, OPEN_GAP_SECS, MAX_OPENS_PER_PIXEL],
                |row| row.get(0),
            )
            .optional()
        })
        .await
    }

    pub async fn opens_after(&self, email_hash: Vec<u8>, after: i64) -> Result<Vec<OpenRow>> {
        self.call(move |c| {
            c.prepare_cached(
                "SELECT id, token_hash, at FROM opens WHERE email_hash = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
            )?
            .query_map(params![email_hash, after, OPENS_PAGE], |row| {
                Ok(OpenRow {
                    id: row.get(0)?,
                    token_hash: row.get(1)?,
                    at: row.get(2)?,
                })
            })?
            .collect()
        })
        .await
    }

    pub async fn prune_pixels(&self, created_before: i64) -> Result<usize> {
        self.call(move |c| c.execute("DELETE FROM pixels WHERE created_at < ?1", [created_before]))
            .await
    }

    pub async fn prune(&self, seen_before: i64) -> Result<usize> {
        self.call(move |c| c.execute("DELETE FROM devices WHERE seen_at < ?1", [seen_before]))
            .await
    }
}
