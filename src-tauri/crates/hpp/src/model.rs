use crate::{PluginError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub version: String,
    pub protocol: u32,
    #[serde(default = "source_kind")]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub update_url: Option<String>,
    #[serde(default)]
    pub matches: Vec<String>,
    #[serde(default)]
    pub link_domains: Vec<String>,
    #[serde(default)]
    pub default_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub default_redirect_headers: Vec<String>,
    #[serde(default)]
    pub timeouts: BTreeMap<String, f64>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub requires: Vec<Requirement>,
    #[serde(default)]
    pub allow_insecure_http: bool,
    // Present only for API v1 compatibility modules. An empty list denies every API host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guo_hosts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guo_media_auth_paths: Vec<String>,
    #[serde(default)]
    pub mature: bool,
    #[serde(default)]
    pub settings: Vec<Value>,
}
fn source_kind() -> String {
    "source".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Requirement {
    pub r#type: String,
    pub name: String,
}

pub fn version(raw: &str) -> Result<[u64; 3]> {
    let parts = raw.split('.').collect::<Vec<_>>();
    if parts.len() != 3 {
        return Err(PluginError::invalid("版本號必須為三段非負整數"));
    }
    let mut out = [0; 3];
    for (i, s) in parts.iter().enumerate() {
        if s.is_empty()
            || (s.len() > 1 && s.starts_with('0'))
            || !s.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(PluginError::invalid("版本號格式無效"));
        }
        out[i] = s
            .parse::<u64>()
            .ok()
            .filter(|v| *v <= 9_007_199_254_740_991)
            .ok_or_else(|| PluginError::invalid("版本號數值過大"))?;
    }
    Ok(out)
}
// Match key credentials on decoded path segments. Reject ambiguous normalization
// (encoded separators, repeated escapes, dot or matrix segments) before sending
// a credential; the upstream router may otherwise see a different path.
fn guo_key_path(raw: &str) -> Option<std::borrow::Cow<'_, str>> {
    let path = percent_encoding::percent_decode_str(raw).decode_utf8().ok()?;
    if !raw.starts_with('/') || path.contains("//") || path.contains(['%', '\\', '?', '#', ';'])
        || path.chars().any(char::is_control)
        || raw.bytes().filter(|&b| b == b'/').count() != path.bytes().filter(|&b| b == b'/').count()
        || path.split('/').any(|segment| matches!(segment, "." | ".."))
    {
        return None;
    }
    Some(path)
}

