//! Host-owned library, independent of plugin storage and installation lifetime.
use crate::{
    model,
    store::{atomic_write, now},
    PluginError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Data {
    #[serde(default)]
    generation: u64,
    #[serde(skip)]
    sequence: u64,
    entries: BTreeMap<String, Value>,
    progress: BTreeMap<String, Value>,
    #[serde(default)]
    associations: BTreeMap<String, BTreeSet<String>>,
}
impl Data {
    fn store_item(&mut self, k: String, plugin: &str, item: Value) -> &mut Value {
        let entry = self.entries.entry(k).or_insert_with(|| json!({
            "pluginId":plugin, "mediaId":item["id"], "favorite":false, "tracking":false, "updatedAt":now()
        }));
        entry["item"] = item;
        entry
    }
}

// Each episode owns one replaceable checkpoint. A snapshot generation prevents an
// interrupted cleanup from resurrecting progress after history was cleared.
#[derive(Serialize, Deserialize)]
struct Checkpoint {
    sequence: u64,
    entry: Value,
}

pub struct Library {
    path: PathBuf,
    data: Mutex<Data>,
}
fn key(parts: &[&str]) -> String {
    serde_json::to_string(parts).unwrap()
}
fn ident<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| PluginError::invalid(format!("{k} 標識無效")))
}
fn flag(v: &Value, k: &str) -> Result<Option<bool>> {
    v.get(k)
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| PluginError::invalid(format!("{k} 必須為布爾值")))
        })
        .transpose()
}
fn progress_key(p: &Value) -> Result<String> {
    let playlist = if p.get("playlistId").is_some() {
        Some(ident(p, "playlistId")?)
    } else {
        None
    };
    Ok(serde_json::to_string(&json!([
        ident(p, "pluginId")?,
        ident(p, "mediaId")?,
        playlist,
        ident(p, "episodeId")?
    ]))
    .unwrap())
}
impl Library {
    pub fn open(path: PathBuf) -> Result<Self> {
        let mut data: Data = if path.exists() {
            serde_json::from_slice(&std::fs::read(&path)?)
                .map_err(|_| PluginError::internal("本地片庫損壞，原檔案已保留"))?
        } else {
            Data::default()
        };
        let directory = Self::checkpoint_dir(&path, data.generation);
        if directory.try_exists()? {
            let mut checkpoints = Vec::new();
            for file in std::fs::read_dir(directory)? {
                let file = file?.path();
                if file.extension().is_some_and(|ext| ext == "json") {
                    let checkpoint: Checkpoint = serde_json::from_slice(&std::fs::read(file)?)
                        .map_err(|_| PluginError::internal("本地續播記錄損壞，原檔案已保留"))?;
                    checkpoints.push(checkpoint);
                }
            }
            checkpoints.sort_by_key(|record| record.sequence);
            for record in checkpoints {
                let progress = &record.entry["lastProgress"];
                let k = key(&[ident(progress, "pluginId")?, ident(progress, "mediaId")?]);
                data.progress.insert(progress_key(progress)?, progress.clone());
                data.entries.insert(k, record.entry);
                data.sequence = record.sequence;
            }
        }
        // A process can exit between replacing a snapshot and removing its previous
        // checkpoints. Finish that cleanup on the next successful open.
        if data.generation > 0 {
            if let Some(parent) = path.parent() {
                for file in std::fs::read_dir(parent)?.flatten() {
                    let obsolete = file.file_name().to_str()
                        .and_then(|name| name.strip_prefix(".library-progress-")?.parse::<u64>().ok())
                        .is_some_and(|generation| generation < data.generation);
                    if obsolete { let _ = std::fs::remove_dir_all(file.path()); }
                }
            }
        }
        Ok(Self {
            path,
            data: Mutex::new(data),
        })
    }
    fn checkpoint_dir(path: &std::path::Path, generation: u64) -> PathBuf {
        path.with_file_name(format!(".library-progress-{generation}"))
    }

