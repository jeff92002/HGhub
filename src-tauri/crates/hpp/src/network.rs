use crate::{
    model::Meta,
    network_policy,
    store::{atomic_write, now},
    wire::Transfer,
    PluginError, Result,
};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue},
    Method, Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use url::Url;

mod api;
mod guo_playlist;
pub use api::Queue;
const MAX_COOKIE_COUNT: usize = 3000;
const MAX_COOKIE_NAME_VALUE_BYTES: usize = 4096;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_COOKIE_PATH_BYTES: usize = 1024;
const MAX_COOKIE_JAR_BYTES: usize = 5 * 1024 * 1024;

pub(crate) type HeaderNames = HashSet<HeaderName>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    host_only: bool,
    secure: bool,
    http_only: bool,
    expires_at: Option<u64>,
}
impl SavedCookie {
    fn has_valid_fields(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() + self.value.len() <= MAX_COOKIE_NAME_VALUE_BYTES
            && !self.domain.is_empty()
            && self.domain.len() <= MAX_COOKIE_DOMAIN_BYTES
            && !self.domain.chars().any(char::is_control)
            && self.path.starts_with('/')
            && self.path.len() <= MAX_COOKIE_PATH_BYTES
            && !self.path.chars().any(|c| c.is_control() || c == ';')
            && !self
                .name
                .chars()
                .any(|c| c.is_control() || ";= ".contains(c))
            && !self
                .value
                .chars()
                .any(|c| c.is_control() || c == ';')
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WebLoginSession {
    generation: String,
    cookies: Vec<SavedCookie>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CookieJars {
    ordinary: Vec<SavedCookie>,
    // Network belongs to a single plugin. URL origins include the scheme and port.
    web_logins: HashMap<String, WebLoginSession>,
}

impl CookieJars {
    fn len(&self) -> usize {
        self.ordinary.len()
            + self
                .web_logins
                .values()
                .map(|s| s.cookies.len())
                .sum::<usize>()
    }

    fn has_valid_fields(&self) -> bool {
        self.ordinary
            .iter()
            .chain(
                self.web_logins
                    .values()
                    .flat_map(|session| session.cookies.iter()),
            )
            .all(SavedCookie::has_valid_fields)
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Connection {
    at: u64,
    domain: String,
    purpose: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    blocked: bool,
}

pub struct Network {
    persistence: Arc<crate::store::Persistence>,
    guard: Arc<crate::domain_guard::DomainGuard>,
    pub(crate) host_owner: Option<&'static str>,
    connections: Mutex<VecDeque<Connection>>,
    pub meta: Meta,
    pub strict_override: Option<bool>,
    jar: Mutex<CookieJars>,
    jar_path: PathBuf,
    account_epoch: AtomicU64,
    cookie_generation: AtomicU64,
    gate: Arc<tokio::sync::Semaphore>,
    hosts: Mutex<HashMap<String, Weak<tokio::sync::Semaphore>>>,
    inflight: Mutex<HashMap<String, Arc<api::Flight>>>,
    rate: Mutex<(f64, Instant)>,
    cache: Mutex<HashMap<[u8; 32], CachedResponse>>,
    clients: tokio::sync::Mutex<HashMap<String, (Instant, reqwest::Client)>>,
    pub cooldown: Arc<Mutex<HashMap<String, Instant>>>,
}
#[derive(Clone)]
struct RedactedSetCookie;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct NetworkCachePolicy {
    domain_generation: u64,
    proxy_generation: u64,
    strict: bool,
}

struct CachedResponse {
    value: Transfer,
    expires: Instant,
    bytes: usize,
}
impl Network {
    pub fn new(
        meta: Meta,
        dir: PathBuf,
        strict: Option<bool>,
        cooldown: Arc<Mutex<HashMap<String, Instant>>>,
    ) -> Result<Self> {
        let jar_path = dir.join("cookies.json");
        let jar = if jar_path.exists() {
            #[derive(Deserialize)]
            #[serde(untagged)]
            enum DiskJar {
                Ordinary(Vec<SavedCookie>),
                WithWebLogins(CookieJars),
            }
            use std::io::Read;
            let mut encoded = Vec::new();
            std::fs::File::open(&jar_path)?.take((MAX_COOKIE_JAR_BYTES + 1) as u64).read_to_end(&mut encoded)?;
            if encoded.len() > MAX_COOKIE_JAR_BYTES {
                CookieJars::default()
            } else {
                let mut jars = match serde_json::from_slice(&encoded)
                    .map_err(|_| PluginError::internal("Cookie 存儲損壞"))? {
                    DiskJar::Ordinary(ordinary) => CookieJars { ordinary, ..Default::default() },
                    DiskJar::WithWebLogins(jars) => jars,
                };
                jars.ordinary.retain(SavedCookie::has_valid_fields);
                jars.web_logins.retain(|_, session| session.cookies.iter().all(SavedCookie::has_valid_fields));
                if jars.len() <= MAX_COOKIE_COUNT && jars.web_logins.len() <= MAX_COOKIE_COUNT {
                    jars
                } else {
                    CookieJars::default()
                }
            }
        } else {
            CookieJars::default()
        };
        Ok(Self {
            meta,
            strict_override: strict,
            jar: Mutex::new(jar),
            jar_path,
            account_epoch: AtomicU64::new(0),
            cookie_generation: AtomicU64::new(0),
            persistence: Arc::default(),
            connections: Default::default(),
            guard: Default::default(),
            host_owner: None,
            gate: Arc::new(tokio::sync::Semaphore::new(6)),
            hosts: Default::default(),
            inflight: Default::default(),
            rate: Mutex::new((15.0, Instant::now())),
            cache: Mutex::new(HashMap::new()),
            clients: Default::default(),
            cooldown,
        })
    }
    pub(crate) fn with_guard(mut self, guard: Arc<crate::domain_guard::DomainGuard>) -> Self {
        self.guard = guard;
        self
    }
    pub(crate) fn with_persistence(mut self, persistence: Arc<crate::store::Persistence>) -> Self {
        self.persistence = persistence;
        self
    }
    fn record_connection(&self, domain: &str, purpose: &'static str, blocked: bool) {
        let mut history = self.connections.lock().unwrap();
        if history.len() == 64 {
            history.pop_back();
        }
        history.push_front(Connection {
            at: now(),
            domain: domain.to_owned(),
            purpose,
            blocked,
        });
    }

    pub(crate) fn clear_recent_connections(&self) { self.connections.lock().unwrap().clear(); }

    pub(crate) fn recent_connections(&self) -> Vec<Connection> {
        self.connections.lock().unwrap().iter().cloned().collect()
    }

    pub fn strict(&self) -> bool {
        self.strict_override
            .unwrap_or_else(network_policy::strict_security)
    }
    pub(crate) fn cache_policy(&self) -> NetworkCachePolicy {
        NetworkCachePolicy {
            domain_generation: self.guard.generation(),
            proxy_generation: crate::proxy::generation(),
            strict: self.strict(),
        }
    }
    pub(crate) fn account_epoch(&self) -> u64 {
        self.account_epoch.load(Ordering::Acquire)
    }
    pub(crate) fn advance_account_epoch(&self) {
        let _jar = self.jar.lock().unwrap();
        self.advance_epoch_locked();
    }
    fn advance_epoch_locked(&self) {
        self.account_epoch.fetch_add(1, Ordering::AcqRel);
    }
    pub(crate) fn cookie_generation(&self) -> u64 {
        self.cookie_generation.load(Ordering::Acquire)
    }
    fn advance_cookie_generation(&self) {
        self.cookie_generation.fetch_add(1, Ordering::AcqRel);
    }
    pub(crate) fn authorize_inline_key(&self, raw: &str) -> Result<()> {
        let target = self.target(raw)?;
        let host = target.host_str().ok_or_else(|| PluginError::invalid("無效 HLS 金鑰網址"))?;
        self.guard.authorize(&self.meta.id, &self.meta.name, host, "模組提供的 HLS 金鑰")
    }
    pub fn target(&self, raw: &str) -> Result<Url> {
        crate::model::url(raw, self.meta.allow_insecure_http, false)?;
        network_policy::parse_target_with_mode(raw, self.strict())
            .map_err(|e| PluginError::new("NETWORK", e))
    }
    fn matches(c: &SavedCookie, u: &Url) -> bool {
        let h = u.host_str().unwrap_or("");
        let path = u.path();
        let domain = h == c.domain || !c.host_only && h.ends_with(&format!(".{}", c.domain));
        let p = path == c.path
            || path.starts_with(&c.path)
                && (c.path.ends_with('/') || path.as_bytes().get(c.path.len()) == Some(&b'/'));
        domain
            && p
            && (!c.secure || u.scheme() == "https")
            && c.expires_at.is_none_or(|t| t > now())
    }
    fn save_jar(&self, jars: &CookieJars) -> Result<()> {
        let count = jars.len();
        if count > MAX_COOKIE_COUNT || !jars.has_valid_fields() {
            return Err(PluginError::invalid("Cookie 數量超限"));
        }
        let encoded = if jars.web_logins.is_empty() {
            serde_json::to_vec(&jars.ordinary)
        } else {
            serde_json::to_vec(jars)
        }
        .map_err(|_| PluginError::internal("無法保存 Cookie"))?;
        if encoded.len() > MAX_COOKIE_JAR_BYTES {
            return Err(PluginError::new("STORAGE_FULL", "Cookie 存儲已滿"));
        }
        let _write = self.persistence.begin_write()?;
        atomic_write(&self.jar_path, &encoded)
    }
    fn parse_cookie(u: &Url, v: Value) -> Result<SavedCookie> {
        let host = u
            .host_str()
            .ok_or_else(|| PluginError::invalid("Cookie URL 缺少主機"))?;
        let domain = v["domain"]
            .as_str()
            .unwrap_or(host)
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if domain != host && !host.ends_with(&format!(".{domain}")) {
            return Err(PluginError::invalid("Cookie domain 與 URL 不匹配"));
        }
        let host_only = v["hostOnly"].as_bool().unwrap_or(v.get("domain").is_none());
        if host_only && domain != host {
            return Err(PluginError::invalid("hostOnly Cookie 必須綁定當前主機"));
        }
        let c = SavedCookie {
            name: v["name"]
                .as_str()
                .ok_or_else(|| PluginError::invalid("Cookie 缺少名稱"))?
                .into(),
            value: v["value"]
                .as_str()
                .ok_or_else(|| PluginError::invalid("Cookie 缺少值"))?
                .into(),
            domain,
            path: v["path"].as_str().unwrap_or("/").into(),
            host_only,
            secure: v["secure"].as_bool().unwrap_or(false),
            http_only: v["httpOnly"].as_bool().unwrap_or(false),
            expires_at: v["expiresAt"].as_u64(),
        };
        if !c.has_valid_fields() {
            return Err(PluginError::invalid("Cookie 屬性無效"));
        }
        Ok(c)
    }
    fn upsert(jar: &mut Vec<SavedCookie>, c: SavedCookie) {
        jar.retain(|x| !(x.name == c.name && x.domain == c.domain && x.path == c.path));
        if c.expires_at.is_none_or(|t| t > now()) {
            jar.push(c);
        }
    }
    // Called only by the native host after a successful, first-party login.
    pub(crate) fn replace_web_login(
        &self,
        initial: &str,
        final_url: &str,
        values: Vec<Value>,
    ) -> Result<()> {
        let initial = self.target(initial)?;
        let final_url = self.target(final_url)?;
        if initial.scheme() != "https" || initial.origin() != final_url.origin() {
            return Err(PluginError::invalid("網頁登入必須在起始 HTTPS origin 完成"));
        }
        if values.len() > MAX_COOKIE_COUNT {
            return Err(PluginError::invalid("網頁登入 Cookie 數量無效"));
        }
        let mut cookies = Vec::new();
        for value in values {
            // The native adapter must supply the original scope, including host-only.
            if !value["hostOnly"].is_boolean()
                || !value["secure"].is_boolean()
                || !value["httpOnly"].is_boolean()
                || !value["domain"].is_string()
                || !value["path"].as_str().is_some_and(|p| p.starts_with('/'))
                || !(value["expiresAt"].is_null() || value["expiresAt"].is_u64())
            {
                return Err(PluginError::invalid("缺少有效的網頁登入 Cookie 屬性"));
            }
            let c = Self::parse_cookie(&final_url, value)?;
            if !Self::matches(&c, &final_url) {
                return Err(PluginError::invalid("Cookie 與登入完成地址不匹配"));
            }
            Self::upsert(&mut cookies, c);
        }
        let mut guard = self.jar.lock().unwrap();
        let mut next = guard.clone();
        let origin = initial.origin().ascii_serialization();
        if !next.web_logins.contains_key(&origin) && next.web_logins.len() >= MAX_COOKIE_COUNT {
            return Err(PluginError::invalid("網頁登入站點數量超限"));
        }
        next.web_logins.insert(
            origin,
            WebLoginSession {
                generation: uuid::Uuid::new_v4().to_string(),
                cookies,
            },
        );
        self.save_jar(&next)?;
        self.advance_epoch_locked();
        *guard = next;
        self.advance_cookie_generation();
        Ok(())
    }
    pub fn cookies(&self, op: &str, p: Value) -> Result<Value> {
        let u = p["url"].as_str().map(|s| self.target(s)).transpose()?;
        match op {
            "get" => {
                let u = u.ok_or_else(|| PluginError::invalid("缺少 Cookie URL"))?;
                Ok(json!(self
                    .jar
                    .lock()
                    .unwrap()
                    .ordinary
                    .iter()
                    .filter(|c| Self::matches(c, &u))
                    .collect::<Vec<_>>()))
            }
            "set" => {
                let c = Self::parse_cookie(
                    &u.ok_or_else(|| PluginError::invalid("缺少 Cookie URL"))?,
                    p["cookie"].clone(),
                )?;
                let mut guard = self.jar.lock().unwrap();
                let mut next = guard.clone();
                Self::upsert(&mut next.ordinary, c);
                if next != *guard {
                    self.save_jar(&next)?;
                    *guard = next;
                    self.advance_cookie_generation();
                }
                Ok(Value::Null)
            }
            "clear" => {
                let mut jar = self.jar.lock().unwrap();
                let mut next = jar.clone();
                next.ordinary
                    .retain(|c| u.as_ref().is_some_and(|u| !Self::matches(c, u)));
                if let Some(url) = u {
                    next.web_logins.remove(&url.origin().ascii_serialization());
                } else {
                    next.web_logins.clear();
                }
                if next != *jar {
                    self.save_jar(&next)?;
                    *jar = next;
                    self.advance_cookie_generation();
                }
                self.advance_epoch_locked();
                Ok(Value::Null)
            }
            _ => Err(PluginError::invalid("未知 Cookie 操作")),
        }
    }
    #[cfg(test)]
    fn request_cookies(&self, url: &Url, attach: bool) -> (Option<String>, String) {
        self.request_cookies_at_epoch(url, attach, None)
            .expect("unbound Cookie lookup cannot fail")
    }
    fn request_cookies_at_epoch(
        &self,
        url: &Url,
        attach: bool,
        expected_account_epoch: Option<u64>,
    ) -> Result<(Option<String>, String)> {
        let jars = self.jar.lock().unwrap();
        if expected_account_epoch.is_some_and(|expected| self.account_epoch() != expected) {
            return Err(PluginError::cancelled());
        }
        let session = jars.web_logins.get(&url.origin().ascii_serialization());
        let generation = session.map(|s| s.generation.clone());
        if !attach {
            return Ok((generation, String::new()));
        }
        let cookies = session.map_or(&jars.ordinary, |s| &s.cookies);
        let mut matched: Vec<_> = cookies.iter().filter(|c| Self::matches(c, url)).collect();
        matched.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        Ok((
            generation,
            matched
                .iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; "),
        ))
    }
    fn receive_cookies(
        &self,
        u: &Url,
        headers: &mut HeaderMap,
        sent_generation: Option<&str>,
        sent_epoch: u64,
        store: bool,
    ) -> Result<bool> {
        if !headers.contains_key("set-cookie") {
            return Ok(false);
        }
        let mut guard = self.jar.lock().unwrap();
        let origin = u.origin().ascii_serialization();
        if sent_epoch != self.account_epoch() {
            headers.remove("set-cookie");
            return Err(PluginError::cancelled());
        }
        let current = guard.web_logins.get(&origin).map(|s| s.generation.as_str());
        let hidden = sent_generation.is_some() || current.is_some();
        // A late response after logout or account replacement cannot revive that session.
        if !store || sent_generation != current {
            if hidden {
                headers.remove("set-cookie");
            }
            return Ok(hidden);
        }
        let mut next = guard.clone();
        let total = next.len();
        let jar = next
            .web_logins
            .get_mut(&origin)
            .map_or(&mut next.ordinary, |s| &mut s.cookies);
        let capacity = MAX_COOKIE_COUNT - (total - jar.len());
        for h in headers.get_all("set-cookie") {
            if let Ok(s) = h.to_str() {
                if let Ok(c) = cookie::Cookie::parse(s.to_string()) {
                    let default_path = u
                        .path()
                        .rsplit_once('/')
                        .map(|(s, _)| if s.is_empty() { "/" } else { s })
                        .unwrap_or("/");
                    let mut v = json!({"name":c.name(),"value":c.value(),"path":c.path().unwrap_or(default_path),"secure":c.secure().unwrap_or(false),"httpOnly":c.http_only().unwrap_or(false)});
                    if let Some(d) = c.domain() {
                        v["domain"] = json!(d);
                    }
                    if let Some(age) = c.max_age() {
                        v["expiresAt"] = json!(if age.whole_seconds() <= 0 {
                            0
                        } else {
                            now().saturating_add(age.whole_milliseconds() as u64)
                        });
                    } else if let Some(t) = c.expires_datetime() {
                        v["expiresAt"] = json!((t.unix_timestamp().max(0) as u64) * 1000);
                    }
                    // Ignore individual invalid upstream cookies, as browsers do.
                    if let Ok(c) = Self::parse_cookie(u, v) {
                        Self::upsert(jar, c);
                        if jar.len() > capacity {
                            jar.pop();
                        }
                    }
                }
            }
        }
        if hidden {
            headers.remove("set-cookie");
        }
        if next != *guard {
            self.save_jar(&next)?;
            *guard = next;
            self.advance_cookie_generation();
        }
        Ok(hidden)
    }
    async fn rate_limit(&self, cancel: &CancellationToken) -> Result<()> {
        loop {
            {
                let mut r = self.rate.lock().unwrap();
                let elapsed = r.1.elapsed().as_secs_f64();
                r.0 = (r.0 + elapsed * 5.0).min(15.0);
                r.1 = Instant::now();
                if r.0 >= 1.0 {
                    r.0 -= 1.0;
                    return Ok(());
                }
            }
            tokio::select! {_=cancel.cancelled()=>return Err(PluginError::cancelled()),_=tokio::time::sleep(Duration::from_millis(50))=>{}}
        }
    }
    // A pool is bound to validated DNS answers and the effective network policy.
    // Revalidate periodically; never reuse a pool across proxy/security changes.
    async fn client(&self, target: &Url, cancel: &CancellationToken) -> Result<reqwest::Client> {
        let strict = self.strict();
        let key = format!(
            "{}:{}:{}",
            crate::proxy::generation(),
            strict,
            target.origin().ascii_serialization()
        );
        let mut pools = tokio::select! {
            _ = cancel.cancelled() => return Err(PluginError::cancelled()),
            guard = self.clients.lock() => guard,
        };
        pools.retain(|_, (created, _)| created.elapsed() < Duration::from_secs(60));
        if let Some((_, client)) = pools.get(&key) {
            return Ok(client.clone());
        }
        let addrs = tokio::select! {
            _ = cancel.cancelled() => return Err(PluginError::cancelled()),
            value = network_policy::resolve_target(target, strict) => value.map_err(|e| PluginError::new("NETWORK", e))?,
        };
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(45))
            .pool_max_idle_per_host(6)
            .user_agent("HGhub/HPP-dev")
            .resolve_to_addrs(target.host_str().unwrap(), &addrs);
        let client = crate::proxy::configure(builder, &crate::proxy::snapshot(), strict)
            .map_err(|e| PluginError::new("NETWORK", e))?
            .build()
            .map_err(|_| PluginError::new("NETWORK", "無法創建 HTTP 客户端"))?;
        if pools.len() >= 32 {
            if let Some(oldest) = pools
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
            {
                pools.remove(&oldest);
            }
        }
        pools.insert(key, (Instant::now(), client.clone()));
        Ok(client)
    }
    pub async fn request(
        &self,
        raw: &str,
        method: Method,
        headers: HeaderMap,
        body: Option<Vec<u8>>,
        cookies: bool,
        follow: bool,
        redirect_headers: HeaderNames,
        queue: Queue,
        cancel: &CancellationToken,
    ) -> Result<Response> {
        self.request_inner(
            raw, method, headers, body, cookies, follow, redirect_headers, queue, cancel, None,
        )
        .await
    }
    pub(crate) async fn request_at_account_epoch(
        &self,
        raw: &str,
        method: Method,
        headers: HeaderMap,
        body: Option<Vec<u8>>,
        cookies: bool,
        follow: bool,
        redirect_headers: HeaderNames,
        queue: Queue,
        cancel: &CancellationToken,
        account_epoch: u64,
    ) -> Result<Response> {
        self.request_inner(
            raw,
            method,
            headers,
            body,
            cookies,
            follow,
            redirect_headers,
            queue,
            cancel,
            Some(account_epoch),
        )
        .await
    }
    async fn request_inner(
        &self,
        raw: &str,
        method: Method,
        headers: HeaderMap,
        body: Option<Vec<u8>>,
        cookies: bool,
        follow: bool,
        redirect_headers: HeaderNames,
        queue: Queue,
        cancel: &CancellationToken,
        account_epoch: Option<u64>,
    ) -> Result<Response> {
        let mut target = self.target(raw)?;
        let initial = target.origin();
        let account_epoch = account_epoch.unwrap_or_else(|| self.account_epoch());
        let mut explicit = headers;
        for hop in 0..=5 {
            if target.origin() != initial {
                retain_redirect_headers(&mut explicit, &redirect_headers);
            }
            let outgoing = self.outgoing(
                target.clone(),
                method.clone(),
                explicit.clone(),
                body.clone(),
                cookies,
                account_epoch,
            )?;
            let response = self.send(outgoing, queue, cancel).await?;
            if let Some(next) =
                self.redirect(&target, response.status(), response.headers(), follow, hop)?
            {
                target = next;
            } else {
                return Ok(response);
            }
        }
        unreachable!("redirect rejects a sixth hop")
    }
    pub async fn fetch(
        self: &Arc<Self>,
        p: Transfer,
        cancel: CancellationToken,
    ) -> Result<Transfer> {
        let v = p.json();
        let effective = headers(&v["headers"])?;
        let method = v["method"].as_str().unwrap_or("GET");
        let retries = v["retry"].as_u64().unwrap_or(0).min(2);
        let eligible = method == "GET"
            && v["credentials"] == "omit"
            && !has_credential_headers(&effective)
            && v["cache"].is_object();
        let ttl = v["cache"]["ttlSec"]
            .as_f64()
            .unwrap_or(0.0)
            .clamp(0.0, 86400.0);
        let stale = v["cache"]["staleIfErrorSec"]
            .as_f64()
            .unwrap_or(0.0)
            .clamp(0.0, 604800.0);
        let initial_policy = self.cache_policy();
        let cache_key = if eligible {
            let mut request = v.clone();
            let fields = request
                .as_object_mut()
                .ok_or_else(|| PluginError::invalid("無效 HTTP 請求"))?;
            for field in ["cache", "retry", "timeoutMs", "headers"] {
                fields.remove(field);
            }
            // Hash the effective header bytes and all request options without retaining
            // variable-length plugin data as uncharged cache keys.
            let header_bytes = effective
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_bytes()))
                .collect::<std::collections::BTreeMap<_, _>>();
            let mut digest = Sha256::new();
            serde_json::to_writer(&mut digest, &(initial_policy, request, header_bytes))
                .map_err(|_| PluginError::invalid("無法建立 HTTP 快取鍵"))?;
            Some(<[u8; 32]>::from(digest.finalize()))
        } else {
            None
        };
        let mut old = None;
        if let Some(key) = cache_key {
            if let Some(entry) = self.cache.lock().unwrap().get(&key) {
                let now = Instant::now();
                if entry.expires > now {
                    return Ok(cached(entry.value.clone()));
                }
                if now.duration_since(entry.expires).as_secs_f64() <= stale {
                    old = Some(entry.value.clone());
                }
            }
        }
        let account_epoch = self.account_epoch();
        let mut attempt = 0;
        loop {
            let result = self
                .fetch_once(p.clone(), cancel.clone(), account_epoch)
                .await;
            let failed = match &result {
                Err(e) if e.retryable == Some(false) => false,
                Err(e) => {
                    matches!(e.code.as_str(), "NETWORK" | "TIMEOUT")
                        || e.details
                            .as_ref()
                            .and_then(|d| d["status"].as_u64())
                            .is_some_and(|s| s >= 500)
                }
                Ok((v, _)) => v.json()["status"].as_u64().is_some_and(|s| s >= 500),
            };
            if failed && matches!(method, "GET" | "HEAD") && attempt < retries {
                let host = v["url"]
                    .as_str()
                    .and_then(|u| Url::parse(u).ok())
                    .and_then(|u| u.host_str().map(String::from))
                    .unwrap_or_default();
                let cooling = self
                    .cooldown
                    .lock()
                    .unwrap()
                    .get(&host)
                    .is_some_and(|t| *t > Instant::now());
                if !cooling {
                    let delay = if attempt == 0 { 400 } else { 1200 };
                    attempt += 1;
                    tokio::select! {_=cancel.cancelled()=>return Err(PluginError::cancelled()),_=tokio::time::sleep(Duration::from_millis(delay))=>{}};
                    continue;
                }
            }
            if failed && initial_policy == self.cache_policy() {
                if let Some(value) = old {
                    return Ok(cached(value));
                }
            }
            if let (Some(key), Ok((value, cacheable))) = (cache_key, &result) {
                if !cacheable && matches!(value.field("ok"), Some(Transfer::Bool(true))) {
                    // An origin may revoke storage on a fresh successful response.
                    self.cache.lock().unwrap().remove(&key);
                } else if *cacheable && ttl > 0.0 {
                    let bytes = serde_json::to_vec(value)
                        .map_or(usize::MAX, |v| v.len().saturating_add(key.len()));
                    if bytes <= 8 * 1024 * 1024 {
                        let mut cache = self.cache.lock().unwrap();
                        cache.remove(&key);
                        while cache.values().map(|e| e.bytes).sum::<usize>() + bytes
                            > 8 * 1024 * 1024
                        {
                            let oldest = *cache.iter().min_by_key(|(_, e)| e.expires).unwrap().0;
                            cache.remove(&oldest);
                        }
                        cache.insert(
                            key,
                            CachedResponse {
                                value: value.clone(),
                                bytes,
                                expires: Instant::now() + Duration::from_secs_f64(ttl),
                            },
                        );
                    }
                }
            }
            return result.map(|(value, _)| value);
        }
    }
    async fn fetch_once(
        self: &Arc<Self>,
        p: Transfer,
        cancel: CancellationToken,
        account_epoch: u64,
    ) -> Result<(Transfer, bool)> {
        let v = p.json();
        let timeout =
            Duration::from_millis(v["timeoutMs"].as_u64().unwrap_or(15000).clamp(1, 30000));
        let work = async {
            let mut u = self.target(
                v["url"]
                    .as_str()
                    .ok_or_else(|| PluginError::invalid("缺少請求 URL"))?,
            )?;
            if let Some(q) = v["query"].as_object() {
                for (k, v) in q {
                    u.query_pairs_mut().append_pair(
                        k,
                        &v.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| v.to_string()),
                    );
                }
            }
            let method = Method::from_bytes(v["method"].as_str().unwrap_or("GET").as_bytes())
                .map_err(|_| PluginError::invalid("請求 method 無效"))?;
            if !matches!(
                method.as_str(),
                "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE"
            ) {
                return Err(PluginError::invalid("不支持該請求 method"));
            }
            let mut headers = headers(&v["headers"])?;
            let mut body = None;
            if let Some(b) = p.field("body") {
                if method == Method::GET || method == Method::HEAD {
                    return Err(PluginError::invalid("GET/HEAD 不允許 body"));
                }
                let j = b.json();
                body = Some(if let Some(j) = j.get("json") {
                    if !headers.contains_key("content-type") {
                        headers
                            .insert("content-type", HeaderValue::from_static("application/json"));
                    }
                    serde_json::to_vec(j).unwrap()
                } else if let Some(form) = j["form"].as_object() {
                    if !headers.contains_key("content-type") {
                        headers.insert(
                            "content-type",
                            HeaderValue::from_static("application/x-www-form-urlencoded"),
                        );
                    }
                    let mut ser = url::form_urlencoded::Serializer::new(String::new());
                    for (k, v) in form {
                        ser.append_pair(
                            k,
                            v.as_str()
                                .ok_or_else(|| PluginError::invalid("form 值必須為字符串"))?,
                        );
                    }
                    ser.finish().into_bytes()
                } else {
                    b.bytes()?
                });
                if body.as_ref().unwrap().len() > 1024 * 1024 {
                    return Err(PluginError::invalid("請求 body 超過 1 MiB"));
                }
            }
            let follow = matches!(method, Method::GET | Method::HEAD)
                && body.is_none() && v["redirect"] != "manual";
            let max = v["maxBytes"]
                .as_u64()
                .unwrap_or(2 * 1024 * 1024)
                .clamp(1, 8 * 1024 * 1024) as usize;
            let (resp, cacheable) = self
                .buffered(
                    u,
                    method,
                    headers,
                    body,
                    v["credentials"] != "omit",
                    follow,
                    redirect_headers(&v["redirectHeaders"])?,
                    max,
                    account_epoch,
                    &cancel,
                )
                .await?;
            let mut meta = json!({"status":resp.status.as_u16(),"ok":resp.status.is_success(),"url":resp.url.as_str(),"headers":{},"setCookies":[],"fromCache":false});
            for (k, v) in &resp.headers {
                if let Ok(s) = v.to_str() {
                    meta["headers"][k.as_str()] = json!(s);
                }
            }
            meta["setCookies"] = json!(resp
                .headers
                .get_all("set-cookie")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .collect::<Vec<_>>());
            let charset = v["charset"]
                .as_str()
                .map(String::from)
                .or_else(|| {
                    meta["headers"]["content-type"].as_str().and_then(|s| {
                        s.split(';').find_map(|x| {
                            let (name, value) = x.trim().split_once('=')?;
                            name.trim()
                                .eq_ignore_ascii_case("charset")
                                .then(|| value.trim().trim_matches('"').to_string())
                        })
                    })
                })
                .unwrap_or_else(|| "utf-8".into());
            let data = if v["responseType"] == "bytes" {
                Transfer::Bytes(resp.bytes.clone())
            } else {
                let enc = encoding_rs::Encoding::for_label(charset.as_bytes())
                    .ok_or_else(|| PluginError::invalid("不支持該字符集"))?;
                let (text, _, _) = enc.decode(&resp.bytes);
                if v["responseType"] == "json" {
                    Transfer::from_json(serde_json::from_str(&text).map_err(|_| {
                        let mut error = PluginError::new("UPSTREAM_CHANGED", "響應不是合法 JSON");
                        error.details = Some(json!({"status":meta["status"]}));
                        error
                    })?)
                } else {
                    Transfer::String(text.into_owned())
                }
            };
            let mut result = Transfer::from_json(meta);
            if let Transfer::Object(ref mut m) = result {
                m.insert("data".into(), data);
            }
            result.validate(8 * 1024 * 1024)?;
            Ok((result, cacheable))
        };
        tokio::select! {_=cancel.cancelled()=>Err(PluginError::cancelled()),v=tokio::time::timeout(timeout,work)=>v.unwrap_or_else(|_|Err(PluginError::timeout()))}
    }
}
fn cached(mut value: Transfer) -> Transfer {
    if let Transfer::Object(ref mut o) = value {
        o.insert("fromCache".into(), Transfer::Bool(true));
    }
    value
}
fn credential_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "authorization" | "proxy-authorization" | "cookie"
    )
}
fn has_credential_headers(headers: &HeaderMap) -> bool {
    headers.keys().any(credential_header)
}
pub(crate) fn non_credential_headers(v: &Value) -> Result<Value> {
    let mut values = headers(v)?;
    let credentials = values
        .keys()
        .filter(|name| credential_header(name))
        .cloned()
        .collect::<Vec<_>>();
    for name in credentials {
        values.remove(name);
    }
    Ok(json!(values
        .iter()
        .map(|(name, value)| (
            name.as_str(),
            value.to_str().unwrap_or("")
        ))
        .collect::<std::collections::BTreeMap<_, _>>()))
}
pub(crate) fn redirect_headers(v: &Value) -> Result<HeaderNames> {
    if v.is_null() {
        return Ok(HeaderNames::new());
    }
    let values = v
        .as_array()
        .ok_or_else(|| PluginError::invalid("redirectHeaders 必須為數組"))?;
    let mut names = HeaderNames::new();
    for value in values {
        let raw = value
            .as_str()
            .ok_or_else(|| PluginError::invalid("redirectHeaders 項必須為字符串"))?;
        let name = HeaderName::from_bytes(raw.as_bytes())
            .map_err(|_| PluginError::invalid("redirectHeaders 請求頭名稱無效"))?;
        if !credential_header(&name) {
            names.insert(name);
        }
    }
    Ok(names)
}
pub(crate) fn retain_redirect_headers(headers: &mut HeaderMap, allowed: &HeaderNames) {
    let removed = headers
        .keys()
        .filter(|name| credential_header(name) || !allowed.contains(*name))
        .cloned()
        .collect::<Vec<_>>();
    for name in removed {
        headers.remove(name);
    }
}
pub fn headers(v: &Value) -> Result<HeaderMap> {
    let mut out = HeaderMap::new();
    let mut size = 0;
    if !v.is_null() && !v.is_object() {
        return Err(PluginError::invalid("headers 必須為對象"));
    }
    if let Some(m) = v.as_object() {
        for (k, v) in m {
            let k = HeaderName::from_bytes(k.as_bytes())
                .map_err(|_| PluginError::invalid("請求頭名稱無效"))?;
            if matches!(
                k.as_str(),
                "host" | "content-length" | "connection" | "transfer-encoding" | "accept-encoding"
            ) {
                continue;
            }
            let s = v
                .as_str()
                .ok_or_else(|| PluginError::invalid("請求頭值必須為字符串"))?;
            size += k.as_str().len() + s.len();
            if size > 16384 {
                return Err(PluginError::invalid("請求頭超過 16 KiB"));
            }
            out.insert(
                k,
                HeaderValue::from_str(s).map_err(|_| PluginError::invalid("請求頭值無效"))?,
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod scheduling_tests;
#[cfg(test)]
mod web_login_tests;
