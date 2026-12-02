use crate::{wire::Transfer, PluginError, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::{Arc, Mutex, MutexGuard}};

#[derive(Default)]
pub(crate) struct Persistence(Mutex<bool>);

impl Persistence {
    pub(crate) fn begin_write(&self) -> Result<MutexGuard<'_, bool>> {
        let retired = self.0.lock().map_err(|_| PluginError::internal("持久化鎖不可用"))?;
        if *retired { return Err(PluginError::cancelled()); }
        Ok(retired)
    }
    pub(crate) fn retire(&self) -> Result<()> {
        *self.0.lock().map_err(|_| PluginError::internal("持久化鎖不可用"))? = true;
        Ok(())
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub(crate) fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        // FILE_ATTRIBUTE_REPARSE_POINT includes directory junctions and symlinks.
        std::os::windows::fs::MetadataExt::file_attributes(metadata) & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

pub(crate) fn private_dir(path: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700).create(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    builder.create(path)
}
#[cfg(unix)]
pub(crate) fn migrate_private_files(root: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut directories = vec![root.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let metadata = path.symlink_metadata()?;
            let mode = if metadata.is_dir() {
                directories.push(path.clone());
                0o700
            } else if metadata.is_file() && metadata.nlink() == 1 {
                0o600
            } else {
                continue;
            };
            if metadata.permissions().mode() & 0o777 != mode {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
            }
        }
    }
    Ok(())
}
pub fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(Into::into)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    value: Transfer,
    expires: Option<u64>,
}
pub struct Store {
    pub(crate) persistence: Arc<Persistence>,
    path: PathBuf,
    data: Mutex<BTreeMap<String, Entry>>,
}
impl Store {
    #[cfg(test)]
    pub fn open(path: PathBuf) -> Result<Self> {
        Self::open_with_persistence(path, Arc::default())
    }
    pub(crate) fn open_with_persistence(path: PathBuf, persistence: Arc<Persistence>) -> Result<Self> {
        let data = if path.exists() {
            serde_json::from_slice(&std::fs::read(&path)?)
                .map_err(|_| PluginError::internal("插件存儲損壞；原檔案已保留"))?
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            path,
            persistence,
            data: Mutex::new(data),
        })
    }
    pub fn operation(&self, op: &str, p: &Transfer) -> Result<Transfer> {
        let args = p.json();
        let key = args["key"].as_str().unwrap_or("");
        if matches!(op, "get" | "set" | "delete") && (key.is_empty() || key.len() > 256) {
            return Err(PluginError::invalid("存儲 key 必須為 1–256 UTF-8 字節"));
        }
        let mut lock = self
            .data
            .lock()
            .map_err(|_| PluginError::internal("存儲鎖不可用"))?;
        let mut next = lock.clone();
        next.retain(|_, e| e.expires.is_none_or(|t| t > now()));
        let mut modified = false;
        let result = match op {
            "get" => {
                let mut result = BTreeMap::new();
                result.insert("found".into(), Transfer::Bool(next.contains_key(key)));
                if let Some(e) = next.get(key) {
                    result.insert("value".into(), e.value.clone());
                }
                Transfer::Object(result)
            }
            "keys" => Transfer::from_json(serde_json::json!(next
                .keys()
                .filter(|s| s.starts_with(args["prefix"].as_str().unwrap_or("")))
                .collect::<Vec<_>>())),
            "set" => {
                let value = p
                    .field("value")
                    .ok_or_else(|| PluginError::invalid("缺少存儲 value"))?
                    .clone();
                value.validate(256 * 1024)?;
                let ttl = args["ttlSec"].as_f64();
                if ttl.is_some_and(|t| !t.is_finite() || t < 0.0) {
                    return Err(PluginError::invalid("ttlSec 無效"));
                }
                next.insert(
                    key.into(),
                    Entry {
                        value,
                        expires: ttl.map(|t| now().saturating_add((t * 1000.0) as u64)),
                    },
                );
                let usage = next
                    .iter()
                    .map(|(k, e)| {
                        k.len()
                            + serde_json::to_vec(&e.value.json())
                                .unwrap_or_default()
                                .len()
                            + binary_size(&e.value)
                    })
                    .sum::<usize>();
                if usage > 5 * 1024 * 1024 {
                    return Err(PluginError::new("STORAGE_FULL", "插件持久存儲已滿"));
                }
                modified = true;
                Transfer::Null
            }
            "delete" => {
                next.remove(key);
                modified = true;
                Transfer::Null
            }
            "clear" => {
                next.clear();
                modified = true;
                Transfer::Null
            }
            _ => return Err(PluginError::invalid("未知存儲操作")),
        };
        if modified {
            let _write = self.persistence.begin_write()?;
            atomic_write(
                &self.path,
                &serde_json::to_vec(&next).map_err(|_| PluginError::internal("無法序列化存儲"))?,
            )?;
            *lock = next;
        }
        Ok(result)
    }
}
fn binary_size(v: &Transfer) -> usize {
    match v {
        Transfer::Bytes(v) => v.len(),
        Transfer::Array(v) => v.iter().map(binary_size).sum(),
        Transfer::Object(v) => v.values().map(binary_size).sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn retired_store_cannot_recreate_removed_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plugin").join("storage.json");
        let store = Store::open(path.clone()).unwrap();
        let params = Transfer::from_json(serde_json::json!({"key":"language","value":"zh"}));
        store.operation("set", &params).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        store.persistence.retire().unwrap();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(store.operation("set", &params).is_err());
        assert!(!path.exists());
    }
}