    fn save_progress(&self, data: &mut Data, p: &Value) -> Result<Value> {
        let plugin = ident(p, "pluginId")?;
        let media = ident(p, "mediaId")?;
        let playlist = if p.get("playlistId").is_some() {
            Some(ident(p, "playlistId")?)
        } else {
            None
        };
        let episode = ident(p, "episodeId")?;
        for field in ["positionSec", "durationSec"] {
            if (field == "positionSec" || p.get(field).is_some())
                && !p[field].as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)
            {
                return Err(PluginError::invalid(format!("{field} 必須為非負秒數")));
            }
        }
        let k = key(&[plugin, media]);
        let mut progress = json!({"pluginId":plugin,"mediaId":media,"episodeId":episode,"positionSec":p["positionSec"],"at":now()});
        if let Some(playlist) = playlist {
            progress["playlistId"] = json!(playlist);
        }
        if let Some(v) = p.get("durationSec") {
            progress["durationSec"] = v.clone();
        }
        let mut entry = data.entries.get(&k).cloned().unwrap_or(Value::Null);
        if let Some(item) = p.get("item") {
            let item = model::media_item(item.clone(), true)
                .map_err(|_| PluginError::invalid("片庫條目無效"))?;
            if ident(&item, "id")? != media {
                return Err(PluginError::invalid("播放進度與片庫條目不符"));
            }
            if entry.is_null() {
                entry = json!({"pluginId":plugin,"mediaId":media,"favorite":false,"tracking":false});
            }
            entry["item"] = item;
        } else if entry.is_null() {
            return Err(PluginError::invalid("請先保存片庫條目"));
        }
        if let Some(label) = p["episodeLabel"].as_str() {
            progress["episodeLabel"] = json!(label.chars().take(200).collect::<String>());
        }
        entry["lastProgress"] = progress.clone();
        entry["updatedAt"] = progress["at"].clone();
        let episode_key = progress_key(p)?;
        let name = format!("{:x}.json", Sha256::digest(episode_key.as_bytes()));
        let record = Checkpoint { sequence: data.sequence + 1, entry };
        let path = Self::checkpoint_dir(&self.path, data.generation).join(name);
        atomic_write(&path, &serde_json::to_vec(&record).unwrap())?;
        data.sequence = record.sequence;
        data.entries.insert(k, record.entry);
        data.progress.insert(episode_key, progress.clone());
        Ok(progress)
    }
    pub fn operation(&self, action: &str, p: &Value) -> Result<Value> {
        let mut lock = self
            .data
            .lock()
            .map_err(|_| PluginError::internal("片庫鎖不可用"))?;
        match action {
            "progress.set" => {
                let include_entry = flag(p, "returnEntry")?.unwrap_or(false);
                let progress = self.save_progress(&mut lock, p)?;
                if include_entry {
                    return Ok(lock.entries[&key(&[ident(p, "pluginId")?, ident(p, "mediaId")?])].clone());
                }
                return Ok(progress);
            }
            "list" => return Ok(Value::Array(lock.entries.values().cloned().collect())),
            "get" => {
                let k = key(&[ident(p, "pluginId")?, ident(p, "mediaId")?]);
                return Ok(lock.entries.get(&k).cloned().unwrap_or(Value::Null));
            }
            "progress.get" => {
                return Ok(lock.progress.get(&progress_key(p)?).cloned().unwrap_or(Value::Null));
            }
            "sources.get" => {
                let k = key(&[ident(p, "pluginId")?, ident(p, "mediaId")?]);
                return Ok(Value::Array(lock
                    .associations
                    .get(&k)
                    .into_iter()
                    .flatten()
                    .filter(|other| **other != k)
                    .filter_map(|other| lock.entries.get(other).cloned())
                    .collect()));
            }
            _ => {}
        }
        // Only writes need a rollback snapshot. A read locks and copies its result alone.
        let mut data = lock.clone();
        let out = match action {
            "sources.link" => {
                // Validate the entire pair before changing either entry or its associations.
                let pair = ["from", "to"].map(|side| -> Result<(String, &str, Value)> {
                    let plugin = ident(&p[side], "pluginId")?;
                    let item = model::media_item(p[side]["item"].clone(), true)
                        .map_err(|_| PluginError::invalid(format!("{side} 片庫條目無效")))?;
                    let k = key(&[plugin, ident(&item, "id")?]);
                    Ok((k, plugin, item))
                });
                let [from, to] = pair;
                let from = from?;
                let to = to?;
                if from.0 == to.0 {
                    return Err(PluginError::invalid("不能關聯同一個來源條目"));
                }
                let mut group = BTreeSet::from([from.0.clone(), to.0.clone()]);
                for k in [&from.0, &to.0] {
                    if let Some(existing) = data.associations.get(k) {
                        group.extend(existing.iter().cloned());
                    }
                }
                for (k, plugin, item) in [from, to] {
                    data.store_item(k, plugin, item);
                }
                for k in &group {
                    data.associations.insert(k.clone(), group.clone());
                }
                Value::Null
            }
            "put" => {
                let plugin = ident(p, "pluginId")?;
                let item = model::media_item(p["item"].clone(), true)
                    .map_err(|_| PluginError::invalid("片庫條目無效"))?;
                let id = ident(&item, "id")?;
                let k = key(&[plugin, id]);
                let entry = data.store_item(k, plugin, item);
                entry["updatedAt"] = json!(now());
                for f in ["favorite", "tracking"] {
                    if let Some(value) = flag(p, f)? {
                        entry[f] = json!(value);
                    }
                }
                if let Some(v) = p.get("latestLabel") {
                    entry["latestLabel"] = json!(v
                        .as_str()
                        .ok_or_else(|| PluginError::invalid("latestLabel 必須為文本"))?
                        .chars()
                        .take(200)
                        .collect::<String>());
                }
                entry.clone()
            }
            "history.clear" => {
                data.progress.clear();
                for e in data.entries.values_mut() {
                    e.as_object_mut().unwrap().remove("lastProgress");
                }
                Value::Null
            }
            "history.remove" => {
                let items = p["items"].as_array()
                    .ok_or_else(|| PluginError::invalid("items 必須為作品數組"))?;
                if items.is_empty() || items.len() > 500 {
                    return Err(PluginError::invalid("一次選擇 1–500 部作品"));
                }
                let selected = items.iter().map(|item| {
                    Ok(key(&[ident(item, "pluginId")?, ident(item, "mediaId")?]))
                }).collect::<Result<BTreeSet<_>>>()?;
                data.progress.retain(|_, progress| {
                    !selected.contains(&key(&[progress["pluginId"].as_str().unwrap(), progress["mediaId"].as_str().unwrap()]))
                });
                for k in selected {
                    if let Some(entry) = data.entries.get_mut(&k) {
                        entry.as_object_mut().unwrap().remove("lastProgress");
                    }
                }
                Value::Null
            }
            _ => return Err(PluginError::new("UNSUPPORTED", "未知片庫操作")),
        };
        let previous_dir = Self::checkpoint_dir(&self.path, data.generation);
        data.generation += 1;
        data.sequence = 0;
        atomic_write(&self.path, &serde_json::to_vec(&data).unwrap())?;
        *lock = data;
        // Once the snapshot commits, checkpoints of its predecessor are obsolete.
        let _ = std::fs::remove_dir_all(previous_dir);
        Ok(out)
    }
}
