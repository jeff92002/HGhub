//! Loopback transport. Every resource retains its provider and request environment.
use crate::{
    network::{self, Network},
    store::now,
    wire::Transfer,
    PluginError, PluginManager, Result,
};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, Method, Response, StatusCode},
    routing::get,
    Router,
};
use base64::Engine;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap, HashSet},
    hash::{Hash, Hasher},
    ops::Deref,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const MAX_RESOURCE: usize = 8 * 1024 * 1024;
const MAX_SESSION_METADATA: usize = 8 * 1024 * 1024;
const MAX_SESSION_RESOURCES: usize = 50_000;
const MAX_HLS_URI_REFERENCES: usize = 4_096;
static MEDIA_TRANSFERS: once_cell::sync::Lazy<Arc<tokio::sync::Semaphore>> =
    once_cell::sync::Lazy::new(|| Arc::new(tokio::sync::Semaphore::new(6)));
static IMAGE_TRANSFERS: once_cell::sync::Lazy<Arc<tokio::sync::Semaphore>> =
    once_cell::sync::Lazy::new(|| Arc::new(tokio::sync::Semaphore::new(2)));
mod preload;
mod refresh;
mod subtitles;
#[derive(Default)]
pub struct MediaSessions {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    base: tokio::sync::OnceCell<String>,
    shutdown: CancellationToken,
    preload_gate: tokio::sync::Mutex<()>,
    foreground: Arc<AtomicUsize>,
    refreshing: Mutex<HashMap<String, tokio::sync::watch::Sender<Option<Result<PreparedMedia>>>>>,
    refresh_waiters: Mutex<HashMap<String, CancellationToken>>,
}
struct Foreground(Arc<AtomicUsize>);
impl Drop for Foreground {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
// A paused downstream cannot keep an upstream socket and transfer slot forever.
fn transfer_body(
    body: Body,
    permit: tokio::sync::OwnedSemaphorePermit,
    foreground: Option<Foreground>,
    cancel: CancellationToken,
    idle: Duration,
) -> Body {
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    tokio::spawn(async move {
        let _lease = (permit, foreground);
        let mut stream = body.into_data_stream();
        loop {
            let slot = tokio::select! {
                _ = cancel.cancelled() => break,
                result = tokio::time::timeout(idle, sender.reserve()) => match result {
                    Ok(Ok(slot)) => slot,
                    _ => break,
                },
            };
            let next = tokio::select! {
                _ = cancel.cancelled() => break,
                _ = sender.closed() => break,
                result = tokio::time::timeout(idle, stream.next()) => result,
            };
            match next {
                Ok(Some(Ok(bytes))) => slot.send(Ok(bytes)),
                Ok(Some(Err(error))) => { slot.send(Err(std::io::Error::other(error))); break; }
                Ok(None) => break,
                Err(_) => {
                    slot.send(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "媒體傳送逾時")));
                    break;
                }
            }
        }
    });
    Body::from_stream(futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|chunk| (chunk, receiver))
    }))
}

struct Session {
    version: u64,
    refresh_input: Option<refresh::Input>,
    prepared: Mutex<Option<PreparedMedia>>,
    playback: AtomicBool,
    providers: BTreeMap<String, (Arc<Network>, String, u64)>,
    cancel: CancellationToken,
    resources: Mutex<Resources>,
    expires_at: Option<u64>,
    cache: preload::Cache,
}
#[derive(Clone, PartialEq)]
struct Resource {
    url: String,
    kind: String,
    context: Arc<ResourceContext>,
}
#[derive(PartialEq)]
struct ResourceContext {
    provider: String,
    headers: Value,
    redirect_headers: network::HeaderNames,
    subtitle_format: Option<String>,
    transforms: Value,
    credential_origin: String,
    fingerprint: u64,
}
impl Eq for Resource {}
impl Eq for ResourceContext {}
#[derive(Default, Clone)]
struct Resources {
    all: Vec<Resource>,
    indexes: HashMap<Resource, usize>,
    contexts: HashSet<usize>,
    metadata_bytes: usize,
}
fn hash_json(value: &Value, state: &mut impl Hasher) {
    match value {
        Value::Null => 0u8.hash(state),
        Value::Bool(value) => {
            1u8.hash(state);
            value.hash(state);
        }
        Value::Number(value) => {
            2u8.hash(state);
            value.to_string().hash(state);
        }
        Value::String(value) => {
            3u8.hash(state);
            value.hash(state);
        }
        Value::Array(values) => {
            4u8.hash(state);
            values.len().hash(state);
            for value in values {
                hash_json(value, state);
            }
        }
        Value::Object(values) => {
            5u8.hash(state);
            values.len().hash(state);
            let mut keys = values.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            for key in keys {
                key.hash(state);
                hash_json(&values[key], state);
            }
        }
    }
}
impl ResourceContext {
    fn new(
        provider: String,
        headers: Value,
        redirect_headers: network::HeaderNames,
        subtitle_format: Option<String>,
        transforms: Value,
        credential_origin: String,
    ) -> Arc<Self> {
        let mut context = Self {
            provider,
            headers,
            redirect_headers,
            subtitle_format,
            transforms,
            credential_origin,
            fingerprint: 0,
        };
        let mut fingerprint = DefaultHasher::new();
        context.provider.hash(&mut fingerprint);
        hash_json(&context.headers, &mut fingerprint);
        let mut names: Vec<_> = context.redirect_headers.iter().map(|name| name.as_str()).collect();
        names.sort_unstable();
        names.hash(&mut fingerprint);
        context.subtitle_format.hash(&mut fingerprint);
        hash_json(&context.transforms, &mut fingerprint);
        context.credential_origin.hash(&mut fingerprint);
        context.fingerprint = fingerprint.finish();
        Arc::new(context)
    }

    fn metadata_bytes(&self) -> usize {
        self.provider
            .len()
            .saturating_add(self.headers.to_string().len())
            .saturating_add(self.redirect_headers.iter().map(|name| name.as_str().len() + std::mem::size_of_val(name)).sum::<usize>())
            .saturating_add(self.subtitle_format.as_ref().map_or(0, |value| value.len()))
            .saturating_add(self.transforms.to_string().len())
            .saturating_add(self.credential_origin.len())
            .saturating_add(std::mem::size_of::<Self>())
    }
}
impl Deref for Resource {
    type Target = ResourceContext;

