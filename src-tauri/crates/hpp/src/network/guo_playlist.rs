//! API v1 allows a playback resolver to inspect a remote HLS manifest on a media
//! CDN. Do not expose a general-purpose HTTP client or credential jar here.
use super::*;

const PLAYLIST_BYTES: usize = 2 * 1024 * 1024;

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str().filter(|s| !s.is_empty())
}

impl Network {
    pub(crate) async fn guo_playlist(
        &self,
        p: &Value,
        cancel: &CancellationToken,
    ) -> Result<Transfer> {
        let mut target =
            self.target(field(p, "url").ok_or_else(|| PluginError::invalid("缺少 HLS 網址"))?)?;
        let initial = target.origin();
        let epoch = self.account_epoch();
        let credentials = &p["credentials"];
        let referer = field(credentials, "referer")
            .or_else(|| field(p, "referer"))
            .map(|raw| self.target(raw))
            .transpose()?;
        let mut credentials_allowed = self.meta.allows_api_host(target.host_str().unwrap_or(""));
        for hop in 0..=5 {
            let declared = self.meta.allows_api_host(target.host_str().unwrap_or(""));
            credentials_allowed &= declared && target.origin() == initial;
            let path = target.path().to_ascii_lowercase();
            if !declared && !path.ends_with(".m3u8") && !path.ends_with(".m3u") {
                return Err(PluginError::new(
                    "UNSUPPORTED",
                    "未聲明的 CDN 只可讀取 M3U8 播放清單網址",
                ));
            }
            let mut headers = HeaderMap::new();
            let mut header = |name, value: &str| -> Result<()> {
                let value = HeaderValue::from_str(value)
                    .map_err(|_| PluginError::invalid("播放清單請求頭無效"))?;
                headers.insert(name, value);
                Ok(())
            };
            if let Some(url) = &referer {
                if credentials_allowed && url.origin() == target.origin() {
                    let mut url = url.clone();
                    url.set_fragment(None);
                    header(reqwest::header::REFERER, url.as_str())?;
                } else {
                    header(
                        reqwest::header::REFERER,
                        &format!("{}/", url.origin().ascii_serialization()),
                    )?;
                }
            }
            if credentials_allowed {
                if let Some(agent) = field(credentials, "userAgent") {
                    header(reqwest::header::USER_AGENT, agent)?;
                }
                if let Some(origin) = field(credentials, "origin") {
                    let origin = self.target(origin)?.origin();
                    header(reqwest::header::ORIGIN, &origin.ascii_serialization())?;
                }
                if let Some(cookie) = field(credentials, "cookie") {
                    header(reqwest::header::COOKIE, cookie)?;
                }
            }
            let mut response = self
                .request_at_account_epoch(
                    target.as_str(),
                    Method::GET,
                    headers,
                    None,
                    false,
                    false,
                    Default::default(),
                    Queue::Playlist,
                    cancel,
                    epoch,
                )
                .await?;
            if let Some(next) =
                self.redirect(&target, response.status(), response.headers(), true, hop)?
            {
                target = next;
                continue;
            }
            if !response.status().is_success() {
                return Err(PluginError::new(
                    "UPSTREAM_ERROR",
                    format!("HLS 播放清單 HTTP {}", response.status().as_u16()),
                ));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = tokio::select! {
                _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                value = response.chunk() => value.map_err(|_| PluginError::new("NETWORK","HLS 播放清單讀取失敗"))?,
            } {
                if bytes.len() + chunk.len() > PLAYLIST_BYTES {
                    return Err(PluginError::new("UPSTREAM_ERROR", "HLS 播放清單超過 2 MiB"));
                }
                bytes.extend_from_slice(&chunk);
            }
            let text = std::str::from_utf8(&bytes)
                .ok()
                .map(|s| s.trim_start_matches('\u{feff}'))
                .filter(|s| {
                    s.lines().next() == Some("#EXTM3U")
                        && s.lines()
                            .skip(1)
                            .any(|line| line.starts_with("#EXT-X-") || line.starts_with("#EXTINF:"))
                })
                .ok_or_else(|| {
                    PluginError::new("UPSTREAM_CHANGED", "來源未提供有效的 HLS 播放清單")
                })?;
            return Ok(Transfer::from_json(
                json!({"playlist":text,"url":target.as_str()}),
            ));
        }
        unreachable!("redirect rejects a sixth hop")
    }
}
