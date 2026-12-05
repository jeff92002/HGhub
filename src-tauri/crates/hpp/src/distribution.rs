//! Distribution is a host operation. Downloads never inherit a plugin's credentials.
use super::*;
use crate::guo_import;
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

const JS_LIMIT: usize = 2 * 1024 * 1024;
const MANIFEST_LIMIT: usize = 1024 * 1024;

/// A platform adapter for user-selected documents with opaque provider URIs.
/// Reads must stop at limit + 1 bytes. The core validates size and UTF-8.
pub trait DocumentReader: Send + Sync {
    fn read(&self, location: &str, limit: usize) -> Result<Vec<u8>>;
    fn resolve_relative(&self, _base: &str, _reference: &str) -> Result<String> {
        Err(PluginError::new(
            "UNSUPPORTED",
            "請先選擇列表所在目錄並授權，或分別選擇插件檔案",
        ))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginOrigin {
    pub kind: String,
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_name: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub code: String,
    pub entry: IndexEntry,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItem {
    pub key: String,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub source: String,
    pub installed_version: Option<String>,
    pub error: Option<PluginError>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub token: String,
    pub name: String,
    pub description: String,
    pub items: Vec<ImportItem>,
    pub updates_only: bool,
    pub subscriptions: Vec<SubscriptionPreview>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct SubscriptionPreview {
    pub location: String,
    pub name: String,
    pub description: String,
}
#[derive(Serialize)]
pub struct ImportOutcome {
    pub key: String,
    pub id: String,
    pub plugin: Option<PluginInfo>,
    pub error: Option<PluginError>,
}
#[derive(Serialize)]
pub struct ImportReport {
    pub items: Vec<ImportOutcome>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub id: String,
    pub status: String,
    pub error: Option<PluginError>,
}
#[derive(Serialize)]
pub struct UpdateCheck {
    pub preview: ImportPreview,
    pub statuses: Vec<UpdateStatus>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Candidate {
    pub(super) info: ImportItem,
    pub(super) origin: PluginOrigin,
    pub(super) code: Option<String>,
    pub(super) revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guo_hashes: Option<guo_import::Digests>,
}
#[derive(Clone)]
struct Pending {
    created: Instant,
    items: Vec<Candidate>,
    updates_only: bool,
    subscriptions: Vec<SubscriptionPreview>,
}
#[derive(Default)]
pub(super) struct Distribution {
    pending: Mutex<BTreeMap<String, Pending>>,
    active: Mutex<HashMap<String, CancellationToken>>,
}
pub(super) struct Operation<'a> {
    state: &'a Distribution,
    id: String,
    pub(super) cancel: CancellationToken,
}
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.state.active.lock().unwrap().remove(&self.id);
    }
}
impl Distribution {
    pub(super) fn begin(&self, id: &str) -> Result<Operation<'_>> {
        if id.is_empty() || id.len() > 128 {
            return Err(PluginError::invalid("requestId 無效"));
        }
        let mut active = self.active.lock().unwrap();
        if active.contains_key(id) {
            return Err(PluginError::invalid("requestId 已在使用"));
        }
        let cancel = CancellationToken::new();
        active.insert(id.into(), cancel.clone());
        Ok(Operation {
            state: self,
            id: id.into(),
            cancel,
        })
    }
    pub(super) fn cancel(&self, id: &str) {
        if let Some(token) = self.active.lock().unwrap().get(id) {
            token.cancel();
        }
    }
    fn stage(
        &self,
        name: String,
        description: String,
        items: Vec<Candidate>,
        updates_only: bool,
        subscriptions: Vec<SubscriptionPreview>,
    ) -> ImportPreview {
        let token = uuid::Uuid::new_v4().to_string();
        let preview = ImportPreview {
            token: token.clone(),
            name,
            description,
            items: items.iter().map(|c| c.info.clone()).collect(),
            updates_only,
            subscriptions: subscriptions.clone(),
        };
        let mut pending = self.pending.lock().unwrap();
        pending.retain(|_, p| p.created.elapsed() < Duration::from_secs(900));
        // Keep staged code bounded; lists contain references and download only selected entries.
        let new_bytes = items
            .iter()
            .map(|c| c.code.as_ref().map_or(0, String::len))
            .sum::<usize>();
        while pending.len() >= 16
            || pending
                .values()
                .flat_map(|p| &p.items)
                .map(|c| c.code.as_ref().map_or(0, String::len))
                .sum::<usize>()
                + new_bytes
                > 32 * JS_LIMIT
        {
            if let Some(oldest) = pending
                .iter()
                .min_by_key(|(_, p)| p.created)
                .map(|(k, _)| k.clone())
            {
                pending.remove(&oldest);
            } else {
                break;
            }
        }
        pending.insert(
            token,
            Pending {
                created: Instant::now(),
                items,
                updates_only,
                subscriptions,
            },
        );
        preview
    }
}

struct Document {
    text: String,
    final_location: String,
}
const HONGGUO_LOCATION: &str = "builtin:hongguo";
#[cfg(bundled_hongguo)]
const HONGGUO: &[u8] = include_bytes!("../bundled/hongguo.zip");
#[cfg(not(bundled_hongguo))]
const HONGGUO: &[u8] = &[];

pub(crate) fn bundled_sources() -> Value {
    if HONGGUO.is_empty() { json!([]) } else {
        json!([{"id": "guo.hongguo", "name": "紅果", "location": HONGGUO_LOCATION}])
    }
}

fn remote(location: &str) -> bool {
    location.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    })
}
pub(super) fn validate_distribution_location(location: &str) -> Result<()> {
    if !remote(location) {
        return Ok(());
    }
    let url = Url::parse(location).map_err(|_| PluginError::invalid("插件分發地址無效"))?;
    if url.scheme() != "https" {
        return Err(PluginError::invalid("遠程插件分發地址必須使用 HTTPS"));
    }
    Ok(())
}
fn validate_update_location(location: &str, remote_source: bool) -> Result<()> {
    if remote(location) {
        return validate_distribution_location(location);
    }
    if !remote_source && (location.starts_with("content://") || location == HONGGUO_LOCATION) {
        return Ok(());
    }
    let path = Path::new(location);
    #[cfg(not(windows))]
    let local_disk =
        path.is_absolute() && !(location.starts_with("//") || location.starts_with("/\\"));
    #[cfg(windows)]
    let local_disk = path.is_absolute()
        && matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
    if remote_source || !local_disk {
        return Err(PluginError::invalid("插件更新須使用 HTTPS 或本地開發檔案"));
    }
    Ok(())
}
fn remote_origin(origin: &PluginOrigin) -> bool {
    remote(&origin.location) || origin.manifest.as_deref().is_some_and(remote)
}
pub(super) fn remote_install(entry: &IndexEntry) -> bool {
    entry.source.as_deref().is_some_and(remote) || entry.origin.as_ref().is_some_and(remote_origin)
}
pub(super) fn validate_candidate_transport(
    candidate: &Candidate,
    remote_install: bool,
) -> Result<()> {
    let remote_source = remote_install || remote_origin(&candidate.origin);
    validate_update_location(&candidate.info.source, remote_source)?;
    validate_distribution_location(&candidate.origin.location)?;
    if let Some(manifest) = &candidate.origin.manifest {
        validate_distribution_location(manifest)?;
    }
    Ok(())
}
fn utf8(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes)
        .map(|s| s.trim_start_matches('\u{feff}').to_string())
        .map_err(|_| PluginError::invalid("插件檔案必須為 UTF-8"))
}
fn manifest(text: &str) -> Result<Option<Value>> {
    match serde_json::from_str::<Value>(text) {
        Ok(v) => {
            let entries =
                if v["format"] == 1 && v["modules"].is_array() && v.get("plugins").is_none() {
                    v["modules"].as_array()
                } else {
                    v["plugins"].as_array()
                }
                .ok_or_else(|| PluginError::invalid("JSON 檔案必須包含 plugins 數組"))?;
            if text.len() > MANIFEST_LIMIT || entries.len() > 500 {
                return Err(PluginError::invalid("插件列表超過 1 MiB 或 500 個條目"));
            }
            Ok(Some(v))
        }
        Err(e) if text.trim_start().starts_with('{') => {
            Err(PluginError::invalid(format!("插件列表 JSON 無效：{e}")))
        }
        Err(_) => Ok(None),
    }
}
// Win32 treats device names (also with extensions) and trailing dots/spaces as aliases.
#[cfg(any(windows, test))]
fn portable_file_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !name.ends_with(['.', ' '])
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|port| {
                matches!(
                    port,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

fn resolve_entry(
    base: &str,
    reference: &str,
    reader: Option<&dyn DocumentReader>,
) -> Result<String> {
    if remote(base) {
        let url = Url::parse(base)
            .and_then(|u| u.join(reference))
            .map_err(|_| PluginError::invalid("列表條目地址無效"))?;
        if url.scheme() != "https" {
            return Err(PluginError::invalid("遠程列表只能引用 HTTPS 插件"));
        }
        return Ok(url.into());
    }
    if remote(reference) {
        validate_distribution_location(reference)?;
        return Url::parse(reference)
            .map(String::from)
            .map_err(|_| PluginError::invalid("列表條目地址無效"));
    }
    if base.starts_with("content://") {
        return reader
            .ok_or_else(|| PluginError::new("UNSUPPORTED", "當前宿主不支持目錄授權"))?
            .resolve_relative(base, reference);
    }
    // Resolve file references by path segment. URL joining also accepts absolute file URLs
    // and network authorities, which a manifest is not authorised to select.
    let invalid = || PluginError::invalid("本地列表條目必須使用列表目錄內的相對路徑");
    if reference.is_empty() || reference.starts_with('/') || reference.contains(['?', '#']) {
        return Err(invalid());
    }
    let folder = Path::new(base).parent().ok_or_else(invalid)?;
    let mut relative = std::path::PathBuf::new();
    for raw in reference.split('/') {
        let part = percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .map_err(|_| invalid())?;
        match part.as_ref() {
            "" | "." => {}
            ".." if relative.pop() => {}
            ".." => return Err(invalid()),
            name if !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control) => {
                #[cfg(windows)]
                if !portable_file_name(name) {
                    return Err(invalid());
                }
                relative.push(name);
            }
            _ => return Err(invalid()),
        }
    }
    if relative.as_os_str().is_empty() {
        return Err(invalid());
    }
    Ok(folder.join(relative).to_string_lossy().into_owned())
}

impl PluginManager {
    fn distribution_network(&self) -> Result<Network> {
        Network::new(
            Meta::parse(
                json!({"id":"host.distribution","name":"插件分發","version":"0.0.1","protocol":1,"allowInsecureHttp":false}),
            )?,
            self.root.join(".distribution"),
            self.strict,
            self.cooldown.clone(),
        ).map(|mut net| {
            net.host_owner = Some("@host.distribution");
            net.with_guard(self.domain_guard.clone())
        })
    }
    async fn load_bytes(
        &self,
        location: &str,
        manifest: Option<&str>,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<(Vec<u8>, String)> {
        if cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        if location == HONGGUO_LOCATION && manifest.is_none() {
            if HONGGUO.is_empty() {
                return Err(PluginError::new("UNSUPPORTED", "此安裝檔未附帶紅果模組"));
            }
            return Ok((HONGGUO.to_vec(), location.to_owned()));
        }
        if remote(location) {
            validate_distribution_location(location)?;
            let network = Arc::new(self.distribution_network()?);
            let response = network.fetch(Transfer::from_json(json!({"url":location,"responseType":"bytes","credentials":"omit","maxBytes":limit,"retry":0})), cancel.clone()).await?;
            let meta = response.json();
            if meta["ok"] != true {
                return Err(PluginError::new(
                    "NETWORK",
                    format!("下載失敗：HTTP {}", meta["status"]),
                ));
            }
            let bytes = response
                .field("data")
                .ok_or_else(|| PluginError::internal("下載缺少內容"))?
                .bytes()?;
            Ok((bytes, meta["url"].as_str().unwrap_or(location).into()))
        } else if location.starts_with("content://") {
            let reader = self
                .document_reader
                .clone()
                .ok_or_else(|| PluginError::new("UNSUPPORTED", "當前宿主不支持檔案提供者地址"))?;
            let owned = location.to_string();
            let read = tokio::task::spawn_blocking(move || reader.read(&owned, limit));
            let bytes = tokio::select! {
                _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                result = read => result.map_err(|_| PluginError::internal("讀取所選檔案失敗"))??,
            };
            if bytes.len() > limit {
                return Err(PluginError::invalid("插件檔案超過大小限制"));
            }
            Ok((bytes, location.into()))
        } else {
            use std::io::Read;
            let path = Path::new(location);
            if let Some(manifest) = manifest {
                // Recheck when the user confirms the preview. A directory link may have
                // appeared since preview, and resolving a Windows junction can contact a share.
                let folder = Path::new(manifest)
                    .parent()
                    .ok_or_else(|| PluginError::invalid("本地列表路徑無效"))?;
                let mut current = folder.to_path_buf();
                let relative = path
                    .strip_prefix(folder)
                    .map_err(|_| PluginError::invalid("本地列表條目越出目錄"))?;
                for component in relative.components() {
                    if !matches!(component, std::path::Component::Normal(_)) {
                        return Err(PluginError::invalid("本地列表條目越出目錄"));
                    }
                    current.push(component);
                    let meta = current.symlink_metadata()?;
                    if crate::store::is_link(&meta) {
                        return Err(PluginError::invalid("本地列表條目不能經過檔案或目錄連結"));
                    }
                }
            }
            let path = path.canonicalize()?;
            if let Some(folder) = manifest.and_then(|m| Path::new(m).parent()) {
                if !path.starts_with(folder) {
                    return Err(PluginError::invalid("本地列表條目越出目錄"));
                }
            }
            if !path.is_file() {
                return Err(PluginError::invalid("請選擇一般插件檔案"));
            }
            let mut bytes = vec![];
            std::fs::File::open(&path)?
                .take((limit + 1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(PluginError::invalid("插件檔案超過大小限制"));
            }
            Ok((bytes, path.to_string_lossy().into_owned()))
        }
    }
    async fn load_document(
        &self,
        location: &str,
        parent: Option<&str>,
        hashes: Option<&guo_import::Digests>,
        cancel: &CancellationToken,
    ) -> Result<Document> {
        let limit = if hashes.is_some() {
            guo_import::METADATA_LIMIT
        } else {
            guo_import::PACKAGE_LIMIT
        };
        let (bytes, final_location) = self.load_bytes(location, parent, limit, cancel).await?;
        if let Some(hashes) = hashes {
            hashes.verify_manifest(&bytes)?;
        }
        let text = if hashes.is_none() && bytes.starts_with(b"PK\x03\x04") {
            let unpack = tokio::task::spawn_blocking(move || guo_import::from_zip(bytes, JS_LIMIT));
            tokio::select! {
                _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                result = unpack => result.map_err(|_| PluginError::internal("讀取小果 ZIP 失敗"))??,
            }
        } else {
            if bytes.len() > JS_LIMIT {
                return Err(PluginError::invalid("插件檔案超過 2 MiB"));
            }
            let text = utf8(bytes)?;
            let metadata =
                if text.len() <= guo_import::METADATA_LIMIT && text.trim_start().starts_with('{') {
                    serde_json::from_str::<Value>(&text).ok().filter(|v| {
                        v.get("runtime").is_some()
                            && v.get("api").is_some()
                            && v.get("plugins").is_none()
                    })
                } else {
                    None
                };
            match metadata {
                Some(metadata) => {
                    let main =
                        resolve_entry(&final_location, "main.js", self.document_reader.as_deref())?;
                    let (script, _) = self
                        .load_bytes(&main, Some(&final_location), JS_LIMIT, cancel)
                        .await?;
                    if let Some(hashes) = hashes {
                        hashes.verify_main(&script)?;
                    }
                    guo_import::source(metadata, &script, JS_LIMIT)?
                }
                None if hashes.is_some() => {
                    return Err(PluginError::invalid("目錄條目不是小果模組清單"))
                }
                None => text,
            }
        };
        Ok(Document {
            text,
            final_location,
        })
    }
    pub(super) async fn inspect_document(code: &str) -> Result<Meta> {
        let copy = code.to_string();
        tokio::task::spawn_blocking(move || runtime::inspect(&copy))
            .await
            .map_err(|_| PluginError::internal("插件檢查失敗"))?
    }
    async fn candidates(
        &self,
        location: &str,
        document: Document,
        cancel: &CancellationToken,
    ) -> Result<(String, String, Vec<Candidate>)> {
        let installed = self.plugins.read().await.clone();
        if let Some(list) = manifest(&document.text)? {
            let mut items = vec![];
            // This display label is copied into every installed plugin origin.
            let guo = list.get("plugins").is_none();
            let list_name = if guo {
                Some("小果模組目錄")
            } else {
                list["name"].as_str()
            };
            let manifest_name = list_name.map(|s| s.chars().take(60).collect::<String>());
            for entry in list[if guo { "modules" } else { "plugins" }]
                .as_array()
                .unwrap()
            {
                if cancel.is_cancelled() {
                    return Err(PluginError::cancelled());
                }
                let id = if guo {
                    guo_import::plugin_id(&entry["id"]).unwrap_or_default()
                } else {
                    entry["id"].as_str().unwrap_or("").to_string()
                };
                let name = entry["name"].as_str().unwrap_or("").to_string();
                let version = entry["version"].as_str().unwrap_or("").to_string();
                let base = document.final_location.clone();
                let reference = if guo {
                    guo_import::index_source(entry, &base).map(|(url, hashes)| (url, Some(hashes)))
                } else {
                    Ok((entry["url"].as_str().unwrap_or("").to_string(), None))
                };
                let reader = self.document_reader.clone();
                let identity = json!({"id":id,"name":name,"version":version,"protocol":1});
                let resolve = tokio::task::spawn_blocking(move || {
                    // Reuse exactly the plugin's identity and version validation rules.
                    Meta::parse(identity)?;
                    let (reference, hashes) = reference?;
                    if reference.is_empty() {
                        return Err(PluginError::invalid("列表條目缺少 url"));
                    }
                    resolve_entry(&base, &reference, reader.as_deref()).map(|url| (url, hashes))
                });
                let parsed = tokio::select! {
                    _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                    result = resolve => result.map_err(|_| PluginError::internal("解析列表條目失敗"))?,
                };
                let (source, guo_hashes, error) = match parsed {
                    Ok((url, hashes)) => (url, hashes, None),
                    Err(e) => (String::new(), None, Some(e)),
                };
                let installed_version = if let Some(p) = installed.get(&id) {
                    Some(p.lock().await.entry.meta.version.clone())
                } else {
                    None
                };
                items.push(Candidate {
                    info: ImportItem {
                        key: uuid::Uuid::new_v4().to_string(),
                        id: id.clone(),
                        name,
                        description: if guo && entry["adult"] == true {
                            format!("限制級 · {}", entry["description"].as_str().unwrap_or(""))
                        } else {
                            entry["description"].as_str().unwrap_or("").into()
                        },
                        version: version.clone(),
                        source: source.clone(),
                        error,
                        installed_version,
                    },
                    origin: PluginOrigin {
                        kind: "manifest".into(),
                        location: source,
                        manifest: Some(location.into()),
                        manifest_name: manifest_name.clone(),
                    },
                    code: None,
                    guo_hashes,
                    revision: None,
                });
            }
            Ok((
                list_name.unwrap_or("插件列表").into(),
                list["description"].as_str().unwrap_or("").into(),
                items,
            ))
        } else {
            let meta = Self::inspect_document(&document.text).await?;
            let installed_version = if let Some(p) = installed.get(&meta.id) {
                Some(p.lock().await.entry.meta.version.clone())
            } else {
                None
            };
            let item = Candidate {
                info: ImportItem {
                    key: uuid::Uuid::new_v4().to_string(),
                    id: meta.id.clone(),
                    name: meta.name.clone(),
                    description: meta.description.clone(),
                    version: meta.version.clone(),
                    source: location.into(),
                    installed_version,
                    error: None,
                },
                origin: PluginOrigin {
                    kind: if location == HONGGUO_LOCATION { "builtin" } else if remote(location) { "url" } else { "file" }.into(),
                    location: location.into(),
                    manifest: None,
                    manifest_name: None,
                },
                code: Some(document.text),
                guo_hashes: None,
                revision: None,
            };
            Ok((meta.name, meta.description, vec![item]))
        }
    }
    pub async fn preview_import(
        &self,
        locations: Vec<String>,
        request_id: &str,
    ) -> Result<ImportPreview> {
        if locations.is_empty() || locations.len() > 500 {
            return Err(PluginError::invalid("一次選擇 1 至 500 個檔案或地址"));
        }
        let op = self.distribution.begin(request_id)?;
        let mut name = "導入插件".to_string();
        let mut description = String::new();
        let mut items = vec![];
        let mut subscriptions = vec![];
        let single = locations.len() == 1;
        for location in locations {
            let result: Result<_> = async {
                let document = self
                    .load_document(&location, None, None, &op.cancel)
                    .await?;
                let location = if remote(&location) {
                    location.clone()
                } else {
                    document.final_location.clone()
                };
                let subscribe = remote(&location) && manifest(&document.text)?.is_some();
                let (name, description, items) =
                    self.candidates(&location, document, &op.cancel).await?;
                Ok((name, description, items, subscribe))
            }
            .await;
            match result {
                Ok((n, d, mut candidates, subscribe)) => {
                    if subscribe {
                        subscriptions.push(SubscriptionPreview {
                            location: location.clone(),
                            name: n.clone(),
                            description: d.clone(),
                        });
                    }
                    if single {
                        name = n;
                        description = d;
                    }
                    let mut bytes = items
                        .iter()
                        .map(|c: &Candidate| c.code.as_ref().map_or(0, String::len))
                        .sum::<usize>();
                    for candidate in &mut candidates {
                        let size = candidate.code.as_ref().map_or(0, String::len);
                        if bytes + size > 32 * JS_LIMIT {
                            candidate.code = None;
                        } else {
                            bytes += size;
                        }
                    }
                    items.append(&mut candidates);
                }
                Err(e) if e.code == "CANCELLED" => return Err(e),
                Err(e) => items.push(Candidate {
                    info: ImportItem {
                        key: uuid::Uuid::new_v4().to_string(),
                        id: String::new(),
                        name: location.clone(),
                        description: String::new(),
                        version: String::new(),
                        source: location.clone(),
                        installed_version: None,
                        error: Some(e),
                    },
                    origin: PluginOrigin {
                        kind: "file".into(),
                        location,
                        manifest: None,
                        manifest_name: None,
                    },
                    code: None,
                    guo_hashes: None,
                    revision: None,
                }),
            }
            if items.len() > 500 {
                return Err(PluginError::invalid("本次導入超過 500 個條目"));
            }
        }
        if op.cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        Ok(self
            .distribution
            .stage(name, description, items, false, subscriptions))
    }
    pub fn subscription_save(
        &self,
        token: &str,
        location: &str,
    ) -> Result<super::updater::UpdateState> {
        let subscription = self
            .distribution
            .pending
            .lock()
            .unwrap()
            .get(token)
            .filter(|p| p.created.elapsed() < Duration::from_secs(900))
            .and_then(|p| p.subscriptions.iter().find(|s| s.location == location))
            .cloned()
            .ok_or_else(|| PluginError::invalid("只能保存當前預覽中的遠程插件列表"))?;
        self.updater.subscription_save(subscription)?;
        Ok(self.update_state())
    }
    pub fn discard_import(&self, token: &str) {
        self.distribution.pending.lock().unwrap().remove(token);
    }
    pub async fn apply_import(
        &self,
        token: &str,
        selected: Vec<String>,
        allow_downgrade: bool,
        install_only: bool,
        request_id: &str,
    ) -> Result<ImportReport> {
        let op = self.distribution.begin(request_id)?;
        let pending = {
            let mut staged = self.distribution.pending.lock().unwrap();
            let pending = staged
                .get(token)
                .filter(|p| p.created.elapsed() < Duration::from_secs(900))
                .ok_or_else(|| PluginError::invalid("導入預覽已過期，請重新讀取"))?;
            if selected.is_empty()
                || selected
                    .iter()
                    .any(|k| !pending.items.iter().any(|c| &c.info.key == k))
            {
                return Err(PluginError::invalid("請選擇有效的插件條目"));
            }
            staged.remove(token).unwrap()
        };
        let mut items = vec![];
        for candidate in pending
            .items
            .iter()
            .filter(|c| selected.contains(&c.info.key))
        {
            let result = async {
                if op.cancel.is_cancelled() {
                    return Err(PluginError::cancelled());
                }
                if let Some(e) = &candidate.info.error {
                    return Err(e.clone());
                }
                let code = match &candidate.code {
                    Some(c) => c.clone(),
                    None => {
                        self.load_document(
                            &candidate.origin.location,
                            candidate.origin.manifest.as_deref(),
                            candidate.guo_hashes.as_ref(),
                            &op.cancel,
                        )
                        .await?
                        .text
                    }
                };
                self.install_code(
                    code,
                    Some((&candidate.info.id, &candidate.info.version)),
                    Some(if pending.updates_only {
                        candidate.info.source.clone()
                    } else {
                        candidate
                            .origin
                            .manifest
                            .as_ref()
                            .unwrap_or(&candidate.origin.location)
                            .clone()
                    }),
                    Some(candidate.origin.clone()),
                    !pending.updates_only && allow_downgrade,
                    if pending.updates_only {
                        None
                    } else {
                        Some(!install_only)
                    },
                    candidate.revision.as_deref(),
                    false,
                    Some(&op.cancel),
                )
                .await
            }
            .await;
            let (plugin, error) = match result {
                Ok(p) => (Some(p), None),
                Err(e) => (None, Some(e)),
            };
            items.push(ImportOutcome {
                key: candidate.info.key.clone(),
                id: candidate.info.id.clone(),
                plugin,
                error,
            });
        }
        self.discard_import(token);
        Ok(ImportReport { items })
    }
    fn update_origin(entry: &IndexEntry) -> Option<PluginOrigin> {
        if let Some(url) = &entry.meta.update_url {
            Some(PluginOrigin {
                kind: "url".into(),
                location: url.clone(),
                manifest: None,
                manifest_name: None,
            })
        } else {
            entry
                .origin
                .clone()
                .filter(|o| (o.kind == "builtin" && o.location == HONGGUO_LOCATION) || remote(o.manifest.as_ref().unwrap_or(&o.location)))
                .or_else(|| {
                    entry
                        .source
                        .as_ref()
                        .filter(|s| remote(s))
                        .map(|url| PluginOrigin {
                            kind: "url".into(),
                            location: url.clone(),
                            manifest: None,
                            manifest_name: None,
                        })
                })
        }
    }
    async fn update_candidate(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Candidate>> {
        let plugin = self.get(id).await?;
        let (entry, revision) = {
            let p = plugin.lock().await;
            (p.entry.clone(), p.revision.clone())
        };
        let origin = Self::update_origin(&entry);
        let Some(origin) = origin else {
            return Err(PluginError::new("UNSUPPORTED", "沒有更新地址"));
        };
        if let Some(location) = &entry.meta.update_url {
            validate_update_location(location, remote_install(&entry))?;
        }
        let mut next_origin = origin.clone();
        let (code, expected_version) = if origin.kind == "manifest" {
            let location = origin
                .manifest
                .as_ref()
                .ok_or_else(|| PluginError::invalid("缺少來源列表"))?;
            let document = self.load_document(location, None, None, cancel).await?;
            if manifest(&document.text)?.is_none() {
                return Err(PluginError::invalid("來源列表已不再是 JSON 插件列表"));
            }
            let (_, _, candidates) = self.candidates(location, document, cancel).await?;
            let mut matching = candidates.into_iter().filter(|c| c.info.id == id);
            let candidate = matching
                .next()
                .ok_or_else(|| PluginError::new("NOT_FOUND", "來源列表已不包含該插件"))?;
            if matching.next().is_some() {
                return Err(PluginError::invalid("來源列表包含重複插件 ID"));
            }
            if let Some(error) = candidate.info.error {
                return Err(error);
            }
            if model::version(&candidate.info.version)? <= model::version(&entry.meta.version)? {
                return Ok(None);
            }
            next_origin = candidate.origin;
            let code = self
                .load_document(
                    &next_origin.location,
                    next_origin.manifest.as_deref(),
                    candidate.guo_hashes.as_ref(),
                    cancel,
                )
                .await?
                .text;
            (code, Some(candidate.info.version))
        } else {
            (
                self.load_document(&origin.location, None, None, cancel)
                    .await?
                    .text,
                None,
            )
        };
        let meta = Self::inspect_document(&code).await?;
        if meta.id != id {
            return Err(PluginError::invalid("更新檔案的插件 ID 不一致"));
        }
        if expected_version.is_some_and(|version| version != meta.version) {
            return Err(PluginError::invalid("更新檔案的版本與來源列表不一致"));
        }
        if model::version(&meta.version)? <= model::version(&entry.meta.version)? {
            return Ok(None);
        }
        // updateUrl selects bytes; it does not replace the original installation provenance.
        Ok(Some(Candidate {
            info: ImportItem {
                key: uuid::Uuid::new_v4().to_string(),
                id: id.into(),
                name: meta.name,
                description: meta.description,
                version: meta.version.clone(),
                source: next_origin.location.clone(),
                installed_version: Some(entry.meta.version),
                error: None,
            },
            origin: if entry.meta.update_url.is_some() {
                entry.origin.unwrap_or(next_origin)
            } else {
                next_origin
            },
            code: Some(code),
            guo_hashes: None,
            revision: Some(revision),
        }))
    }
    pub async fn check_updates(&self, ids: Vec<String>, request_id: &str) -> Result<UpdateCheck> {
        let _work = self
            .updater
            .work
            .try_lock()
            .map_err(|_| PluginError::new("RATE_LIMITED", "已有插件更新檢查或安裝正在運行"))?;
        let (items, statuses) = self.collect_updates(ids, request_id, false).await?;
        self.capture_updates(&items).await?;
        Ok(UpdateCheck {
            preview: self.distribution.stage(
                "插件更新".into(),
                "選擇要安裝的更新。替換時會停止該插件的播放。".into(),
                items,
                true,
                vec![],
            ),
            statuses,
        })
    }
    pub(super) async fn collect_updates(
        &self,
        ids: Vec<String>,
        request_id: &str,
        automatic: bool,
    ) -> Result<(Vec<Candidate>, Vec<UpdateStatus>)> {
        if ids.len() > 500 {
            return Err(PluginError::invalid("更新檢查超過 500 個插件"));
        }
        let op = self.distribution.begin(request_id)?;
        let mut items = vec![];
        let mut statuses = vec![];
        let mut staged_bytes = 0;
        for id in ids {
            if automatic && !self.updater.policy().check_on_startup {
                break;
            }
            let result = async {
                let plugin = self.get(&id).await?;
                let origin = Self::update_origin(&plugin.lock().await.entry)
                    .ok_or_else(|| PluginError::new("UNSUPPORTED", "沒有更新地址"))?;
                let address = origin.manifest.as_ref().unwrap_or(&origin.location);
                if automatic
                    && !self
                        .updater
                        .reserve(&id, address, crate::store::now(), true)?
                {
                    return Ok(None);
                }
                self.update_candidate(&id, &op.cancel).await.map(Some)
            }
            .await;
            if matches!(result, Ok(None)) {
                statuses.push(UpdateStatus {
                    id,
                    status: "skipped".into(),
                    error: None,
                });
                continue;
            }
            let (status, error) = match result {
                Ok(Some(Some(candidate))) => {
                    let size = candidate.code.as_ref().map_or(0, String::len);
                    if staged_bytes + size > 32 * JS_LIMIT {
                        (
                            "failed",
                            Some(PluginError::invalid(
                                "暫存更新已滿，請安裝本批更新後再次檢查",
                            )),
                        )
                    } else {
                        staged_bytes += size;
                        items.push(candidate);
                        ("available", None)
                    }
                }
                Ok(Some(None)) => ("current", None),
                Ok(None) => unreachable!(),
                Err(e) if e.code == "CANCELLED" => return Err(e),
                Err(e) => (
                    if e.code == "UNSUPPORTED" {
                        "noSource"
                    } else {
                        "failed"
                    },
                    Some(e),
                ),
            };
            statuses.push(UpdateStatus {
                id,
                status: status.into(),
                error,
            });
        }
        if op.cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        self.updater.checks_set(statuses.clone())?;
        Ok((items, statuses))
    }
    pub async fn restore_previous(&self, id: &str) -> Result<PluginInfo> {
        // A snapshot is a host-written file, and restoration never rewinds storage or upstream effects.
        let plugin = self.get(id).await?;
        let revision = plugin.lock().await.revision.clone();
        let snapshot: Snapshot = serde_json::from_slice(&std::fs::read(
            plugin_dir(&self.root, id).join("plugin.previous.json"),
        )?)
        .map_err(|_| PluginError::invalid("恢復檔案損壞"))?;
        self.install_code(
            snapshot.code,
            Some((id, &snapshot.entry.meta.version)),
            snapshot.entry.source,
            snapshot.entry.origin,
            true,
            None,
            Some(&revision),
            true,
            None,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distribution_transport_requires_https_and_preserves_local_sources() {
        assert!(validate_distribution_location("https://plugins.example/plugin.js").is_ok());
        assert!(validate_distribution_location("HTTPS://plugins.example/plugin.js").is_ok());
        assert!(validate_distribution_location("/tmp/plugin.js").is_ok());
        assert!(validate_distribution_location("content://provider/plugin.js").is_ok());
        assert!(validate_distribution_location("http://plugins.example/plugin.js").is_err());
        assert!(validate_distribution_location("HTTP://plugins.example/plugin.js").is_err());
        assert!(validate_update_location("https://plugins.example/update.js", true).is_ok());
        assert!(validate_update_location("content://provider/update.js", false).is_ok());
        assert!(validate_update_location("content://provider/update.js", true).is_err());
        assert!(validate_update_location("//files.example/catalog/update.js", true).is_err());
        assert!(validate_update_location("//files.example/catalog/update.js", false).is_err());
        assert!(validate_update_location("updates/plugin.js", true).is_err());
        assert_eq!(
            resolve_entry("https://plugins.example/manifest.json", "plugin.js", None,).unwrap(),
            "https://plugins.example/plugin.js"
        );
        assert!(resolve_entry(
            "https://plugins.example/manifest.json",
            "http://plugins.example/plugin.js",
            None,
        )
        .is_err());
        assert!(resolve_entry(
            "local-manifest.json",
            "http://plugins.example/plugin.js",
            None,
        )
        .is_err());
    }

    #[test]
    fn local_references_preserve_relative_names_and_the_directory_boundary() {
        let root = tempfile::tempdir().unwrap();
        let manifest = root.path().join("manifest.json");
        let resolve = |entry| resolve_entry(manifest.to_str().unwrap(), entry, None);
        assert_eq!(
            Path::new(&resolve("sources/../A%20B.js").unwrap()),
            root.path().join("A B.js")
        );
        assert_eq!(
            resolve("https://example.org/p.js").unwrap(),
            "https://example.org/p.js"
        );
        for entry in [
            "",
            "../one.js",
            "file:///one.js",
            "//example.org/share",
            "a%2fb",
            "x%5cy",
            "C%3a/x",
        ] {
            assert!(resolve(entry).is_err(), "{entry}");
        }
        for name in [
            "CON.js",
            "aux .js",
            "LPT¹.js",
            "NUL",
            "COM3",
            "conout$.js",
            "folder.",
            ".. ",
        ] {
            assert!(!portable_file_name(name), "{name}");
        }
        assert!(portable_file_name("calendar 一.js"));
    }

    #[test]
    fn queued_candidates_reject_every_plaintext_provenance() {
        let candidate = Candidate {
            info: ImportItem {
                key: "key".into(),
                id: "fixture.source".into(),
                name: "Fixture".into(),
                description: String::new(),
                version: "1.1.0".into(),
                source: "https://plugins.example/plugin.js".into(),
                installed_version: Some("1.0.0".into()),
                error: None,
            },
            origin: PluginOrigin {
                kind: "manifest".into(),
                location: "https://plugins.example/plugin.js".into(),
                manifest: Some("http://plugins.example/manifest.json".into()),
                manifest_name: None,
            },
            code: Some("export const meta = {};".into()),
            guo_hashes: None,
            revision: None,
        };
        assert!(validate_candidate_transport(&candidate, false).is_err());
        let mut plaintext_update = candidate;
        plaintext_update.origin.manifest = None;
        plaintext_update.info.source = "http://plugins.example/update.js".into();
        assert!(validate_candidate_transport(&plaintext_update, false).is_err());
    }

    #[tokio::test]
    async fn cancelled_install_waiting_for_mutation_does_not_replace_plugin() {
        let root = tempfile::tempdir().unwrap();
        let manager = PluginManager::with_mode(root.path().into(), Some(false)).unwrap();
        let cancel = CancellationToken::new();
        // Another plugin operation owns the mutation lock while this import is queued.
        let guard = manager.mutation.lock().await;
        let task = manager.install_code(
            include_str!("../tests/fixtures/synthetic.js").into(),
            None,
            None,
            None,
            false,
            Some(true),
            None,
            false,
            Some(&cancel),
        );
        tokio::pin!(task);
        // Poll once to enter the wait before cancelling; no timing assumptions or sleeps.
        assert!(futures_util::poll!(task.as_mut()).is_pending());
        cancel.cancel();
        let result = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("cancelled import must finish without waiting for another mutation")
            .err()
            .unwrap();
        assert_eq!(result.code, "CANCELLED");
        assert!(manager.list().await.is_empty());
        assert!(!root.path().join("fixture.source/plugin.js").exists());
        drop(guard);
    }
}
