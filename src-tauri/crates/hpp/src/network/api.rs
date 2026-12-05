use super::*;
use reqwest::StatusCode;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

#[derive(Clone, Copy)]
pub enum Queue {
    Api,
    Endpoint,
    Media,
    Image,
    Subtitle,
    Playlist,
    Key,
}

struct Permits {
    _plugin: OwnedSemaphorePermit,
    _host: OwnedSemaphorePermit,
}

pub(super) struct Outgoing {
    target: Url,
    method: Method,
    headers: HeaderMap,
    body: Option<Vec<u8>>,
    cookies: bool,
    generation: Option<String>,
    account_epoch: u64,
}

pub(super) struct BufferedResponse {
    pub status: StatusCode,
    pub url: Url,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
    pub allows_storage: bool,
}

pub(super) struct Flight {
    pub(super) result: watch::Sender<Option<Result<Arc<BufferedResponse>>>>,
}

fn allows_http_storage(headers: &HeaderMap) -> bool {
    !headers.contains_key("set-cookie")
        && [("cache-control", "no-store"), ("vary", "*")]
            .iter()
            .all(|&(header, forbidden)| {
                headers.get_all(header).iter().all(|value| {
                    value.to_str().is_ok_and(|s| {
                        s.split(',')
                            .all(|token| !token.trim().eq_ignore_ascii_case(forbidden))
                    })
                })
            })
}

impl Network {
    pub(super) fn outgoing(
        &self,
        target: Url,
        method: Method,
        mut headers: HeaderMap,
        body: Option<Vec<u8>>,
        cookies: bool,
        account_epoch: u64,
    ) -> Result<Outgoing> {
        let (generation, cookie) = self.request_cookies_at_epoch(
            &target,
            cookies && !headers.contains_key("cookie"),
            Some(account_epoch),
        )?;
        if !cookie.is_empty() {
            headers.insert(
                "cookie",
                HeaderValue::from_str(&cookie).map_err(|_| PluginError::invalid("Cookie 無效"))?,
            );
        }
        headers
            .entry("user-agent")
            .or_insert(HeaderValue::from_static("HGhub/HPP-dev"));
        Ok(Outgoing {
            target,
            method,
            headers,
            body,
            cookies,
            generation,
            account_epoch,
        })
    }

    fn check_cooldown(&self, host: &str) -> Result<()> {
        let now = Instant::now();
        let mut cooldown = self.cooldown.lock().unwrap();
        cooldown.retain(|_, until| *until > now);
        if let Some(until) = cooldown.get(host) {
            let mut e = PluginError::new("RATE_LIMITED", "該主機正在冷卻");
            e.retry_after_sec = Some(until.duration_since(now).as_secs().max(1));
            return Err(e);
        }
        Ok(())
    }

    async fn permits(&self, host: &str, cancel: &CancellationToken) -> Result<Permits> {
        let gate = {
            let mut hosts = self.hosts.lock().unwrap();
            hosts.retain(|_, gate| gate.strong_count() > 0);
            if let Some(gate) = hosts.get(host).and_then(Weak::upgrade) {
                gate
            } else {
                let gate = Arc::new(Semaphore::new(4));
                hosts.insert(host.to_string(), Arc::downgrade(&gate));
                gate
            }
        };
        // A saturated host must not occupy all plugin slots while waiting.
        let host = tokio::select! {
            _ = cancel.cancelled() => return Err(PluginError::cancelled()),
            value = gate.acquire_owned() => value.map_err(|_| PluginError::internal("網絡隊列已關閉"))?,
        };
        let plugin = tokio::select! {
            _ = cancel.cancelled() => return Err(PluginError::cancelled()),
            value = self.gate.clone().acquire_owned() => value.map_err(|_| PluginError::internal("網絡隊列已關閉"))?,
        };
        Ok(Permits {
            _plugin: plugin,
            _host: host,
        })
    }