impl Meta {
    pub fn parse(v: Value) -> Result<Self> {
        let mut m: Self = serde_json::from_value(v)
            .map_err(|e| PluginError::invalid(format!("插件元資訊無效：{e}")))?;
        if let Some(hosts) = &mut m.guo_hosts {
            if hosts.len() > 256 {
                return Err(PluginError::invalid("小果模組最多可聲明 256 個網域"));
            }
            for rule in hosts.iter_mut() {
                let raw = rule.trim();
                let plain = raw.strip_prefix("*.").unwrap_or(raw);
                let host = crate::domain_guard::normalize(plain)?;
                *rule = if raw.starts_with("*.") { format!("*.{host}") } else { host };
            }
            hosts.sort_unstable();
            hosts.dedup();
        }
        if !m.guo_media_auth_paths.is_empty()
            && (m.guo_hosts.is_none()
                || m.guo_media_auth_paths.len() > 64
                || m.guo_media_auth_paths.iter().any(|path| path.len() > 1024 || guo_key_path(path).is_none()))
        {
            return Err(PluginError::invalid("小果媒體認證路徑無效"));
        }
        let b = m.id.as_bytes();
        if b.is_empty()
            || b.len() > 64
            || !b[0].is_ascii_lowercase() && !b[0].is_ascii_digit()
            || !b
                .iter()
                .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || b"._-".contains(x))
        {
            return Err(PluginError::invalid("插件 ID 格式無效"));
        }
        // Windows device names cannot be used as directory names.
        let stem = m.id.split('.').next().unwrap_or("").to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err(PluginError::invalid("插件 ID 使用了 Windows 保留名稱"));
        }
        if m.id.ends_with('.')
            || m.name.trim().is_empty()
            || m.name.chars().count() > 60
            || m.description.chars().count() > 500
        {
            return Err(PluginError::invalid("插件名稱或簡介長度無效"));
        }
        version(&m.version)?;
        if m.protocol != 1 {
            return Err(PluginError::new("UNSUPPORTED", "不支持該協議主版本"));
        }
        if !matches!(m.kind.as_str(), "source" | "resolver")
            || m.kind == "resolver" && m.matches.is_empty()
        {
            return Err(PluginError::invalid("插件類型或解析器 matches 無效"));
        }
        let mut keys = std::collections::HashSet::new();
        for s in &m.settings {
            let k = s["key"]
                .as_str()
                .filter(|x| !x.is_empty())
                .ok_or_else(|| PluginError::invalid("設定項缺少 key"))?;
            if !keys.insert(k)
                || !s["label"].is_string()
                || !matches!(
                    s["type"].as_str(),
                    Some("text" | "password" | "switch" | "number" | "select")
                )
            {
                return Err(PluginError::invalid("設定項無效或 key 重複"));
            }
            if let Some(v) = s.get("default") {
                validate_setting(s, v)?;
            }
        }
        for v in m.timeouts.values() {
            if !v.is_finite() {
                return Err(PluginError::invalid("調用預算必須為有限數值"));
            }
        }
        Ok(m)
    }
    pub(crate) fn allows_api_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        self.guo_hosts.as_ref().is_none_or(|rules| rules.iter().any(|rule| {
            rule == host || rule.strip_prefix('*').is_some_and(|suffix| host.ends_with(suffix))
        }))
    }
    pub(crate) fn authorizes_guo_key(&self, url: &url::Url) -> bool {
        if url.scheme() != "https" || !url.host_str().is_some_and(|host| self.allows_api_host(host)) {
            return false;
        }
        let Some(path) = guo_key_path(url.path()) else { return false };
        self.guo_media_auth_paths.iter().any(|prefix| {
            guo_key_path(prefix).is_some_and(|prefix| {
                path.strip_prefix(prefix.as_ref()).is_some_and(|tail| {
                    tail.is_empty() || prefix.ends_with('/') || tail.starts_with('/')
                })
            })
        })
    }
    pub fn budget(&self, method: &str) -> std::time::Duration {
        let (kind, default, max) = if method == "transformResource" {
            ("transform", 5.0, 10.0)
        } else if matches!(
            method,
            "media.resolvePlayback" | "resolver.resolve" | "live.resolve"
        ) {
            ("playback", 20.0, 60.0)
        } else if method == "auth.submit" {
            ("login", 30.0, 60.0)
        } else {
            ("read", 15.0, 30.0)
        };
        std::time::Duration::from_secs_f64(
            self.timeouts
                .get(kind)
                .copied()
                .unwrap_or(default)
                .clamp(5.0, max),
        )
    }
}
pub fn validate_setting(s: &Value, v: &Value) -> Result<()> {
    let valid = match s["type"].as_str() {
        Some("text" | "password") => v.is_string(),
        Some("switch") => v.is_boolean(),
        Some("number") => v.as_f64().is_some_and(|v| {
            v.is_finite()
                && s["min"].as_f64().is_none_or(|min| v >= min)
                && s["max"].as_f64().is_none_or(|max| v <= max)
        }),
        Some("select") => {
            v.is_string()
                && s["options"]
                    .as_array()
                    .is_some_and(|opts| opts.iter().any(|x| x["value"] == *v))
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(PluginError::invalid("設定值類型、範圍或選項無效"))
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalUrl {
    pub canonical: String,
    pub scheme: String,
    pub host: Option<String>,
}
fn bidi_format(c: char) -> bool {
    matches!(
        c,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}
fn external_ed2k_body(raw: &str) -> Option<&str> {
    raw.split_once("://").and_then(|(scheme, body)| {
        (scheme.eq_ignore_ascii_case("ed2k") && body.starts_with('|') && body.ends_with("|/"))
            .then_some(body)
    })
}
pub fn external_url(raw: &str) -> Result<ExternalUrl> {
    if raw.len() > 8192
        || raw.chars().any(char::is_control)
        || raw.chars().any(bidi_format)
    {
        return Err(PluginError::invalid("資源地址無效"));
    }
    // eD2k uses a pipe-delimited link body, not a URL authority/host.
    if let Some(body) = external_ed2k_body(raw) {
        return Ok(ExternalUrl {
            canonical: format!("ed2k://{body}"),
            scheme: "ed2k".into(),
            host: None,
        });
    }
    let mut target = url::Url::parse(raw).map_err(|_| PluginError::invalid("需要絕對資源地址"))?;
    if !matches!(
        target.scheme(),
        "http" | "https" | "magnet" | "ed2k" | "rtsp" | "rtmp"
    ) || !target.username().is_empty()
        || target.password().is_some()
    {
        return Err(PluginError::invalid("資源地址協議或認證資訊不合法"));
    }
    if matches!(target.scheme(), "rtsp" | "rtmp") {
        // These schemes have opaque hosts in the URL parser. Match HTTP's IP/IDNA
        // normalization so the confirmation, domain rules and OS see the same host.
        let raw_host = target.host_str().ok_or_else(|| PluginError::invalid("串流地址缺少主機名"))?;
        let host = url::Host::parse(raw_host).map_err(|_| PluginError::invalid("串流主機名無效"))?;
        target.set_host(Some(&host.to_string())).map_err(|_| PluginError::invalid("串流主機名無效"))?;
    }
    let canonical = target.to_string();
    if canonical.len() > 8192 {
        return Err(PluginError::invalid("資源地址無效"));
    }
    Ok(ExternalUrl {
        canonical,
        scheme: target.scheme().into(),
        host: target.host_str().map(String::from),
    })
}
pub fn url(raw: &str, allow_http: bool, external: bool) -> Result<()> {
    if external {
        return external_url(raw).map(|_| ());
    }
    if raw.len() > 8192 || raw.chars().any(char::is_control) {
        return Err(PluginError::invalid("資源地址無效"));
    }
    let u = url::Url::parse(raw).map_err(|_| PluginError::invalid("需要絕對資源地址"))?;
    let valid = u.scheme() == "https" || allow_http && u.scheme() == "http";
    if !valid || !u.username().is_empty() || u.password().is_some() {
        return Err(PluginError::invalid("資源地址協議或認證資訊不合法"));
    }
    Ok(())
}
pub(crate) fn object(v: Value) -> Result<Map<String, Value>> {
    match v {
        Value::Object(o) => Ok(o),
        _ => Err(PluginError::internal("插件返回值必須為對象")),
    }
}
pub(crate) fn required<'a>(o: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    o.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PluginError::internal(format!("返回值缺少 {key}")))
}
pub(crate) fn id(o: &Map<String, Value>, key: &str) -> Result<()> {
    if required(o, key)?.len() > 256 {
        Err(PluginError::internal(format!("{key} 超長")))
    } else {
        Ok(())
    }
}
pub(crate) fn keep(o: &mut Map<String, Value>, keys: &[&str]) {
    o.retain(|k, _| keys.contains(&k.as_str()));
}
pub(crate) fn text(o: &mut Map<String, Value>, key: &str, max: usize) -> Result<()> {
    if let Some(v) = o.get_mut(key) {
        let Value::String(s) = v else {
            return Err(PluginError::internal(format!("{key} 必須為文本")));
        };
        if s.len() > max {
            if let Some((end, _)) = s.char_indices().nth(max) {
                s.truncate(end);
            }
        }
    }
    Ok(())
}
pub fn media_item(v: Value, http: bool) -> Result<Value> {
    let mut o = object(v)?;
    id(&o, "id")?;
    required(&o, "title")?;
    keep(
        &mut o,
        &[
            "id",
            "title",
            "type",
            "cover",
            "backdrop",
            "description",
            "tags",
            "score",
            "year",
            "status",
            "episodeCount",
            "totalEpisodes",
            "durationSec",
            "stats",
            "author",
            "publishedAt",
            "updatedAt",
            "badge",
            "entryEpisodeId",
        ],
    );
    for k in ["title", "badge", "description"] {
        text(
            &mut o,
            k,
            if k == "badge" {
                8
            } else if k == "description" {
                5000
            } else {
                200
            },
        )?;
    }
    if let Some(v) = o.remove("tags") {
        o.insert(
            "tags".into(),
            list(v, 100, |v| {
                v.as_str()
                    .map(|s| json!(s.chars().take(60).collect::<String>()))
                    .ok_or_else(|| PluginError::internal("tags 必須為文本"))
            })?,
        );
    }
    for k in ["score", "durationSec"] {
        if o.get(k)
            .is_some_and(|v| !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0))
        {
            return Err(PluginError::internal(format!("{k} 必須為非負數")));
        }
    }
    if let Some(v) = o.remove("author") {
        let mut a = object(v)?;
        id(&a, "id")?;
        required(&a, "name")?;
        text(&mut a, "name", 200)?;
        text(&mut a, "description", 5000)?;
        if let Some(v) = a.remove("avatar") {
            a.insert("avatar".into(), resource(v, http)?);
        }
        if a.get("followers").is_some_and(|v| !v.as_u64().is_some()) {
            return Err(PluginError::internal("followers 必須為非負整數"));
        }
        keep(
            &mut a,
            &["id", "name", "description", "avatar", "followers"],
        );
        o.insert("author".into(), Value::Object(a));
    }
    if let Some(v) = o.remove("stats") {
        let mut stats = object(v)?;
        keep(
            &mut stats,
            &["plays", "hot", "likes", "favorites", "comments"],
        );
        if stats.values().any(|v| {
            !v.as_f64()
                .is_some_and(|n| n.is_finite() && n >= 0.0 && n.fract() == 0.0)
        }) {
            return Err(PluginError::internal("stats 必須為非負整數"));
        }
        o.insert("stats".into(), Value::Object(stats));
    }
    if o.contains_key("entryEpisodeId") {
        id(&o, "entryEpisodeId")?;
    }
    if o.get("status")
        .is_some_and(|v| !matches!(v.as_str(), Some("ongoing" | "finished" | "upcoming")))
    {
        return Err(PluginError::internal("status 無效"));
    }
    for k in ["cover", "backdrop"] {
        if let Some(v) = o.remove(k) {
            o.insert(k.into(), resource(v, http)?);
        }
    }
    for k in [
        "year",
        "episodeCount",
        "totalEpisodes",
        "publishedAt",
        "updatedAt",
    ] {
        if let Some(v) = o.get(k) {
            if !v.as_f64().is_some_and(|x| x >= 0.0 && x.fract() == 0.0) {
                return Err(PluginError::internal(format!("{k} 必須為非負整數")));
            }
        }
    }
    if let Some(v) = o.get("type") {
        if !matches!(
            v.as_str(),
            Some(
                "movie"
                    | "series"
                    | "anime"
                    | "variety"
                    | "documentary"
                    | "short"
                    | "live"
                    | "other"
            )
        ) {
            o.insert("type".into(), json!("other"));
        }
    }
    Ok(Value::Object(o))
}
pub fn resource(v: Value, http: bool) -> Result<Value> {
    if let Some(s) = v.as_str() {
        url(s, http, false)?;
        return Ok(v);
    }
    let mut o = object(v)?;
    url(required(&o, "url")?, http, false)?;
    keep(
        &mut o,
        &["url", "headers", "redirectHeaders", "transform"],
    );
    Ok(Value::Object(o))
}
fn playlist(v: Value, http: bool) -> Result<Value> {
    let mut p = object(v)?;
    id(&p, "id")?;
    text(&mut p, "label", 200)?;
    if p.get("next").is_some_and(|v| !v.is_null() && !v.is_string()) {
        return Err(PluginError::internal("next 必須為字符串或 null"));
    }
    if p.get("kind").is_some_and(|v| !matches!(v.as_str(), Some("main" | "dub" | "extra" | "other"))) {
        return Err(PluginError::internal("播放列表 kind 無效"));
    }
    let episodes = list(p.remove("episodes").unwrap_or(Value::Null), 5000, |v| episode(v, http))?;
    p.insert("episodes".into(), episodes);
    keep(&mut p, &["id", "label", "kind", "episodes", "next"]);
    Ok(Value::Object(p))
}
fn episode(v: Value, http: bool) -> Result<Value> {
    let mut o = object(v)?;
    id(&o, "id")?;
    if !o
        .get("index")
        .and_then(Value::as_f64)
        .is_some_and(|x| x >= 1.0 && x.fract() == 0.0)
    {
        return Err(PluginError::internal("分集 index 必須為正整數"));
    }
    keep(
        &mut o,
        &[
            "id",
            "index",
            "season",
            "episodeNumber",
            "label",
            "title",
            "durationSec",
            "airDate",
            "thumbnail",
            "locked",
            "lockReason",
        ],
    );
    if let Some(v) = o.remove("thumbnail") {
        o.insert("thumbnail".into(), resource(v, http)?);
    }
    for k in ["season", "airDate"] {
        if o.get(k).is_some_and(|v| {
            !v.as_f64()
                .is_some_and(|n| n.is_finite() && n >= 0.0 && n.fract() == 0.0)
        }) {
            return Err(PluginError::internal(format!("{k} 必須為非負整數")));
        }
    }
    for k in ["episodeNumber", "durationSec"] {
        if o.get(k)
            .is_some_and(|v| !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0))
        {
            return Err(PluginError::internal(format!("{k} 必須為非負數")));
        }
    }
    for k in ["label", "title", "lockReason"] {
        text(&mut o, k, 200)?;
    }
    if o.get("locked").is_some_and(|v| !v.is_boolean()) {
        return Err(PluginError::internal("locked 必須為布爾值"));
    }
    Ok(Value::Object(o))
}
fn list<F: Fn(Value) -> Result<Value>>(v: Value, max: usize, f: F) -> Result<Value> {
    let Value::Array(items) = v else {
        return Err(PluginError::internal("返回值應為數組"));
    };
    Ok(Value::Array(items.into_iter().take(max).filter_map(|v| f(v).ok()).collect()))
}
pub fn playback(v: Value, http: bool, resolver: bool) -> Result<Value> {
    let mut o = object(v)?;
    let streams = list(o.remove("streams").unwrap_or(Value::Null), 16, |v| {
        let mut s = object(v)?;
        let kind = s.get("kind").and_then(Value::as_str).unwrap_or("media");
        if !matches!(kind, "media" | "page" | "external") || resolver && kind == "page" {
            return Err(PluginError::internal("無效流類型或遞歸解析"));
        }
        let is_page = kind == "page";
        let is_media = kind == "media";
        let raw_url = required(&s, "url")?;
        if kind == "external" {
            s.insert("url".into(), Value::String(external_url(raw_url)?.canonical));
        } else {
            url(raw_url, http, false)?;
        }
        if is_media
            && !matches!(
                s.get("format").and_then(Value::as_str),
                Some("hls" | "progressive" | "dash")
            )
        {
            return Err(PluginError::internal("直接流缺少 format"));
        }
        if !is_page {
            s.remove("resolverHeaders");
        }
        for key in ["label", "serverId", "resolverId"] {
            text(&mut s, key, if key == "label" { 200 } else { 256 })?;
        }
        if let Some(external) = s.remove("external") {
            let mut hint = object(external)?;
            text(&mut hint, "app", 200)?;
            text(&mut hint, "mime", 200)?;
            keep(&mut hint, &["app", "mime"]);
            s.insert("external".into(), Value::Object(hint));
        }
        for key in ["height", "bitrate"] {
            if s.get(key)
                .is_some_and(|v| !v.as_u64().is_some_and(|n| n > 0))
            {
                return Err(PluginError::internal(format!("{key} 必須為正整數")));
            }
        }
        if s.get("codec")
            .is_some_and(|v| !matches!(v.as_str(), Some("h264" | "hevc" | "av1")))
        {
            return Err(PluginError::internal("無效影片編碼"));
        }
        keep(
            &mut s,
            &[
                "url",
                "kind",
                "format",
                "codec",
                "label",
                "height",
                "bitrate",
                "serverId",
                "live",
                "headers",
                "redirectHeaders",
                "resolverHeaders",
                "resolverId",
                "guoHlsKey",
                "transforms",
                "external",
            ],
        );
        Ok(Value::Object(s))
    })?;
    if streams.as_array().is_none_or(Vec::is_empty) {
        return Err(PluginError::internal("沒有合法可播放流"));
    }
    o.insert("streams".into(), streams);
    keep(
        &mut o,
        &[
            "streams",
            "servers",
            "subtitles",
            "expiresAt",
            "durationSec",
            "resumeSec",
            "skip",
        ],
    );
    if let Some(v) = o.remove("servers") {
        let servers = list(v, 20, |v| {
            let mut server = object(v)?;
            id(&server, "id")?;
            text(&mut server, "label", 200)?;
            keep(&mut server, &["id", "label"]);
            Ok(Value::Object(server))
        })?;
        let mut seen = std::collections::HashSet::new();
        o.insert(
            "servers".into(),
            json!(servers
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| seen.insert(s["id"].to_string()))
                .collect::<Vec<_>>()),
        );
    }
    if let Some(v) = o.remove("subtitles") {
        o.insert(
            "subtitles".into(),
            list(v, 32, |v| {
                let mut s = object(v)?;
                url(required(&s, "url")?, http, false)?;
                if !matches!(
                    s.get("format").and_then(Value::as_str),
                    Some("vtt" | "srt" | "ass")
                ) {
                    return Err(PluginError::internal("字幕 format 無效"));
                }
                if s.get("language").is_some_and(|v| !v.is_string()) {
                    return Err(PluginError::internal("字幕 language 必須為文本"));
                }
                text(&mut s, "label", 200)?;
                if s.get("default").is_some_and(|v| !v.is_boolean()) {
                    return Err(PluginError::internal("字幕 default 必須為布爾值"));
                }
                crate::network::headers(s.get("headers").unwrap_or(&Value::Null))?;
                keep(
                    &mut s,
                    &[
                        "url",
                        "format",
                        "language",
                        "label",
                        "default",
                        "headers",
                        "redirectHeaders",
                    ],
                );
                Ok(Value::Object(s))
            })?,
        );
    }
    Ok(Value::Object(o))
}
pub fn validate_result(method: &str, v: Value, http: bool) -> Result<Value> {
    validate_result_with_warnings(method, v, http, &mut Vec::new())
}
pub(crate) fn validate_result_with_warnings(
    method: &str,
    v: Value,
    http: bool,
    warnings: &mut Vec<String>,
) -> Result<Value> {
    if crate::forms::supports(method) {
        return crate::forms::validate(method, v, http, warnings);
    }
    if crate::content::supports(method) {
        return crate::content::validate(method, v, http, warnings);
    }
    match method {
        "media.getDetail" => {
            let mut o = object(v)?;
            let playlists = crate::content::rows(
                o.remove("playlists").unwrap_or(Value::Null), 20, "playlists", warnings,
                |v, _| playlist(v, http),
            )?;
            if playlists.as_array().is_none_or(Vec::is_empty) {
                return Err(PluginError::internal("詳情缺少合法播放列表"));
            }
            let [seasons, related, interaction, people, trailers] =
                ["seasons", "related", "interaction", "people", "trailers"].map(|k| o.remove(k));
            let mut item = object(media_item(Value::Object(o), http)?)?;
            item.insert("playlists".into(), playlists);
            if let Some(v) = seasons {
                item.insert(
                    "seasons".into(),
                    list(v, 100, |v| {
                        let mut s = object(v)?;
                        if !s["number"].as_u64().is_some() {
                            return Err(PluginError::internal("season.number 無效"));
                        }
                        required(&s, "label")?;
                        text(&mut s, "label", 200)?;
                        keep(&mut s, &["number", "label"]);
                        Ok(Value::Object(s))
                    })?,
                );
            }
            if let Some(v) = related {
                item.insert("related".into(), list(v, 100, |v| media_item(v, http))?);
            }
            if let Some(v) = interaction {
                item.insert("interaction".into(), crate::content::interaction(v)?);
            }
            for (k, field) in [("people", people), ("trailers", trailers)] {
                if let Some(v) = field {
                    item.insert(k.into(), v);
                }
            }
            Ok(Value::Object(item))
        }
        "search.search" | "feed.list" | "home.listSection" | "catalog.list"
        | "media.listEpisodes" => {
            let mut o = object(v)?;
            let items = list(o.remove("items").unwrap_or(Value::Null), 100, |v| {
                if method == "media.listEpisodes" {
                    episode(v, http)
                } else {
                    media_item(v, http)
                }
            })?;
            keep(&mut o, &["next", "total"]);
            if o.get("next")
                .is_some_and(|v| !v.is_null() && !v.is_string())
            {
                return Err(PluginError::internal("next 必須為字符串或 null"));
            }
            o.insert("items".into(), items);
            Ok(Value::Object(o))
        }
        "media.resolvePlayback" | "resolver.resolve" | "live.resolve" => {
            playback(v, http, method == "resolver.resolve")
        }
        "endpoints.list" => {
            let v = list(v, 100, |v| {
                let mut o = object(v)?;
                id(&o, "id")?;
                let raw = required(&o, "url")?;
                url(raw, http, false)?;
                let u = url::Url::parse(raw).unwrap();
                if u.path() != "/" || u.query().is_some() || u.fragment().is_some() {
                    return Err(PluginError::internal("線路必須為純 origin"));
                }
                o.insert("url".into(), json!(u.origin().ascii_serialization()));
                keep(&mut o, &["id", "label", "url"]);
                Ok(Value::Object(o))
            })?;
            let mut ids = std::collections::HashSet::new();
            let mut urls = std::collections::HashSet::new();
            if v.as_array().unwrap().iter().any(|v| {
                !ids.insert(v["id"].clone().to_string())
                    || !urls.insert(v["url"].clone().to_string())
            }) {
                return Err(PluginError::internal("線路 ID 或 origin 重複"));
            }
            Ok(v)
        }
        "media.matchUrl" => {
            if v.is_null() {
                Ok(v)
            } else {
                let mut o = object(v)?;
                id(&o, "mediaId")?;
                keep(&mut o, &["mediaId", "episodeId"]);
                Ok(Value::Object(o))
            }
        }
        "search.suggest" | "search.trending" => list(v, 100, |v| {
            v.as_str()
                .map(|s| json!(s.chars().take(200).collect::<String>()))
                .ok_or_else(|| PluginError::internal("聯想應為字符串"))
        }),
        _ => Err(PluginError::new(
            "UNSUPPORTED",
            format!("尚未實現該返回類型校驗：{method}"),
        )),
    }
}