    fn deref(&self) -> &Self::Target {
        &self.context
    }
}
impl Hash for Resource {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.url.hash(state);
        self.kind.hash(state);
        self.context.fingerprint.hash(state);
    }

}
impl Resources {
    fn register(&mut self, resource: Resource) -> Result<usize> {
        if let Some(index) = self.indexes.get(&resource) {
            return Ok(*index);
        }
        if self.all.len() >= MAX_SESSION_RESOURCES {
            return Err(PluginError::invalid("媒體會話資源數量超限"));
        }
        let context = Arc::as_ptr(&resource.context) as usize;
        let context_bytes = if self.contexts.contains(&context) {
            0
        } else {
            resource.context.metadata_bytes()
        };
        let entry_bytes = resource
            .url
            .len()
            .saturating_add(resource.kind.len())
            .saturating_mul(2)
            .saturating_add(std::mem::size_of::<Resource>() * 2)
            .saturating_add(std::mem::size_of::<usize>());
        let metadata_bytes = self
            .metadata_bytes
            .saturating_add(context_bytes)
            .saturating_add(entry_bytes);
        if metadata_bytes > MAX_SESSION_METADATA {
            return Err(PluginError::invalid("媒體會話資源描述超過內存預算"));
        }
        let index = self.all.len();
        self.all.push(resource.clone());
        self.indexes.insert(resource, index);
        self.contexts.insert(context);
        self.metadata_bytes = metadata_bytes;
        Ok(index)
    }

    fn get(&self, index: usize) -> Option<&Resource> {
        self.all.get(index)
    }

    fn first(&self) -> Option<&Resource> {
        self.all.first()
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedMedia {
    pub version: u64,
    pub session_id: String,
    pub url: String,
    pub format: String,
    pub provider_id: String,
    pub playback: Value,
    /// Display-only choices; never expose provider URLs, headers or transform keys.
    pub choices: Value,
}
#[derive(Clone, Default)]
pub struct PlaybackSelection {
    pub stream_index: usize,
    pub resolver_id: Option<String>,
    pub resolver_host: Option<String>,
    pub resolver_servers: BTreeMap<String, String>,
    pub resolver_stream_index: usize,
}
fn stream_choices(playback: &Value) -> Value {
    json!(playback["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, stream)| {
            let mut item = json!({"index": index});
            for key in [
                "label", "height", "bitrate", "codec", "kind", "format", "serverId",
            ] {
                if let Some(value) = stream.get(key) {
                    item[key] = value.clone();
                }
            }
            item
        })
        .collect::<Vec<_>>())
}
impl MediaSessions {
    pub fn has_playback(&self) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .values()
            .any(|s| !s.cancel.is_cancelled() && s.playback.load(Ordering::Acquire))
    }
    pub fn activity(&self, id: &str, playing: bool, version: Option<u64>) -> Result<()> {
        let all = self.sessions.lock().unwrap();
        let session = all
            .get(id)
            .ok_or_else(|| PluginError::new("NOT_FOUND", "媒體會話已釋放"))?;
        if version.is_none_or(|v| v == session.version) {
            session.playback.store(playing, Ordering::Release);
        }
        Ok(())
    }
    pub fn cancel_preload(&self, id: &str) {
        if let Some(s) = self.sessions.lock().unwrap().get(id) {
            s.cache.cancel();
        }
    }
    pub fn release_plugin(&self, id: &str) {
        self.sessions.lock().unwrap().retain(|_, s| {
            if s.providers.contains_key(id) {
                s.cancel.cancel();
                false
            } else {
                true
            }
        });
    }
    pub fn release(&self, id: &str) {
        if let Some(s) = self.sessions.lock().unwrap().remove(id) {
            s.cancel.cancel();
        }
    }
    pub async fn start(manager: &Arc<PluginManager>) -> Result<String> {
        let weak = Arc::downgrade(manager);
        let shutdown = manager.sessions.shutdown.clone();
        manager
            .sessions
            .base
            .get_or_try_init(|| async move {
                let listener =
                    tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
                let base = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
                let router = Router::new()
                    .route(
                        "/hpp/:session/:resource",
                        get(serve_resource).head(serve_resource).options(preflight),
                    )
                    .with_state(weak);
                tokio::spawn(async move {
                    let _ = axum::serve(listener, router)
                        .with_graceful_shutdown(shutdown.cancelled_owned())
                        .await;
                });
                Ok::<_, PluginError>(base)
            })
            .await
            .cloned()
    }
}
impl Drop for MediaSessions {
    fn drop(&mut self) {
        self.shutdown.cancel();
        for s in self.sessions.lock().unwrap().values() {
            s.cancel.cancel();
        }
    }
}
impl Session {
    async fn validate_providers(&self, manager: &PluginManager) -> Result<()> {
        for (owner, (network, revision, account_epoch)) in &self.providers {
            if network.account_epoch() != *account_epoch
                || !manager.revision(owner).await.is_ok_and(|v| v == *revision)
                || network.account_epoch() != *account_epoch
            {
                return Err(PluginError::cancelled());
            }
        }
        Ok(())
    }
    fn register(&self, resource: Resource) -> Result<usize> {
        self.resources.lock().unwrap().register(resource)
    }
}
#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn idle_media_body_releases_slot_without_a_downstream_read() {
        let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let permit = gate.clone().acquire_owned().await.unwrap();
        let pending = futures_util::stream::pending::<std::io::Result<axum::body::Bytes>>();
        let _body = super::transfer_body(axum::body::Body::from_stream(pending), permit, None,
            tokio_util::sync::CancellationToken::new(), std::time::Duration::from_millis(10));
        let _next = tokio::time::timeout(std::time::Duration::from_secs(2), gate.acquire()).await.unwrap().unwrap();
    }

    use super::*;

    #[test]
    fn resolver_matches_host_patterns() {
        assert!(super::matches(
            "api.example.com",
            "https://api.example.com:8443/a?x=1"
        ));
        assert!(super::matches("*.example.com", "https://a.b.example.com/a"));
        assert!(!super::matches("*.example.com", "https://example.com/a"));
        assert!(!super::matches(
            "example.com",
            "https://example.com.evil.test/"
        ));
        assert!(super::matches("*", "https://any.example/a"));
        assert!(super::matches(
            "API.Example.com",
            "https://api.example.com/a"
        ));
        assert!(!super::matches("*", "not a URL"));
        assert!(super::matches(
            "page.example",
            "https://PAGE.EXAMPLE./watch"
        ));
        assert!(super::matches("*.example", "https://page.example./watch"));
        assert!(super::matches("[::1]", "http://[::1]/watch"));
    }

    #[test]
    fn resources_reuse_indexes_and_shared_context() {
        let mut resources = Resources::default();
        let first = resource(
            "fixture",
            &json!({"url":"https://media.example/one.ts"}),
            (json!({"referer":"https://media.example/"}), Default::default()),
            "segment",
        )
        .unwrap();
        let context = first.context.clone();
        assert_eq!(resources.register(first.clone()).unwrap(), 0);
        assert_eq!(resources.register(first).unwrap(), 0);
        assert_eq!(
            resources
                .register(Resource {
                    url: "https://media.example/two.ts".into(),
                    kind: "segment".into(),
                    context: context.clone(),
                })
                .unwrap(),
            1
        );
        assert_eq!(resources.all.len(), 2);
        assert!(Arc::ptr_eq(&resources.all[0].context, &context));
        assert!(Arc::ptr_eq(
            &resources.all[0].context,
            &resources.all[1].context
        ));
    }

    #[test]
    fn resources_reject_metadata_growth_before_insertion() {
        let mut resources = Resources {
            metadata_bytes: MAX_SESSION_METADATA,
            ..Default::default()
        };
        let item = resource(
            "fixture",
            &json!({"url":"https://media.example/segment.ts"}),
            (json!({}), Default::default()),
            "segment",
        )
        .unwrap();
        let error = resources.register(item).unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
        assert!(resources.all.is_empty());
        assert!(resources.indexes.is_empty());
    }

    #[test]
    fn hls_rewrite_preserves_supported_uri_forms() {
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nvariant.m3u8\nsegment.ts\n";
        let mut seen = vec![];
        let output = rewrite_hls(text, &CancellationToken::new(), |raw, kind| {
            seen.push((raw.to_string(), kind.to_string()));
            Ok(format!("local/{raw}"))
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                ("key.bin".to_string(), "key".to_string()),
                ("variant.m3u8".to_string(), "playlist".to_string()),
                ("segment.ts".to_string(), "segment".to_string()),
            ]
        );
        assert!(output.contains("URI=\"local/key.bin\""));
        assert!(output.contains("local/variant.m3u8"));
        assert!(output.contains("local/segment.ts"));
    }

    #[test]
    fn image_playlist_is_brokered_and_steering_is_omitted() {
        let text = "#EXTM3U\n#EXT-X-CONTENT-STEERING:SERVER-URI=\"steering.json\"\n#EXT-X-IMAGE-STREAM-INF:BANDWIDTH=1000,URI=\"tiles,index.m3u8\"\n";
        let output = rewrite_hls(text, &CancellationToken::new(), |reference, kind| {
            assert_eq!((reference, kind), ("tiles,index.m3u8", "playlist"));
            Ok("local/image-playlist".into())
        })
        .unwrap();
        assert!(!output.contains("steering.json"));
        assert!(output.contains("URI=\"local/image-playlist\""));
    }

    #[test]
    fn hls_rewrite_rejects_excess_references_before_registration() {
        let mut text = "#EXTM3U\n".to_string();
        for index in 0..=MAX_HLS_URI_REFERENCES {
            text.push_str(&format!("segment-{index}.ts\n"));
        }
        let mut rewrites = 0;
        let error = rewrite_hls(&text, &CancellationToken::new(), |_, _| {
            rewrites += 1;
            Ok(String::new())
        })
        .unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
        assert_eq!(rewrites, 0);
    }

    #[test]
    fn hls_rewrite_observes_cancellation() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let mut rewrites = 0;
        let error = rewrite_hls("#EXTM3U\nsegment.ts\n", &cancel, |_, _| {
            rewrites += 1;
            Ok(String::new())
        })
        .unwrap_err();
        assert_eq!(error.code, "CANCELLED");
        assert_eq!(rewrites, 0);
    }

    #[test]
    fn subtitle_resources_require_supported_string_formats() {
        for track in [
            json!({"url":"https://media.example/subtitle"}),
            json!({"url":"https://media.example/subtitle","format":null}),
            json!({"url":"https://media.example/subtitle","format":1}),
            json!({"url":"https://media.example/subtitle","format":"unknown"}),
        ] {
            let error = super::resource("fixture", &track, (json!({}), Default::default()), "subtitle")
                .err()
                .unwrap();
            assert_eq!(error.code, "INVALID_ARGUMENT");
        }
        for format in ["vtt", "srt", "ass"] {
            let track = json!({"url":"https://media.example/subtitle","format":format});
            let resource = super::resource("fixture", &track, (json!({}), Default::default()), "subtitle").unwrap();
            assert_eq!(resource.context.subtitle_format.as_deref(), Some(format));
        }
    }
}

