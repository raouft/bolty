//! Account secrets. Hosts provide platform storage (Keychain, Credential Manager, libsecret);
//! browsers use `DbSecretStore`; `FileSecretStore` is for development builds and tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::store::{Db, meta};

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

pub struct FileSecretStore {
    path: PathBuf,
    cache: Mutex<BTreeMap<String, String>>,
}

impl FileSecretStore {
    pub fn new(path: PathBuf) -> Self {
        let cache = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            cache: Mutex::new(cache),
        }
    }

    fn persist(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(map).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

impl SecretStore for FileSecretStore {
    fn get(&self, key: &str) -> Option<String> {
        self.cache.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut map = self.cache.lock().unwrap();
        map.insert(key.to_string(), value.to_string());
        self.persist(&map)
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        let mut map = self.cache.lock().unwrap();
        map.remove(key);
        self.persist(&map)
    }
}

#[derive(Default)]
pub struct MemorySecretStore(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemorySecretStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// Keeps secrets in the store. For browsers, where origin-private storage is the platform boundary.
pub struct DbSecretStore(pub Arc<Db>);

fn db_key(key: &str) -> String {
    format!("secret:{key}")
}

impl SecretStore for DbSecretStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0
            .read_blocking(|c| meta::kv_get(c, &db_key(key)))
            .ok()
            .flatten()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .write_blocking(|tx| meta::kv_set(tx, &db_key(key), &value))
            .map_err(|e| e.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0
            .write_blocking(|tx| meta::kv_delete(tx, &db_key(key)))
            .map_err(|e| e.to_string())
    }
}