    pub(super) async fn send(
        &self,
        outgoing: Outgoing,
        queue: Queue,
        cancel: &CancellationToken,
    ) -> Result<Response> {
        if cancel.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        let host = outgoing.target.host_str().unwrap();
        self.check_cooldown(host)?;
        let permits = if matches!(queue, Queue::Api | Queue::Endpoint) {
            let permits = self.permits(host, cancel).await?;
            self.rate_limit(cancel).await?;
            Some(Arc::new(permits))
        } else {
            None
        };
        self.check_cooldown(host)?;
        if outgoing.account_epoch != self.account_epoch() {
            return Err(PluginError::cancelled());
        }
        let purpose = match queue {
            Queue::Api => "API",
            Queue::Endpoint => "線路探測",
            Queue::Image => "圖片",
            Queue::Subtitle => "字幕",
            Queue::Playlist => "播放清單",
            Queue::Key => "媒體金鑰",
            Queue::Media => "影音",
        };
        // Plugin API traffic is restricted to the module's declared destinations on
        // every hop. Media CDNs are subject to the normal player/domain policy.
        let declared = !matches!(queue, Queue::Api | Queue::Endpoint)
            || self.meta.allows_api_host(host);
        let decision = self.guard.plugin_domain_decision(
            self.host_owner.unwrap_or(&self.meta.id), &self.meta.name, host, purpose, declared,
        );
        self.record_connection(host, purpose, decision.is_err());
        decision?;
        let client = self.client(&outgoing.target, cancel).await?;
        let mut request = client
            .request(outgoing.method, outgoing.target.clone())
            .headers(outgoing.headers);
        if let Some(body) = outgoing.body {
            request = request.body(body);
        }
        let mut response = tokio::select! {
            _ = cancel.cancelled() => return Err(PluginError::cancelled()),
            value = request.send() => value.map_err(|e| PluginError::new("NETWORK", crate::proxy::connection_error(&e)))?,
        };
        if self.receive_cookies(
            &outgoing.target,
            response.headers_mut(),
            outgoing.generation.as_deref(),
            outgoing.account_epoch,
            outgoing.cookies,
        )? {
            response.extensions_mut().insert(RedactedSetCookie);
        }
        if matches!(response.status().as_u16(), 429 | 503) {
            if let Some(sec) = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
            {
                let mut cooldown = self.cooldown.lock().unwrap();
                let now = Instant::now();
                cooldown.retain(|_, until| *until > now);
                if sec > 0 {
                    const MAX_COOLDOWN_HOSTS: usize = 4096;
                    if cooldown.len() >= MAX_COOLDOWN_HOSTS && !cooldown.contains_key(host) {
                        if let Some(first) = cooldown
                            .iter()
                            .min_by_key(|(_, until)| **until)
                            .map(|(host, _)| host.clone())
                        {
                            cooldown.remove(&first);
                        }
                    }
                    cooldown.insert(host.to_owned(), now + Duration::from_secs(sec.min(600)));
                }
            }
        }
        // API callers retain Response through chunk reads. Media streams use their
        // own permit, retained by the loopback response body.
        if let Some(permits) = permits {
            response.extensions_mut().insert(permits);
        }
        Ok(response)
    }

