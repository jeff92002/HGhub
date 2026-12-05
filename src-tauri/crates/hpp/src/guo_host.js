// The API v1 host lives in the same isolated QuickJS instance as its module.
function makeGuoHost(hg, manifest) {
  const bridge = hg.guo;
  const cache = new Map();
  let locked = false;

  function invalid(message) { return new hg.PluginError("INVALID_ARGUMENT", message); }
  function mediaUrl(raw) {
    const url = new URL(raw);
    if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) {
      throw invalid("無效的小果資源網址");
    }
    return url;
  }
  function bytes(value) {
    if (typeof value === "string") return hg.codec.utf8Encode(value);
    if (value instanceof Uint8Array) return value;
    if (value instanceof ArrayBuffer || Array.isArray(value)) return new Uint8Array(value);
    throw invalid("需要字串或位元組陣列");
  }
  function responseHeaders(response) {
    const headers = Object.create(null);
    for (const [key, value] of Object.entries(response.headers)) {
      const name = key.toLowerCase();
      const values = name === "set-cookie" ? response.setCookies : [value];
      headers[name] = values;
      headers[name.replace(/(^|-)[a-z]/g, part => part.toUpperCase())] = values;
    }
    return headers;
  }
  function fetch(request) {
    const start = mediaUrl(request.url);
    const method = (request.method || "GET").toUpperCase();
    const input = {
      url: start.href, method, headers: request.headers,
      responseType: request.binary ? "bytes" : "text",
      maxBytes: request.limit > 0 ? request.limit : 4 * 1024 * 1024,
      timeoutMs: request.timeoutMs || undefined, retry: 0,
      redirect: request.followRedirects ? "follow" : "manual",
      credentials: request.followRedirects ? "include" : "omit"
    };
    if (request.body != null && !(method === "GET" && request.body === "")) {
      input.body = typeof request.body === "string" ? request.body : bytes(request.body);
    }
    let response = bridge.request(input);
    // API v1 permits only same-origin redirects unless followRedirects is set.
    for (let hop = 0; !request.followRedirects && [301,302,303,307,308].includes(response.status) && response.headers.location; hop++) {
      const next = new URL(response.headers.location, input.url);
      if (hop >= 4 || next.origin !== start.origin || !["GET","HEAD"].includes(method)) {
        throw new hg.PluginError("NETWORK", "片源重定向超出容許範圍");
      }
      input.url = next.href;
      response = bridge.request(input);
    }
    const browserChallenge = response.headers["cf-mitigated"] === "challenge";
    const result = {
      status: response.status, url: response.url, headers: responseHeaders(response),
      body: response.data, oversized: false, blocked: browserChallenge
    };
    let accepted = (response.ok && !browserChallenge) || request.anyStatus;
    if (!accepted && !browserChallenge && request.acceptStatus?.includes(response.status)) {
      try { JSON.parse(request.binary ? hg.codec.utf8Decode(response.data) : response.data); accepted = true; }
      catch { /* Only JSON error responses qualify. */ }
    }
    if (!accepted) {
      const code = browserChallenge ? "INTERACTION_REQUIRED" : response.status === 429 ? "RATE_LIMITED" : "UPSTREAM_ERROR";
      throw Object.assign(new hg.PluginError(code, "片源回傳 HTTP " + response.status), result, {backoff: response.status === 429});
    }
    return result;
  }
  function mediaHeaders(credentials, referer) {
    const headers = {};
    if (credentials?.cookie) headers.Cookie = credentials.cookie;
    if (credentials?.origin) headers.Origin = credentials.origin;
    if (credentials?.userAgent) headers["User-Agent"] = credentials.userAgent;
    if (credentials?.referer || referer) headers.Referer = credentials?.referer || referer;
    return headers;
  }
  function fetchText(request) {
    const primary = mediaUrl(request.url);
    const headers = mediaHeaders(request, request.referer || request.url);
    if (request.body) {
      headers["Content-Type"] = "application/json";
      headers.Accept = "application/json";
    }
    if (request.noCache) headers["Cache-Control"] = "no-cache";
    // Never forward a site's explicit credentials to a different mirror.
    const candidates = [primary.href];
    if (!request.body && !request.cookie) {
      for (const mirror of request.mirrors || []) {
        const url = mediaUrl(mirror).href;
        if (!candidates.includes(url)) candidates.push(url);
      }
    }
    let lastError;
    for (const url of candidates) {
      try {
        const outgoing = {...headers};
        if (new URL(url).origin !== primary.origin) {
          delete outgoing.Origin;
          outgoing.Referer = mediaUrl(headers.Referer).origin + "/";
        }
        const value = fetch({url, method: request.body ? "POST" : "GET", headers:outgoing,
          body: request.body || undefined, followRedirects: true});
        return {body:value.body, url:value.url};
      } catch (error) {
        if (error.code === "CANCELLED" || error.code === "TIMEOUT" || error.code === "RATE_LIMITED") throw error;
        lastError = error;
      }
    }
    throw lastError;
  }
  function parseUrl(raw) {
    const url = new URL(raw);
    let path;
    try { path = decodeURIComponent(url.pathname); } catch { throw invalid("網址路徑編碼無效"); }
    return {scheme:url.protocol.slice(0,-1), host:url.host, hostname:url.hostname,
      path, port:url.port, query:url.search.slice(1), fragment:url.hash.slice(1),
      userInfo:Boolean(url.username || url.password), href:url.href};
  }
  function parseHtml(text) {
    const rows = JSON.parse(bridge.parseHtmlTree(text));
    const nodes = [];
    for (const [parent, value] of rows) {
      nodes.push(value);
      if (parent !== null) (nodes[parent].children ||= []).push(value);
    }
    return nodes[0];
  }
  function cacheGet(key) {
    const entry = cache.get(key);
    if (!entry) return null;
    if (entry.until && Date.now() >= entry.until) { cache.delete(key); return null; }
    return structuredClone(entry.value);
  }
  function cacheSet(key, value, ttl) {
    if (value == null || value === "") { cache.delete(key); return; }
    if (typeof key !== "string" || key.length > 1024 || JSON.stringify(value).length > 1024 * 1024) {
      throw invalid("小果快取項目過大");
    }
    if (!cache.has(key) && cache.size >= 512) {
      for (const [name, entry] of cache) if (entry.until && entry.until <= Date.now()) cache.delete(name);
      if (cache.size >= 512) {
        const discard = [...cache].find(([, entry]) => entry.until);
        if (!discard) throw new hg.PluginError("STORAGE_FULL","小果快取項目已滿");
        cache.delete(discard[0]);
      }
    }
    cache.set(key,{value:structuredClone(value),until:ttl > 0 ? Date.now() + ttl : 0});
  }
  function fetchPlaylist(request) {
    const {url, playlist} = bridge.playlist({url: request.url, referer: request.referer, credentials: request.credentials});
    let duration = 0;
    for (const segment of playlist.matchAll(/^\s*#EXTINF:\s*(\d+(?:\.\d+)?)/gm)) duration += Number(segment[1]);
    return {url, playlist, durationMs:Math.round(duration * 1000)};
  }
  function prepareMedia(media) {
    mediaUrl(media.url);
    // The HPP player fetches and validates HLS under the originating plugin's identity.
    return media;
  }
  function preserveIntegers(text) {
    return String(text).replace(/"(?:\\[\s\S]|[^"\\])*"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g, part =>
      /^-?\d+$/.test(part) && !Number.isSafeInteger(Number(part)) ? '"' + part + '"' : part);
  }
  function aes(operation, mode, key, iv, data, aad) {
    return hg.crypto[operation]({mode,key:bytes(key),iv:bytes(iv),padding:"none",aad:aad == null ? undefined : bytes(aad)},bytes(data));
  }
  function hkdfSha256(secret, salt, info, length) {
    if (!Number.isInteger(length) || length < 1 || length > 1024) throw invalid("HKDF 長度無效");
    const key = hg.crypto.hmac("sha256", bytes(salt), bytes(secret));
    const context = bytes(info);
    const out = new Uint8Array(length);
    let previous = new Uint8Array();
    for (let offset = 0, i = 1; offset < length; i++) {
      const block = new Uint8Array(previous.length + context.length + 1);
      block.set(previous);
      block.set(context, previous.length);
      block[block.length - 1] = i;
      previous = hg.crypto.hmac("sha256", key, block);
      const take = Math.min(previous.length, length - offset);
      out.set(previous.subarray(0, take), offset);
      offset += take;
    }
    return out;
  }
  function unsupportedECDH() {
    throw new hg.PluginError("UNSUPPORTED", "此小果模組需要未支援嘅 P-256 金鑰交換");
  }
  function exclusive(fn) {
    if (locked) throw invalid("exclusive 唔可以巢狀呼叫");
    locked = true;
    try { return fn(); } finally { locked = false; }
  }
  const host = {
    source:manifest.id,
    dramaId:id => manifest.id + ":" + String(id).trim(),
    chapterId:(id, key) => manifest.id + ":" + String(id).trim() + ":" + String(key).trim(),
    fetch, fetchText, fetchPlaylist, parseHtml, parseUrl, exclusive, cacheGet, cacheSet, preserveIntegers,
    resolveUrl:(base, ref) => new URL(ref, base).href,
    resolveRedirects:urls => {
      if (!Array.isArray(urls) || urls.length > 32) throw invalid("網址數量超限");
      return urls.map(url => fetch({url,method:"HEAD",followRedirects:true}).url);
    },
    prepareWebMedia:prepareMedia, finishMedia:prepareMedia,
    preferredSite:() => manifest.baseUrl || "",
    loadState:key => bridge.loadState(key) ?? "", saveState:(key, value) => bridge.saveState(key, String(value)),
    log:message => hg.log.info(String(message)), sleep:ms => bridge.sleep(ms),
    retries:() => 2, maxPages:() => 50,
    // Requests acquire a slot in HGhub's scheduler when the native request begins.
    reserve:() => 0, catalogContext:() => ({more:false, background:false}), isKnown:() => false,
    reportProgress:() => {},
    utf8Encode:value => hg.codec.utf8Encode(String(value)), utf8Decode:value => hg.codec.utf8Decode(bytes(value)),
    hexEncode:value => hg.codec.hexEncode(bytes(value)), hexDecode:value => hg.codec.hexDecode(String(value).trim()),
    base64Encode:value => hg.codec.base64Encode(bytes(value)), base64Decode:value => hg.codec.base64Decode(String(value).trim()),
    md5:value => hg.crypto.digest("md5",bytes(value)), sha256:value => hg.crypto.digest("sha256",bytes(value)),
    sha512:value => hg.crypto.digest("sha512",bytes(value)),
    randomBytes:size => {
      if (!Number.isInteger(size) || size < 0 || size > 1024) throw invalid("隨機位元組長度無效");
      return hg.crypto.randomBytes(size);
    },
    aesCbcEncrypt:(key,iv,data) => aes("aesEncrypt","cbc",key,iv,data),
    aesCbcDecrypt:(key,iv,data) => aes("aesDecrypt","cbc",key,iv,data),
    aesGcmSeal:(key,nonce,data,extra) => aes("aesEncrypt","gcm",key,nonce,data,extra),
    aesGcmOpen:(key,nonce,data,extra) => aes("aesDecrypt","gcm",key,nonce,data,extra),
    gzip:value => bridge.gzip(bytes(value)), gunzip:value => bridge.gunzip(bytes(value)),
    hkdfSha256, ecdhP256KeyPair:unsupportedECDH, ecdhP256:unsupportedECDH
  };
  return Object.freeze(host);
}
