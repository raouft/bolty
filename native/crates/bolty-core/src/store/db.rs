use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, Transaction};

use super::schema;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("database task failed: {0}")]
    Join(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[cfg(not(target_arch = "wasm32"))]
const READERS: usize = 4;

/// Native: one writer plus a small WAL reader pool, run on tokio's blocking pool.
/// wasm32: a single connection on the OPFS VFS, run inline (the worker is single-threaded).
pub struct Db {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next_reader: AtomicUsize,
}

/// A panic inside a closure must not wedge the store forever; the transaction already rolled back.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(not(target_arch = "wasm32"))]
fn configure(conn: &Connection) -> StoreResult<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 268435456;
         PRAGMA cache_size = -32000;",
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

// OPFS VFSes have no shared memory, so no WAL or mmap.
#[cfg(target_arch = "wasm32")]
fn configure(conn: &Connection) -> StoreResult<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = TRUNCATE;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )?;
    Ok(())
}

fn is_corrupt(e: &StoreError) -> bool {
    matches!(
        e,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _))
            if matches!(f.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// The store is a cache of Gmail, so a corrupt one is emptied and synced again.
fn open_writer(path: &Path) -> StoreResult<Connection> {
    let mut conn = Connection::open(path)?;
    match configure(&conn).and_then(|()| schema::migrate(&mut conn)) {
        Err(e) if is_corrupt(&e) => {
            tracing::warn!(error = %e, "database is corrupt; starting over");
            conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, true)?;
            conn.execute("VACUUM", [])?;
            conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, false)?;
            configure(&conn)?;
            schema::migrate(&mut conn)?;
        }
        result => result?,
    }
    Ok(conn)
}

impl Db {
    pub fn open(path: &Path) -> StoreResult<Arc<Self>> {
        let writer = open_writer(path)?;
        #[cfg(target_arch = "wasm32")]
        let readers = Vec::new();
        #[cfg(not(target_arch = "wasm32"))]
        let readers = (0..READERS)
            .map(|_| {
                let conn = Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                configure(&conn)?;
                Ok(Mutex::new(conn))
            })
            .collect::<StoreResult<Vec<_>>>()?;
        Ok(Arc::new(Self {
            writer: Mutex::new(writer),
            readers,
            next_reader: AtomicUsize::new(0),
        }))
    }

    /// In-memory database for tests; reads share the writer connection.
    pub fn open_in_memory() -> StoreResult<Arc<Self>> {
        let mut writer = Connection::open_in_memory()?;
        schema::migrate(&mut writer)?;
        Ok(Arc::new(Self {
            writer: Mutex::new(writer),
            readers: Vec::new(),
            next_reader: AtomicUsize::new(0),
        }))
    }

    pub fn read_blocking<T>(
        &self,
        f: impl FnOnce(&Connection) -> StoreResult<T>,
    ) -> StoreResult<T> {
        if self.readers.is_empty() {
            return f(&lock(&self.writer));
        }
        let start = self.next_reader.fetch_add(1, Ordering::Relaxed);
        for i in 0..self.readers.len() {
            match self.readers[(start + i) % self.readers.len()].try_lock() {
                Ok(conn) => return f(&conn),
                Err(std::sync::TryLockError::Poisoned(p)) => return f(&p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
        f(&lock(&self.readers[start % self.readers.len()]))
    }

    pub fn write_blocking<T>(
        &self,
        f: impl FnOnce(&Transaction) -> StoreResult<T>,
    ) -> StoreResult<T> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Connection) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        #[cfg(target_arch = "wasm32")]
        return self.read_blocking(f);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let db = self.clone();
            tokio::task::spawn_blocking(move || db.read_blocking(f))
                .await
                .map_err(|e| StoreError::Join(e.to_string()))?
        }
    }

    pub async fn write<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Transaction) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        #[cfg(target_arch = "wasm32")]
        return self.write_blocking(f);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let db = self.clone();
            tokio::task::spawn_blocking(move || db.write_blocking(f))
                .await
                .map_err(|e| StoreError::Join(e.to_string()))?
        }
    }
}