fn origin(raw: &str) -> Result<String> {
    Ok(url::Url::parse(raw)
        .map_err(|_| PluginError::invalid("媒體 URL 無效"))?
        .origin()
        .ascii_serialization())
}
fn effective_headers(
    meta: &crate::model::Meta,
    resource: &Value,
) -> Result<(Value, network::HeaderNames)> {
    let mut h = network::headers(&json!(meta.default_headers))?;
    let mut redirect_headers = network::redirect_headers(&json!(meta.default_redirect_headers))?;
    let extra = network::headers(&resource["headers"])?;
    for name in extra.keys() {
        redirect_headers.remove(name);
    }
    redirect_headers.extend(network::redirect_headers(&resource["redirectHeaders"])?);
    h.extend(extra);
    redirect_headers.retain(|name| h.contains_key(name));
    Ok((
        json!(h
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect::<BTreeMap<_, _>>()),
        redirect_headers,
    ))
}
fn resource(
    provider: &str,
    stream: &Value,
    (headers, redirect_headers): (Value, network::HeaderNames),
    kind: &str,
) -> Result<Resource> {
    let url = stream["url"]
        .as_str()
        .ok_or_else(|| PluginError::invalid("資源缺少 URL"))?
        .to_string();
    let subtitle_format = if kind == "subtitle" {
        let format = stream
            .get("format")
            .and_then(Value::as_str)
            .ok_or_else(|| PluginError::invalid("字幕資源格式無效"))?;
        if !matches!(format, "vtt" | "srt" | "ass") {
            return Err(PluginError::invalid("字幕資源格式無效"));
        }
        Some(format.into())
    } else {
        None
    };
    let mut transforms = stream["transforms"].clone();
    if let Some(key) = stream.get("guoHlsKey") {
        if kind != "playlist" || !(transforms.is_null() || transforms.is_object())
            || key.as_str().is_none_or(|s| s.len() != 24) {
            return Err(PluginError::invalid("小果 HLS 金鑰格式無效"));
        }
        transforms["guoHlsKey"] = key.clone();
    }
    let context = ResourceContext::new(
        provider.into(),
        headers,
        redirect_headers,
        subtitle_format,
        transforms,
        origin(&url)?,
    );
    Ok(Resource {
        url,
        kind: kind.into(),
        context,
    })
}
fn matches(pattern: &str, value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let Ok(host) = crate::resolver_preferences::hostname(host) else {
        return false;
    };
    if pattern == "*" {
        true
    } else if let Some(domain) = pattern.strip_prefix("*.") {
        let Ok(domain) = crate::resolver_preferences::hostname(domain) else {
            return false;
        };
        host.len() > domain.len() + 1 && host.ends_with(&format!(".{domain}"))
    } else {
        crate::resolver_preferences::hostname(pattern).is_ok_and(|pattern| host == pattern)
    }
}
impl PluginManager {
    pub async fn prepare_assets(
        self: &Arc<Self>,
        plugin_id: &str,
        assets: Vec<Value>,
        existing_id: Option<&str>,
    ) -> Result<Value> {
        if assets.len() > 200 {
            return Err(PluginError::invalid("圖片批次過大"));
        }
        let base = MediaSessions::start(self).await?;
        let meta = self.meta(plugin_id).await?;
        let (id, session) = if let Some(id) = existing_id {
            let session = self.sessions.sessions.lock().unwrap().get(id).cloned()
                .filter(|session| session.refresh_input.is_none() && session.providers.contains_key(plugin_id))
                .ok_or_else(PluginError::cancelled)?;
            session.validate_providers(self).await?;
            (id.to_owned(), session)
        } else {
            let network = self.network(plugin_id).await?;
            let providers = BTreeMap::from([(
                plugin_id.into(),
                (
                    network.clone(),
                    self.revision(plugin_id).await?,
                    network.account_epoch(),
                ),
            )]);
            let session = Arc::new(Session {
                version: 0,
                refresh_input: None,
                prepared: Mutex::new(None),
                playback: AtomicBool::new(false),
                providers,
                cancel: CancellationToken::new(),
                resources: Mutex::new(Resources::default()),
                expires_at: None,
                cache: Default::default(),
            });
            (uuid::Uuid::new_v4().to_string(), session)
        };
        let mut additions = Vec::with_capacity(assets.len());
        for asset in assets {
            let asset = crate::model::resource(asset, meta.allow_insecure_http)?;
            let mut asset = if let Some(url) = asset.as_str() {
                json!({"url":url})
            } else {
                asset
            };
            asset["transforms"] = json!({"image":asset["transform"]});
            additions.push(resource(
                plugin_id,
                &asset,
                effective_headers(&meta, &asset)?,
                "image",
            )?);
        }
        session.validate_providers(self).await?;
        let mut all = self.sessions.sessions.lock().unwrap();
        if existing_id.is_some() && !all.get(&id).is_some_and(|current| Arc::ptr_eq(current, &session)) {
            return Err(PluginError::cancelled());
        }
        if existing_id.is_none() && all.len() >= 64 {
            return Err(PluginError::new("RATE_LIMITED", "媒體會話數量超限"));
        }
        let mut urls = Vec::with_capacity(additions.len());
        {
            let mut resources = session.resources.lock().unwrap();
            let mut batch = resources.clone();
            for image in additions {
                let index = batch.register(image)?;
                urls.push(format!("{base}/hpp/{id}/{index}"));
            }
            if batch.all.len() > 200 {
                return Err(PluginError::invalid("圖片批次過大"));
            }
            *resources = batch;
        }
        all.insert(id.clone(), session);
        Ok(json!({"sessionId":id,"urls":urls}))
    }
    pub async fn prepare_media(
        self: &Arc<Self>,
        plugin_id: &str,
        params: Value,
        stream_index: usize,
        resolver_id: Option<String>,
        request_id: String,
    ) -> Result<PreparedMedia> {
        self.prepare_media_selected(
            plugin_id,
            params,
            PlaybackSelection {
                stream_index,
                resolver_id,
                ..Default::default()
            },
            request_id,
        )
        .await
    }
    pub async fn prepare_media_selected(
        self: &Arc<Self>,
        plugin_id: &str,
        params: Value,
        selection: PlaybackSelection,
        request_id: String,
    ) -> Result<PreparedMedia> {
        self.prepare_content_selected(
            plugin_id,
            "media.resolvePlayback",
            params,
            selection,
            request_id,
        )
        .await
    }
    pub async fn prepare_content_selected(
        self: &Arc<Self>,
        plugin_id: &str,
        method: &str,
        params: Value,
        selection: PlaybackSelection,
        request_id: String,
    ) -> Result<PreparedMedia> {
        let _playback = self.playback_gate.read().await;
        if !matches!(
            method,
            "media.resolvePlayback" | "live.resolve" | "articles.getDetail"
        ) {
            return Err(PluginError::invalid("未知播放能力"));
        }
        let budget = self
            .meta(plugin_id)
            .await?
            .budget(if method == "articles.getDetail" {
                "media.resolvePlayback"
            } else {
                method
            });
        let result = tokio::time::timeout(
            budget,
            self.prepare_inner(
                plugin_id,
                method,
                params,
                selection,
                request_id.clone(),
                None,
            ),
        )
        .await;
        if result.is_err() {
            self.cancel(&request_id).await;
        }
        result.unwrap_or_else(|_| Err(PluginError::timeout()))
    }
    async fn prepare_inner(
        self: &Arc<Self>,
        plugin_id: &str,
        method: &str,
        params: Value,
        selection: PlaybackSelection,
        request_id: String,
        replacement: Option<(String, Arc<Session>)>,
    ) -> Result<PreparedMedia> {
        let mut refresh_input = refresh::Input {
            plugin_id: plugin_id.into(),
            method: method.into(),
            params: params.clone(),
            selection: selection.clone(),
        };
        let base = MediaSessions::start(self).await?;
        let mut providers = BTreeMap::new();
        providers.insert(plugin_id.to_string(), self.playback_provider(plugin_id).await?);
        let mut playback = self
            .call(
                plugin_id,
                method,
                if method == "articles.getDetail" {
                    json!({"id":params["articleId"]})
                } else {
                    params.clone()
                },
                request_id.clone(),
            )
            .await?;
        if method == "articles.getDetail" {
            // Article metadata never becomes media-session transport configuration.
            playback = crate::model::playback(
                json!({"streams":playback["streams"]}),
                self.meta(plugin_id).await?.allow_insecure_http,
                false,
            )?;
        }
        let mut selected = playback["streams"]
            .get(selection.stream_index)
            .cloned()
            .ok_or_else(|| PluginError::invalid("播放流序號不存在"))?;
        let mut provider = plugin_id.to_string();
        let mut choices = json!({"source": {
            "pluginId": plugin_id, "servers": playback["servers"].as_array().cloned().unwrap_or_default(),
            "streams": stream_choices(&playback), "streamIndex": selection.stream_index,
            "serverId": selected.get("serverId").or_else(|| params.get("serverId"))
        }});
        let mut subtitle_providers = playback["subtitles"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|s| (provider.clone(), s))
            .collect::<Vec<_>>();
        if selected["kind"] == "page" {
            let url = selected["url"].as_str().unwrap();
            let host = crate::resolver_preferences::hostname(
                url::Url::parse(url).unwrap().host_str().unwrap(),
            )?;
            // An explicit provider declared by the stream takes precedence over a saved UI preference.
            let forced = selected["resolverId"].as_str().is_some();
            let wanted = selected["resolverId"]
                .as_str()
                .map(String::from)
                .or_else(|| {
                    selection
                        .resolver_id
                        .filter(|_| selection.resolver_host.as_ref().is_none_or(|h| h == &host))
                });
            let installed = self
                .list()
                .await
                .into_iter()
                .filter(|p| {
                    p.enabled
                        && p.meta.kind == "resolver"
                        && matches!(p.status.as_str(), "ready" | "unloaded")
                })
                .collect::<Vec<_>>();
            let matching = installed
                .iter()
                .filter(|p| p.meta.matches.iter().any(|m| matches(m, url)))
                .collect::<Vec<_>>();
            let offered = if matching.is_empty() {
                installed.iter().collect::<Vec<_>>()
            } else {
                matching.clone()
            };
            choices["resolverRoute"] = json!({"host":host,"forced":forced,
                "resolvers":offered.iter().map(|p|json!({"id":p.meta.id,"name":p.meta.name})).collect::<Vec<_>>()});
            let saved = self.resolver_preferences.get().get(&host).cloned();
            let resolver = if let Some(id) = wanted {
                installed.iter().find(|p| p.meta.id == id).ok_or_else(|| {
                    let mut e = PluginError::new("UNSUPPORTED", "指定解析器不可用");
                    e.playback_choices = Some(choices.clone());
                    e
                })?
            } else if let Some(saved) = matching.iter().find(|p| saved.as_ref() == Some(&p.meta.id))
            {
                saved
            } else if matching.len() == 1 {
                matching[0]
            } else {
                let mut e = PluginError::new(
                    "INTERACTION_REQUIRED",
                    if matching.is_empty() {
                        "該來源需要安裝或手動選擇解析器"
                    } else {
                        "請選擇匹配的解析器"
                    },
                );
                e.details = Some(
                    json!({"resolverHost":host,"resolvers":offered.iter().map(|p|json!({"id":p.meta.id,"name":p.meta.name})).collect::<Vec<_>>()}),
                );
                e.playback_choices = Some(choices.clone());
                return Err(e);
            };
            provider = resolver.meta.id.clone();
            choices["resolverRoute"]["selectedId"] = json!(provider);
            providers.insert(provider.clone(), self.playback_provider(&provider).await?);
            let resolver_server_id = selection.resolver_servers.get(&provider).cloned();
            let resolver_headers =
                network::non_credential_headers(&selected["resolverHeaders"])?;
            let mut resolver_params = json!({"url":url,"headers":resolver_headers,"reason":params["reason"],"codecs":params["codecs"]});
            if let Some(height) = params.get("maxHeight") {
                resolver_params["maxHeight"] = height.clone();
            }
            if let Some(server) = &resolver_server_id.as_ref().filter(|s| !s.is_empty()) {
                resolver_params["serverId"] = json!(server);
            }
            let resolved = self
                .call(&provider, "resolver.resolve", resolver_params, request_id)
                .await
                .map_err(|mut e| {
                    e.playback_choices = Some(choices.clone());
                    e
                })?;
            selected = resolved["streams"]
                .get(selection.resolver_stream_index)
                .cloned()
                .ok_or_else(|| PluginError::internal("解析器沒有可播放流"))?;
            choices["resolver"] = json!({"pluginId":provider,"name":resolver.meta.name,
                "servers":resolved["servers"].as_array().cloned().unwrap_or_default(),
                "streams":stream_choices(&resolved),"streamIndex":selection.resolver_stream_index,
                "serverId":selected.get("serverId").cloned().or_else(|| resolver_server_id.filter(|s| !s.is_empty()).map(Value::String))
            });
            subtitle_providers.extend(
                resolved["subtitles"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| (provider.clone(), s)),
            );
            for key in ["durationSec", "resumeSec", "skip"] {
                if let Some(v) = resolved.get(key) {
                    playback[key] = v.clone();
                }
            }
            playback["expiresAt"] = json!([
                playback["expiresAt"].as_u64(),
                resolved["expiresAt"].as_u64()
            ]
            .into_iter()
            .flatten()
            .min());
            playback["streams"] = resolved["streams"].clone();
        }
        if selected["kind"] == "external" {
            let destination = crate::model::external_url(selected["url"].as_str().unwrap())?;
            choices["external"] = json!({"pluginId":provider,"pluginName":self.meta(&provider).await?.name,
                "scheme":destination.scheme,"host":destination.host,"url":destination.canonical,"app":selected["external"]["app"],"mime":selected["external"]["mime"],"expiresAt":playback["expiresAt"]});
            let mut e = PluginError::new("INTERACTION_REQUIRED", "該流需要在外部應用中打開");
            e.playback_choices = Some(choices);
            return Err(e);
        }
        let format = selected["format"].as_str().unwrap_or("").to_string();
        if !matches!(format.as_str(), "hls" | "progressive") {
            let mut e = PluginError::new("UNSUPPORTED", "當前播放器尚不支持該媒體格式");
            e.playback_choices = Some(choices);
            return Err(e);
        }
        if format == "progressive"
            && selected["transforms"]
                .as_object()
                .is_some_and(|v| !v.is_empty())
        {
            return Err(PluginError::new(
                "UNSUPPORTED",
                "不支持對完整普通影片執行字節變換",
            ));
        }
        if let Some(server) = choices["source"]["serverId"].as_str() {
            refresh_input.params["serverId"] = json!(server);
        }
        if let Some(resolver) = choices["resolver"]["pluginId"].as_str() {
            refresh_input.selection.resolver_id = Some(resolver.into());
            refresh_input.selection.resolver_host =
                choices["resolverRoute"]["host"].as_str().map(String::from);
            if let Some(server) = choices["resolver"]["serverId"].as_str() {
                refresh_input
                    .selection
                    .resolver_servers
                    .insert(resolver.into(), server.into());
            }
        }
        let session = Arc::new(Session {
            version: replacement.as_ref().map_or(0, |(_, old)| old.version + 1),
            refresh_input: Some(refresh_input),
            prepared: Mutex::new(None),
            playback: AtomicBool::new(params["reason"] != "preload"),
            providers,
            cancel: CancellationToken::new(),
            resources: Mutex::new(Resources::default()),
            expires_at: playback["expiresAt"].as_u64(),
            cache: Default::default(),
        });
        let root = session.register(resource(
            &provider,
            &selected,
            effective_headers(&self.meta(&provider).await?, &selected)?,
            if format == "hls" { "playlist" } else { "media" },
        )?)?;
        let id = replacement
            .as_ref()
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), |(id, _)| id.clone());
        let mut subtitles = vec![];
        let default_track = subtitle_providers
            .iter()
            .position(|(owner, track)| {
                owner == &provider && track["format"] != "ass" && track["default"] == true
            })
            .or_else(|| {
                subtitle_providers
                    .iter()
                    .position(|(_, track)| track["format"] != "ass" && track["default"] == true)
            });
        for (track_index, (owner, mut track)) in subtitle_providers.into_iter().enumerate() {
            if track["format"] == "ass" {
                continue;
            }
            let index = session.register(resource(
                &owner,
                &track,
                effective_headers(&self.meta(&owner).await?, &track)?,
                "subtitle",
            )?)?;
            track["url"] = json!(format!("{base}/hpp/{id}/{index}?v={}", session.version));
            if track["format"] == "srt" {
                track["format"] = json!("vtt");
            }
            if track.get("default").is_some() {
                track["default"] = json!(default_track == Some(track_index));
            }
            if let Some(o) = track.as_object_mut() {
                o.remove("headers");
            }
            subtitles.push(track);
        }
        playback["subtitles"] = json!(subtitles);
        playback.as_object_mut().unwrap().remove("streams");
        session.validate_providers(self).await?;
        let mut all = self.sessions.sessions.lock().unwrap();
        if replacement.is_none() && all.len() >= 64 {
            return Err(PluginError::new(
                "RATE_LIMITED",
                "媒體會話數量超限，請關閉閒置播放",
            ));
        }
        if let Some((_, old)) = &replacement {
            if old.cancel.is_cancelled()
                || !all
                    .get(&id)
                    .is_some_and(|current| Arc::ptr_eq(current, old))
            {
                return Err(PluginError::cancelled());
            }
            session
                .playback
                .store(old.playback.load(Ordering::Acquire), Ordering::Release);
        }
        let prepared = PreparedMedia {
            version: session.version,
            session_id: id.clone(),
            url: format!("{base}/hpp/{id}/{root}?v={}", session.version),
            format,
            provider_id: provider,
            playback,
            choices,
        };
        *session.prepared.lock().unwrap() = Some(prepared.clone());
        all.insert(id, session);
        if let Some((_, old)) = replacement {
            old.cancel.cancel();
            old.cache.cancel();
        }
        Ok(prepared)
    }
}
async fn preflight() -> Response<Body> {
    cors(Response::builder().status(204).body(Body::empty()).unwrap())
}
fn cors(mut r: Response<Body>) -> Response<Body> {
    for (k, v) in [
        ("access-control-allow-origin", "*"),
        ("access-control-allow-methods", "GET, HEAD, OPTIONS"),
        ("access-control-allow-headers", "Range, If-Range"),
        (
            "access-control-expose-headers",
            "Content-Range, Accept-Ranges, Content-Length",
        ),
    ] {
        r.headers_mut()
            .insert(k, axum::http::HeaderValue::from_static(v));
    }
    r
}
async fn serve_resource(
    State(weak): State<Weak<PluginManager>>,
    Path((id, index)): Path<(String, usize)>,
    Query(query): Query<HashMap<String, String>>,
    method: Method,
    headers: HeaderMap,
) -> Response<Body> {
    let result = async {
        let manager = weak.upgrade().ok_or_else(PluginError::cancelled)?;
        let session = manager
            .sessions
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| PluginError::new("NOT_FOUND", "媒體會話已釋放"))?;
        if session.cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        let version = query.get("v").map(|v| v.parse::<u64>()).transpose().map_err(|_| PluginError::invalid("媒體版本無效"))?.unwrap_or(0);
        if version != session.version { return Err(PluginError::cancelled()); }
        let pending = manager.sessions.refreshing.lock().unwrap().get(&id).map(|task| task.subscribe());
        if let Some(mut pending) = pending {
            loop {
                if let Some(result) = pending.borrow().clone() {
                    result?;
                    return Err(PluginError::cancelled());
                }
                tokio::select! {
                    _ = session.cancel.cancelled() => return Err(PluginError::cancelled()),
                    changed = pending.changed() => changed.map_err(|_| PluginError::internal("媒體刷新缺少結果"))?,
                }
            }
        }
        session.validate_providers(&manager).await?;
        if session.expires_at.is_some_and(|t| t <= now()) {
            return Err(PluginError::new(
                "AUTH_EXPIRED",
                "播放地址已過期，請刷新播放",
            ));
        }
        let resource = session
            .resources
            .lock()
            .unwrap()
            .get(index)
            .cloned()
            .ok_or_else(|| PluginError::new("NOT_FOUND", "媒體資源不存在"))?;
        let (gate, foreground) = if resource.kind == "image" {
            (&*IMAGE_TRANSFERS, None)
        } else {
            // Foreground media can interrupt speculative I/O, not just jump a queue.
            let sessions = manager.sessions.sessions.lock().unwrap();
            manager.sessions.foreground.fetch_add(1, Ordering::AcqRel);
            for candidate in sessions.values() {
                candidate.cache.cancel();
            }
            (&*MEDIA_TRANSFERS, Some(Foreground(manager.sessions.foreground.clone())))
        };
        let permit = tokio::select! {
            _ = session.cancel.cancelled() => return Err(PluginError::cancelled()),
            value = gate.clone().acquire_owned() => value.map_err(|_| PluginError::cancelled())?,
        };
        let response = proxy(&manager, &session, &id, resource, method, headers).await?;
        let (parts, body) = response.into_parts();
        Ok(Response::from_parts(parts, transfer_body(
            body, permit, foreground, session.cancel.clone(), Duration::from_secs(20),
        )))
    }
    .await;
    cors(result.unwrap_or_else(|e| {
        Response::builder()
            .status(match e.code.as_str() {
                "NOT_FOUND" => 404,
                "CANCELLED" => 410,
                "AUTH_EXPIRED" => 401,
                "UNSUPPORTED" => 422,
                _ => 502,
            })
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(e.message))
            .unwrap()
    }))
}
async fn proxy(
    manager: &Arc<PluginManager>,
    session: &Arc<Session>,
    id: &str,
    r: Resource,
    method: Method,
    incoming: HeaderMap,
) -> Result<Response<Body>> {
    if let Some(response) = preload::cached(manager, session, id, &r, &method, &incoming).await? {
        return Ok(response);
    }
    proxy_upstream(manager, session, id, r, method, incoming, MAX_RESOURCE).await
}
fn key_response(data: Vec<u8>, method: &Method) -> Result<Response<Body>> {
    Ok(Response::builder()
        .header("content-type", "application/octet-stream")
        .header("cache-control", "no-store")
        .header("content-length", data.len())
        .body(if *method == Method::HEAD { Body::empty() } else { Body::from(data) })
        .unwrap())
}

