// Appended to the validated manifest and CommonJS source by the native importer.
// Each instance runs in the same bounded QuickJS environment as an HPP plugin.
export default function (hg) {
  const host = makeGuoHost(hg, manifest);
  const module = { exports: {} };
  Function("module", "exports", "host", '"use strict";\n' + guoCode)(module, module.exports, host);
  const provider = module.exports;
  const caps = new Set(manifest.capabilities || []);
  for (const method of ["categories", "catalogPage", "detail", "resolveMedia"]) {
    if (typeof provider[method] !== "function") {
      throw new hg.PluginError("INVALID_ARGUMENT", "小果模組缺少 " + method);
    }
  }
  function call(method, ...args) {
    try {
      const value = provider[method](...args);
      if (value && typeof value.then === "function") {
        throw new hg.PluginError("UNSUPPORTED", "小果 API v1 方法必須同步返回：" + method);
      }
      return value;
    } catch (error) {
      if (error instanceof hg.PluginError) throw error;
      throw new hg.PluginError(error?.loginRequired ? "AUTH_REQUIRED" : "UPSTREAM_ERROR",
        String(error?.message || error).slice(0, 1000));
    }
  }

  function text(value) { return typeof value === "string" ? value.trim() : ""; }
  function idOf(drama) {
    const prefix = manifest.id + ":";
    return text(drama.sourceId) || (text(drama.id).startsWith(prefix) ? drama.id.slice(prefix.length) : text(drama.id));
  }
  function compactId(raw) {
    if (!raw) throw new hg.PluginError("UPSTREAM_CHANGED", "小果模組傳回空白識別碼");
    if (!raw.startsWith("~") && new TextEncoder().encode(raw).length <= 256) return raw;
    return "~" + hg.codec.hexEncode(hg.crypto.digest("sha256", raw));
  }
  async function item(drama) {
    const sourceId = idOf(drama), id = compactId(sourceId);
    if (id !== sourceId) {
      const key = "guo.id." + id;
      if (await hg.storage.get(key) !== sourceId) await hg.storage.set(key, sourceId);
    }
    const result = { id, title: text(drama.title) || text(drama.name) || sourceId };
    const description = text(drama.desc) || text(drama.intro);
    if (description) result.description = description;
    const poster = [drama.cover, drama.coverUrl, drama.cover_url, drama.image, drama.imageUrl,
      drama.image_url, drama.img, drama.pic, drama.picture, drama.poster, drama.thumb, drama.thumbnail]
      .map(value => text(value) || text(value?.url)).find(Boolean);
    if (poster) {
      try {
        const url = new URL(poster, manifest.baseUrl || undefined);
        if (/^https?:$/.test(url.protocol) && !url.username && !url.password) result.cover = url.href;
      } catch { /* An invalid optional poster must not hide the title. */ }
    }
    const count = Number(drama.totalEpisode || drama.episodeCount || drama.chapterCount || drama.total_episode);
    if (Number.isSafeInteger(count) && count > 0) result.episodeCount = count;
    if (Array.isArray(drama.tags)) result.tags = drama.tags.filter(t => typeof t === "string");
    if (text(drama.badge) || drama.vip) result.badge = text(drama.badge) || "VIP";
    const year = /^(\d{4})(?:\D|$)/.exec(text(drama.onlineDate));
    if (year) result.year = Number(year[1]);
    return result;
  }

  const all = "__guo_all", rankingPrefix = "__guo_rank/", reservedPrefix = "__guo_cat/";
  function categoryId(id) {
    if (!id) return all;
    return id.startsWith("__guo_") ? reservedPrefix + id : id;
  }
  function getCategories() {
    const raw = call("categories", false);
    const cats = Array.isArray(raw) ? raw : raw?.incomplete && raw.items == null ? [] : raw?.items;
    if (!Array.isArray(cats)) throw new hg.PluginError("UPSTREAM_CHANGED", "小果模組傳回無效分類");
    // Some modules use validCategory only for non-empty IDs and still expose
    // their entire catalogue through the empty category when no others exist.
    const showAll = !cats.length || typeof provider.validCategory !== "function" || call("validCategory", "");
    const result = showAll ? [{ id: all, label: "全部" }] : [];
    const seen = new Set([all]);
    for (const category of cats) {
      const id = categoryId(text(category.id));
      if (seen.has(id)) continue;
      seen.add(id);
      result.push({ id, label: text(category.name) || category.id });
    }
    if (caps.has("rankings")) {
      for (const board of manifest.rankings || []) {
        result.push({ id: rankingPrefix + board.id, label: board.name });
      }
    }
    return result;
  }
  // Preserve the unconsumed part of an upstream page when HGhub asks for fewer titles.
  async function page(params, fetchPage, ranked = false) {
    const match = params.cursor ? /^([1-9]\d{0,8}):(\d{1,6})$/.exec(params.cursor) : ["", "1", "0"];
    if (!match) throw new hg.PluginError("INVALID_ARGUMENT", "小果模組頁碼無效");
    const number = Number(match[1]), from = Number(match[2]);
    const data = fetchPage(number);
    if (!Array.isArray(data?.items)) throw new hg.PluginError("UPSTREAM_CHANGED", "小果模組傳回無效片單");
    if (data.warning) {
      if (!data.items.length) throw new hg.PluginError("UPSTREAM_ERROR", String(data.warning));
      hg.log.warn(String(data.warning));
    }
    const end = Math.min(data.items.length, from + Math.max(1, Math.min(100, params.limit || 100)));
    const items = [];
    for (const row of data.items.slice(from, end)) items.push(await item(ranked ? row.drama : row));
    return {items, next: end < data.items.length ? number + ":" + end : data.hasMore ? (number + 1) + ":0" : null};
  }
  function list(params) {
    const id = params.categoryId || all;
    if (id.startsWith(rankingPrefix)) return page(params, n => call("rankingPage", id.slice(rankingPrefix.length), n), true);
    const category = id === all ? "" : id.startsWith(reservedPrefix) ? id.slice(reservedPrefix.length) : id;
    return page(params, n => call("catalogPage", n, category));
  }

  let recentDetail;
  async function detail(id, fresh) {
    if (!fresh && recentDetail?.id === id && recentDetail.expires > Date.now()) return recentDetail;
    const sourceId = id.startsWith("~") ? await hg.storage.get("guo.id." + id) : id;
    if (!sourceId) throw new hg.PluginError("NOT_FOUND", "請重新搜尋呢套影片");
    const data = call("detail", sourceId);
    if (!data?.drama || !Array.isArray(data.chapters)) throw new hg.PluginError("UPSTREAM_CHANGED", "小果模組傳回無效分集資料");
    const ids = data.chapters.map(chapter => compactId(text(chapter.id)));
    recentDetail = {id, sourceId, data, ids, expires: Date.now() + 30000};
    return recentDetail;
  }
  function episodeNumber(chapter, index) {
    const number = Number(chapter.currentEpisode);
    return Number.isSafeInteger(number) && number > 0 ? number : index;
  }
  function episodes(detail, from, count) {
    return detail.data.chapters.slice(from, from + count).map((chapter, i) => {
      const index = from + i + 1;
      const label = text(chapter.title) || "第 " + (chapter.currentEpisode || index) + " 集";
      return {id: detail.ids[index - 1], index, episodeNumber: episodeNumber(chapter, index), label: chapter.vip ? label + " · VIP" : label};
    });
  }
  const media = {
    async getDetail({id}) {
      const d = await detail(id, true);
      const info = await item(d.data.drama);
      const batch = episodes(d, 0, 100);
      return {...info, id, episodeCount: d.ids.length, playlists: [{id: "main", episodes: batch,
        next: batch.length < d.ids.length ? String(batch.length) : null}]};
    },
    async listEpisodes({mediaId, playlistId, cursor, limit}) {
      if (playlistId !== "main" || !/^\d{1,8}$/.test(cursor || "")) throw new hg.PluginError("INVALID_ARGUMENT", "小果分集頁碼無效");
      const d = await detail(mediaId, false), start = Number(cursor);
      const batch = episodes(d, start, Math.max(1, Math.min(100, limit || 100)));
      return {items: batch, next: start + batch.length < d.ids.length ? String(start + batch.length) : null};
    },
    async resolvePlayback({mediaId, episodeId, reason, maxHeight}) {
      const d = await detail(mediaId, reason === "refresh");
      const i = d.ids.indexOf(episodeId);
      if (i < 0) throw new hg.PluginError("NOT_FOUND", "片源已更新，請重新揀集");
      const drama = d.data.drama;
      const resolved = call("resolveMedia", {
        dramaId: drama.id || host.dramaId(d.sourceId), dramaTitle: drama.title || drama.name || "",
        chapter: d.data.chapters[i], index: episodeNumber(d.data.chapters[i], i + 1), total: d.ids.length,
        releaseStatus: text(drama.releaseStatus), downloadQuality: maxHeight || 0, outPath: ""
      });
      const candidates = [resolved, ...(resolved?.variants || [])], streams = [];
      const seen = new Set();
      let expiresAt;
      for (const variant of candidates) {
        if (!variant?.url || seen.has(variant.url)) continue;
        if (variant.cencKey?.length) continue;
        const url = new URL(variant.url);
        const sameOrigin = resolved.url && url.origin === new URL(resolved.url).origin;
        const credentials = variant.credentials || (sameOrigin ? resolved.credentials : null) || {};
        const headers = {};
        for (const [name, value] of [["Referer", credentials.referer || variant.referer || (sameOrigin && resolved.referer)],
          ["Origin", credentials.origin], ["User-Agent", credentials.userAgent], ["Cookie", credentials.cookie]]) {
          if (text(value)) headers[name] = value;
        }
        const format = /^\s*#EXTM3U/.test(variant.playlist || "") || variant.hlsKey?.length || /\.(?:m3u8|hls)$/i.test(url.pathname) ? "hls" : "progressive";
        const stream = {url: url.href, format, headers};
        if (variant.hlsKey?.length) {
          const key = typeof variant.hlsKey === "string" ? hg.codec.base64Decode(variant.hlsKey) : Uint8Array.from(variant.hlsKey);
          if (key.length !== 16 || format !== "hls") throw new hg.PluginError("UNSUPPORTED", "小果片源提供的 HLS 金鑰或格式無效");
          stream.guoHlsKey = hg.codec.base64Encode(key);
        }
        if (Number.isSafeInteger(variant.quality) && variant.quality > 0) {
          stream.height = variant.quality;
          stream.label = variant.quality + "p";
        }
        if (Number.isSafeInteger(credentials.expiresMs) && credentials.expiresMs > 0) {
          expiresAt = Math.min(expiresAt ?? Infinity, credentials.expiresMs);
        }
        streams.push(stream);
        seen.add(variant.url);
      }
      if (!streams.length && candidates.some(v => v?.cencKey?.length)) {
        throw new hg.PluginError("UNSUPPORTED", "呢集需要 CENC 播放支援");
      }
      if (!streams.length) throw new hg.PluginError("UPSTREAM_ERROR", "小果模組未提供播放網址");
      const result = { streams };
      if (expiresAt) result.expiresAt = expiresAt;
      if (resolved.durationMs > 0) result.durationSec = resolved.durationMs / 1000;
      return result;
    }
  };

  const plugin = {catalog: {getCategories, list}, media};
  if (caps.has("search")) {
    plugin.search = {search: params => page(params, n => call("search", n, params.query))};
    if (caps.has("suggestions")) plugin.search.suggest = ({query}) => call("suggestions", query);
  }
  if (caps.has("mediaAuth")) {
    plugin.guoHlsKey = ({url, headers}) => {
      const referer = headers.referer || manifest.baseUrl || "";
      for (let attempt = 0; attempt < 2; attempt++) {
        const auth = call("mediaAuthorization", url, referer);
        if (!text(auth?.header) || !text(auth.value)) throw new hg.PluginError("UPSTREAM_CHANGED", "片源未提供媒體認證");
        // Never send a key credential on to another path or origin on redirect.
        const response = hg.guo.request({url, headers:{...headers, [auth.header]:auth.value},
          credentials:"include", responseType:"bytes", redirect:"manual", maxBytes:4096, retry:0});
        if (response.ok) return response.data;
        if ((response.status === 401 || response.status === 403) && attempt === 0) {
          call("rejectMediaAuthorization", url, auth.value);
        } else {
          throw new hg.PluginError("UPSTREAM_ERROR", "片源金鑰回傳 HTTP " + response.status);
        }
      }
    };
  }
  if (caps.has("account")) {
    const profile = state => state?.loggedIn ? {id: text(state.name) || "account", name: text(state.name) || manifest.name} : null;
    plugin.auth = {
      getProfile() { return profile(call("account", "", {})); },
      getMethods() {
        const state = call("account", "", {});
        const fields = (state.fields || [
          {key:"identifier", label:"帳戶", type:"text"}, {key:"password", label:"密碼", type:"password"}
        ]).map(f => ({key:f.key, label:f.label || f.key, type:f.type === "password" ? "password" : "text", required:f.required !== false}));
        return {methods:[{id:"login", label:"登入", form:{fields, description:text(state.hint), submitLabel:"繼續"}}],
          ...(state.registerUrl ? {registerUrl:state.registerUrl} : {})};
      },
      submit({methodId, values}) {
        if (methodId !== "login") throw new hg.PluginError("INVALID_ARGUMENT", "未知登入方式");
        const state = call("account", "", {});
        const input = {...values};
        if (state.captcha === "slider" && !input.track) {
          const {id, ...challenge} = call("account", "captcha", {scene:"login"});
          return {status:"next", form:{fields:[
            {key:"captchaId", type:"hidden", value:id},
            {key:"track", type:"slider", label:"拖動拼圖完成驗證", required:true, challenge}
          ], submitLabel:"登入"}};
        }
        if (state.captcha === "slider") {
          try { input.track = JSON.parse(input.track); }
          catch { throw new hg.PluginError("INVALID_ARGUMENT", "請重新完成滑塊驗證"); }
        }
        const user = profile(call("account", "login", input));
        if (!user) throw new hg.PluginError("AUTH_INVALID", "片源未確認登入");
        recentDetail = null;
        return {status:"ok", user};
      },
      logout() { call("account", "logout", {}); recentDetail = null; }
    };
  }
  return plugin;
}