    pub(super) fn redirect(
        &self,
        target: &Url,
        status: StatusCode,
        headers: &HeaderMap,
        follow: bool,
        hop: usize,
    ) -> Result<Option<Url>> {
        if !follow || !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(None);
        }
        if hop == 5 {
            return Err(PluginError::new("NETWORK", "重定向次數超過上限"));
        }
        let location = headers
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| PluginError::new("NETWORK", "重定向缺少 Location"))?;
        let next = target
            .join(location)
            .map_err(|_| PluginError::new("NETWORK", "重定向地址無效"))?;
        if target.scheme() == "https" && next.scheme() != "https" {
            return Err(PluginError::new("NETWORK", "禁止 HTTPS 降級"));
        }
        self.target(next.as_str()).map(Some)
    }

    pub(super) async fn buffered(
        self: &Arc<Self>,
        mut target: Url,
        method: Method,
        mut headers: HeaderMap,
        body: Option<Vec<u8>>,
        cookies: bool,
        follow: bool,
        redirect_headers: HeaderNames,
        max: usize,
        account_epoch: u64,
        cancel: &CancellationToken,
    ) -> Result<(Arc<BufferedResponse>, bool)> {
        let mut allows_storage = true;
        let initial = target.origin();
        for hop in 0..=5 {
            target.set_fragment(None);
            if target.origin() != initial {
                retain_redirect_headers(&mut headers, &redirect_headers);
            }
            let outgoing = self.outgoing(
                target.clone(),
                method.clone(),
                headers.clone(),
                body.clone(),
                cookies,
                account_epoch,
            )?;
            let response = self.shared_hop(outgoing, follow, max, cancel).await?;
            allows_storage &= response.allows_storage;
            if let Some(next) =
                self.redirect(&target, response.status, &response.headers, follow, hop)?
            {
                target = next;
            } else {
                let cacheable = allows_storage && response.status.is_success();
                return Ok((response, cacheable));
            }
        }
        unreachable!("redirect rejects a sixth hop")
    }

    async fn read_hop(
        &self,
        outgoing: Outgoing,
        follow: bool,
        max: usize,
        cancel: &CancellationToken,
    ) -> Result<Arc<BufferedResponse>> {
        let mut response = self.send(outgoing, Queue::Api, cancel).await?;
        let mut bytes = Vec::new();
        if !follow || !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            while let Some(chunk) = tokio::select! {
                _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                value = response.chunk() => value.map_err(|_| PluginError::new("NETWORK", "響應讀取失敗"))?,
            } {
                if bytes.len() + chunk.len() > max {
                    return Err(PluginError::new("UPSTREAM_ERROR", "響應體超過 maxBytes"));
                }
                bytes.extend_from_slice(&chunk);
            }
        }
        Ok(Arc::new(BufferedResponse {
            status: response.status(),
            url: response.url().clone(),
            headers: response.headers().clone(),
            bytes,
            allows_storage: response.extensions().get::<RedactedSetCookie>().is_none()
                && allows_http_storage(response.headers()),
        }))
    }

    async fn shared_hop(
        self: &Arc<Self>,
        outgoing: Outgoing,
        follow: bool,
        max: usize,
        cancel: &CancellationToken,
    ) -> Result<Arc<BufferedResponse>> {
        self.check_cooldown(outgoing.target.host_str().unwrap())?;
        if outgoing.method != Method::GET
            || has_credential_headers(&outgoing.headers)
        {
            return self.read_hop(outgoing, follow, max, cancel).await;
        }
        let key = json!([
            self.cache_policy(),
            outgoing.target.as_str(),
            outgoing
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_bytes()))
                .collect::<std::collections::BTreeMap<_, _>>(),
            outgoing.cookies,
            outgoing.generation,
            outgoing.account_epoch,
            follow,
            max,
        ])
        .to_string();
        let mut receiver = {
            let mut pending = self.inflight.lock().unwrap();
            if let Some(flight) = pending.get(&key).filter(|f| !f.result.is_closed()) {
                flight.result.subscribe()
            } else {
                let (result, receiver) = watch::channel(None);
                let flight = Arc::new(Flight { result });
                pending.insert(key.clone(), flight.clone());
                let network = self.clone();
                tokio::spawn(async move {
                    let cancel = CancellationToken::new();
                    let work = network.read_hop(outgoing, follow, max, &cancel);
                    tokio::pin!(work);
                    let result = loop {
                        tokio::select! {
                            biased;
                            _ = flight.result.closed() => {
                                let mut pending = network.inflight.lock().unwrap();
                                if flight.result.is_closed() {
                                    if pending.get(&key).is_some_and(|current| Arc::ptr_eq(current, &flight)) {
                                        pending.remove(&key);
                                    }
                                    break Err(PluginError::cancelled());
                                }
                            },
                            value = &mut work => break value,
                        }
                    };
                    cancel.cancel();
                    let mut pending = network.inflight.lock().unwrap();
                    if pending
                        .get(&key)
                        .is_some_and(|current| Arc::ptr_eq(current, &flight))
                    {
                        pending.remove(&key);
                    }
                    flight.result.send_replace(Some(result));
                });
                receiver
            }
        };
        loop {
            if cancel.is_cancelled() {
                return Err(PluginError::cancelled());
            }
            if let Some(result) = receiver.borrow().clone() {
                return result;
            }
            tokio::select! {
                _ = cancel.cancelled() => return Err(PluginError::cancelled()),
                changed = receiver.changed() => changed.map_err(|_| PluginError::internal("網絡合並請求缺少結果"))?,
            }
        }
    }
}