async fn proxy_upstream(
    manager: &Arc<PluginManager>,
    session: &Arc<Session>,
    id: &str,
    r: Resource,
    method: Method,
    incoming: HeaderMap,
    buffer_limit: usize,
) -> Result<Response<Body>> {
    let (network, revision, account_epoch) = &session.providers[&r.provider];
    let transform = r.transforms.get(&r.kind).filter(|v| !v.is_null());
    let buffered =
        r.kind == "playlist" || r.subtitle_format.as_deref() == Some("srt") || transform.is_some();
    let mut headers = network::headers(&r.headers)?;
    if origin(&r.url)? != r.credential_origin {
        network::retain_redirect_headers(&mut headers, &r.redirect_headers);
    }
    if r.kind == "key" && network.meta.guo_hosts.is_some() {
        // The module already supplied this stream's key, so no upstream key
        // download is necessary. Scope it to this session and its selected stream.
        if let Some(encoded) = r.transforms["guoHlsKey"].as_str() {
            network.authorize_inline_key(&r.url)?;
            let key = base64::engine::general_purpose::STANDARD.decode(encoded)
                .ok().filter(|key| key.len() == 16)
                .ok_or_else(|| PluginError::invalid("小果 HLS 金鑰格式無效"))?;
            return key_response(key, &method);
        }
    }
    if r.kind == "key" && !network.meta.guo_media_auth_paths.is_empty()
        && network.meta.authorizes_guo_key(&network.target(&r.url)?)
    {
        let inherited: BTreeMap<_, _> = headers.iter()
            .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)))
            .collect();
        let fetch = manager.guo_hls_key(network, revision, *account_epoch,
            Transfer::from_json(json!({"url":r.url,"headers":inherited})));
        let data = tokio::select! {
            _ = session.cancel.cancelled() => return Err(PluginError::cancelled()),
            result = fetch => result?,
        };
        session.validate_providers(manager).await?;
        return key_response(data, &method);
    }
    if !buffered {
        for k in ["range", "if-range"] {
            if let Some(v) = incoming.get(k) {
                headers.insert(k, v.clone());
            }
        }
    }
    let upstream = tokio::time::timeout(
        Duration::from_secs(20),
        network.request_at_account_epoch(
            &r.url,
            if buffered {
                Method::GET
            } else {
                method.clone()
            },
            headers,
            None,
            true,
            true,
            r.redirect_headers.clone(),
            match r.kind.as_str() {
                "image" => network::Queue::Image,
                "subtitle" => network::Queue::Subtitle,
                "playlist" => network::Queue::Playlist,
                "key" => network::Queue::Key,
                _ => network::Queue::Media,
            },
            &session.cancel,
            *account_epoch,
        ),
    )
    .await
    .map_err(|_| PluginError::timeout())??;
    let status = upstream.status();
    let upstream_headers = upstream.headers().clone();
    let final_url = upstream.url().clone();
    if buffered && !status.is_success() {
        return Ok(Response::builder()
            .status(status)
            .body(Body::empty())
            .unwrap());
    }
    if !buffered {
        let mut response = Response::builder().status(status);
        for k in [
            "content-type",
            "content-length",
            "content-range",
            "accept-ranges",
            "etag",
            "last-modified",
        ] {
            if let Some(v) = upstream_headers.get(k) {
                response = response.header(k, v);
            }
        }
        let cancel = session.cancel.clone();
        let stream = upstream.bytes_stream();
        let body = if method == Method::HEAD {
            Body::empty()
        } else {
            Body::from_stream(stream.take_until(cancel.cancelled_owned()))
        };
        return Ok(response.body(body).unwrap());
    }
    let mut upstream = upstream;
    let mut data = vec![];
    loop {
        let chunk = tokio::select! {_=session.cancel.cancelled()=>return Err(PluginError::cancelled()),v=tokio::time::timeout(Duration::from_secs(20),upstream.chunk())=>v.map_err(|_|PluginError::timeout())?.map_err(|_|PluginError::new("NETWORK","媒體讀取失敗"))?};
        let Some(chunk) = chunk else {
            break;
        };
        if data.len() + chunk.len() > buffer_limit {
            return Err(PluginError::invalid("媒體資源超過緩衝預算"));
        }
        data.extend_from_slice(&chunk);
    }
    let mut content_type = upstream_headers
        .get("content-type")
        .filter(|v| v.to_str().is_ok())
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
    if let Some(t) = transform {
        match t["type"].as_str() {
            Some("aes-cbc") => {
                let b64 = |key: &str| {
                    base64::engine::general_purpose::STANDARD
                        .decode(t[key].as_str().unwrap_or(""))
                        .map_err(|_| PluginError::invalid("AES 資源參數需要 Base64"))
                };
                data = crate::native::aes_transform(
                    &json!({"mode":"cbc","padding":t["padding"].as_str().unwrap_or("pkcs7")}),
                    b64("key")?,
                    b64("iv")?,
                    data,
                    vec![],
                    false,
                )?;
            }
            Some("plugin") => {
                let params = Transfer::Object(BTreeMap::from([
                    ("url".into(), Transfer::String(final_url.to_string())),
                    ("kind".into(), Transfer::String(r.kind.clone())),
                    ("name".into(), Transfer::from_json(t["name"].clone())),
                    ("state".into(), Transfer::from_json(t["state"].clone())),
                    ("data".into(), Transfer::Bytes(data)),
                    (
                        "contentType".into(),
                        Transfer::String(
                            content_type
                                .to_str()
                                .unwrap_or("application/octet-stream")
                                .into(),
                        ),
                    ),
                ]));
                let call = manager.call_transfer(
                    &r.provider,
                    "transformResource",
                    params,
                    uuid::Uuid::new_v4().to_string(),
                );
                let result = tokio::select! {_=session.cancel.cancelled()=>return Err(PluginError::cancelled()),v=call=>v?};
                if let Some(v) = result.json()["contentType"].as_str() {
                    if !v.is_ascii() {
                        return Err(PluginError::invalid("資源變換返回的 contentType 無效"));
                    }
                    content_type = HeaderValue::from_str(v)
                        .map_err(|_| PluginError::invalid("資源變換返回的 contentType 無效"))?;
                }
                data = result
                    .field("data")
                    .ok_or_else(|| PluginError::internal("變換缺少 data"))?
                    .bytes()?;
            }
            _ => return Err(PluginError::new("UNSUPPORTED", "未知資源變換")),
        }
    }
    if r.kind == "playlist" {
        let text = std::str::from_utf8(&data)
            .map_err(|_| PluginError::new("UPSTREAM_CHANGED", "HLS 清單不是 UTF-8"))?;
        if !text.trim_start_matches('\u{feff}').starts_with("#EXTM3U") {
            return Err(PluginError::new("UPSTREAM_CHANGED", "響應不是 HLS 清單"));
        }
        if r.transforms.as_object().is_some_and(|t| t.keys().any(|key| key != "guoHlsKey"))
            && (text.contains("#EXT-X-BYTERANGE") || text.contains("BYTERANGE="))
        {
            return Err(PluginError::new(
                "UNSUPPORTED",
                "當前版本尚不支持帶字節變換的 HLS BYTERANGE",
            ));
        }
        let base = manager.sessions.base.get().unwrap();
        data = rewrite_hls(text, &session.cancel, |raw, kind| {
            let url = final_url
                .join(raw)
                .map_err(|_| PluginError::invalid("HLS 子資源 URL 無效"))?;
            network.target(url.as_str())?;
            let index = session.register(Resource {
                url: url.to_string(),
                kind: kind.into(),
                context: r.context.clone(),
            })?;
            Ok(format!("{base}/hpp/{id}/{index}?v={}", session.version))
        })?
        .into_bytes();
        content_type = HeaderValue::from_static("application/vnd.apple.mpegurl");
    }
    if r.subtitle_format.as_deref() == Some("srt") {
        data = subtitles::srt_to_vtt(
            &data,
            content_type.to_str().unwrap_or("application/octet-stream"),
        )?;
        content_type = HeaderValue::from_static("text/vtt; charset=utf-8");
    }
    bounded_response(data, content_type, method, &incoming)
}
fn bounded_response(
    data: Vec<u8>,
    content_type: HeaderValue,
    method: Method,
    headers: &HeaderMap,
) -> Result<Response<Body>> {
    let size = data.len();
    let mut response = Response::builder()
        .header("content-type", content_type)
        .header("accept-ranges", "bytes");
    let range = headers.get("range").and_then(|v| v.to_str().ok());
    let (start, end, status) = if let Some(range) = range {
        let parsed = (|| {
            let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
            if start.is_empty() {
                let suffix = end.parse::<usize>().ok()?;
                if suffix == 0 {
                    return None;
                }
                Some((size.saturating_sub(suffix), size.checked_sub(1)?))
            } else {
                let start = start.parse::<usize>().ok()?;
                let end = if end.is_empty() {
                    size.checked_sub(1)?
                } else {
                    end.parse::<usize>().ok()?.min(size.checked_sub(1)?)
                };
                if start > end {
                    return None;
                }
                Some((start, end))
            }
        })();
        let Some((s, e)) = parsed else {
            return response
                .status(416)
                .header("content-range", format!("bytes */{size}"))
                .body(Body::empty())
                .map_err(|_| PluginError::internal("媒體響應構建失敗"));
        };
        response = response.header("content-range", format!("bytes {s}-{e}/{size}"));
        (s, e + 1, StatusCode::PARTIAL_CONTENT)
    } else {
        (0, size, StatusCode::OK)
    };
    response
        .status(status)
        .header("content-length", end - start)
        .body(if method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(data[start..end].to_vec())
        })
        .map_err(|_| PluginError::internal("媒體響應構建失敗"))
}
// Only forward directives whose resource semantics the loopback transport handles.
enum HlsLine<'a> {
    Plain,
    Skip,
    Reference(&'a str, &'static str),
}