#[cfg(test)]
mod guo_key_path_tests {
    use super::*;

    #[test]
    fn guo_key_credentials_use_unambiguous_https_paths_and_host_boundaries() {
        let meta = |paths| Meta::parse(json!({
            "id":"guo.scope", "protocol":1, "version":"1.0.0", "name":"Scope",
            "guoHosts":["example.test"], "guoMediaAuthPaths":paths
        }));
        let module = meta(json!(["/api/key", "/other/keys/"])).unwrap();
        let url = |tail: &str| url::Url::parse(&format!("https://example.test{tail}")).unwrap();
        assert!(module.authorizes_guo_key(&url("/api/key")));
        assert!(module.authorizes_guo_key(&url("/api/%6bey/part%20one?token=%252F")));
        assert!(module.authorizes_guo_key(&url("/other/keys/7")));
        for path in ["/api/keyring", "/api/key//child", "/api/key/test%2Fname",
            "/api/key/%255cother", "/api/key/%00", "/api/key/%3bparam", "/api/key/%2e%2e/other"] {
            assert!(!module.authorizes_guo_key(&url(path)), "{path}");
        }
        for raw in ["http://example.test/api/key", "https://other.test/api/key"] {
            assert!(!module.authorizes_guo_key(&url::Url::parse(raw).unwrap()));
        }
        for prefix in ["/api%2fkey", "/api/%252e/", "/api/../key", "/api//key"] {
            assert!(meta(json!([prefix])).is_err(), "{prefix}");
        }
    }
}
