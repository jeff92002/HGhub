//! Host-owned library, independent of plugin storage and installation lifetime.
use crate::{
    model,
    store::{atomic_write, now},
    PluginError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Data {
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
        let data = if path.exists() {
            serde_json::from_slice(&std::fs::read(&path)?)
                .map_err(|_| PluginError::internal("本地片庫損壞，原檔案已保留"))?
        } else {
            Data::default()
        };
        Ok(Self {
            path,
            data: Mutex::new(data),
        })
    }
    pub fn operation(&self, action: &str, p: &Value) -> Result<Value> {
        let mut lock = self
            .data
            .lock()
            .map_err(|_| PluginError::internal("片庫鎖不可用"))?;
        match action {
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
            "progress.set" => {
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
                let entry = if let Some(item) = p.get("item") {
                    let item = model::media_item(item.clone(), true)
                        .map_err(|_| PluginError::invalid("片庫條目無效"))?;
                    if ident(&item, "id")? != media {
                        return Err(PluginError::invalid("播放進度與片庫條目不符"));
                    }
                    data.store_item(k, plugin, item)
                } else {
                    data.entries.get_mut(&k).ok_or_else(|| PluginError::invalid("請先保存片庫條目"))?
                };
                entry["lastProgress"] = progress.clone();
                entry["updatedAt"] = progress["at"].clone();
                data.progress.insert(progress_key(p)?, progress.clone());
                progress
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
        atomic_write(&self.path, &serde_json::to_vec(&data).unwrap())?;
        *lock = data;
        Ok(out)
    }
}