fn hls_line<'a>(line: &'a str, next_playlist: &mut bool) -> Result<HlsLine<'a>> {
    if line.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
        return Err(PluginError::invalid("HLS 清單行含無效控制字元"));
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(HlsLine::Plain);
    }
    if !trimmed.starts_with('#') {
        let playlist = std::mem::take(next_playlist);
        return Ok(HlsLine::Reference(
            trimmed,
            if playlist { "playlist" } else { "segment" },
        ));
    }
    let (tag, mut attrs) = trimmed.split_once(':').unwrap_or((trimmed, ""));
    let kind = match tag {
        "#EXT-X-MEDIA"
        | "#EXT-X-I-FRAME-STREAM-INF"
        | "#EXT-X-IMAGE-STREAM-INF"
        | "#EXT-X-RENDITION-REPORT" => "playlist",
        "#EXT-X-KEY" | "#EXT-X-SESSION-KEY" => "key",
        "#EXT-X-SESSION-DATA" | "#EXT-X-MAP" | "#EXT-X-PART" | "#EXT-X-PRELOAD-HINT" => "segment",
        "#EXT-X-STREAM-INF" => {
            *next_playlist = true;
            return Ok(HlsLine::Plain);
        }
        "#EXTM3U"
        | "#EXTINF"
        | "#EXT-X-VERSION"
        | "#EXT-X-TARGETDURATION"
        | "#EXT-X-MEDIA-SEQUENCE"
        | "#EXT-X-DISCONTINUITY-SEQUENCE"
        | "#EXT-X-ENDLIST"
        | "#EXT-X-PLAYLIST-TYPE"
        | "#EXT-X-I-FRAMES-ONLY"
        | "#EXT-X-IMAGES-ONLY"
        | "#EXT-X-TILES"
        | "#EXT-X-INDEPENDENT-SEGMENTS"
        | "#EXT-X-START"
        | "#EXT-X-DISCONTINUITY"
        | "#EXT-X-BYTERANGE"
        | "#EXT-X-PROGRAM-DATE-TIME"
        | "#EXT-X-GAP"
        | "#EXT-X-BITRATE"
        | "#EXT-X-PART-INF"
        | "#EXT-X-SERVER-CONTROL"
        | "#EXT-X-SKIP" => return Ok(HlsLine::Plain),
        // Content steering can supply further network destinations in its JSON reply.
        // Optional metadata and extensions are safe to omit only as complete lines.
        _ => return Ok(HlsLine::Skip),
    };
    let invalid = || PluginError::invalid("HLS 清單屬性無效");
    let mut uri = None;
    while !attrs.is_empty() {
        let (key, rest) = attrs.split_once('=').ok_or_else(invalid)?;
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(invalid());
        }
        let rest = rest.trim_start();
        if let Some(quoted) = rest.strip_prefix('"') {
            let (value, tail) = quoted.split_once('"').ok_or_else(invalid)?;
            if key.eq_ignore_ascii_case("URI") {
                if value.is_empty() || uri.replace(value).is_some() {
                    return Err(invalid());
                }
            }
            let tail = tail.trim_start();
            attrs = if tail.is_empty() {
                ""
            } else {
                tail.strip_prefix(',').ok_or_else(invalid)?
            };
        } else {
            if key.eq_ignore_ascii_case("URI") {
                return Err(invalid());
            }
            attrs = rest.split_once(',').map_or("", |(_, tail)| tail);
        }
    }
    Ok(uri.map_or(HlsLine::Plain, |uri| HlsLine::Reference(uri, kind)))
}

fn rewrite_hls(
    text: &str,
    cancel: &CancellationToken,
    mut rewrite: impl FnMut(&str, &str) -> Result<String>,
) -> Result<String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut next_playlist = false;
    let mut references = 0;
    for line in text.lines() {
        if cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        if matches!(hls_line(line, &mut next_playlist)?, HlsLine::Reference(..)) {
            references += 1;
            if references > MAX_HLS_URI_REFERENCES {
                return Err(PluginError::invalid("HLS 清單 URI 引用數量超限"));
            }
        }
    }
    let mut output = String::with_capacity(text.len());
    next_playlist = false;
    for line in text.lines() {
        if cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        match hls_line(line, &mut next_playlist)? {
            HlsLine::Plain => output.push_str(line),
            HlsLine::Skip => continue,
            HlsLine::Reference(value, kind) => {
                // value is a subslice of this line, including for quoted attributes.
                let start = value.as_ptr() as usize - line.as_ptr() as usize;
                output.push_str(&line[..start]);
                output.push_str(&rewrite(value, kind)?);
                output.push_str(&line[start + value.len()..]);
            }
        }
        output.push('\n');
    }
    Ok(output)
}
