// HGhub supplies entryUrl when it installs this bundled HPP source.
export default function (hg) {
  const key = value => hg.codec.hexEncode(hg.crypto.digest("sha256", value));
  const entryId = item => item.id ??= key(item.url);
  const filename = url => url.pathname.split("/").filter(Boolean).pop() || url.hostname;
  function label(value, fallback) {
    const text = value?.trim() || fallback;
    return text.length <= 200 ? text : [...text.slice(0, 400)].slice(0, 200).join("");
  }
  const missing = pageKind => new hg.PluginError("UNSUPPORTED", "此頁未提供可直接播放的影片。請試公開影片頁、MP4 或 M3U8 網址。", {details:{pageKind}});
  function href(value, base) {
    if (typeof value !== "string" || !value.trim() || value.trim().startsWith("#")) return null;
    try {
      const url = new URL(value, base);
      if (url.protocol !== "https:" || url.username || url.password) return null;
      if (url.hash) url.hash = "";
      return url;
    } catch { return null; }
  }
  function format(url, mime = "") {
    const type = mime.split(";")[0].trim().toLowerCase();
    if (/\.m3u8$/i.test(url.pathname) || ["application/vnd.apple.mpegurl", "application/x-mpegurl"].includes(type)) return "hls";
    if (/\.(mp4|m4v|webm)$/i.test(url.pathname) || ["video/mp4", "video/webm"].includes(type)) return "progressive";
    return null;
  }
  function parse(body, finalUrl, isRoot) {
    const doc = hg.html.parse(body), location = new URL(finalUrl);
    const base = href(doc.first("base[href]")?.attr("href"), finalUrl)?.href || finalUrl;
    const title = label(doc.first('meta[property="og:title"]')?.attr("content") || doc.first("title")?.text(), location.hostname);
    const episodes = new Map(), links = new Map();
    let cacheWeight = body.length;
    function addEpisode(streams, name, identity) {
      if (!streams.length) return;
      const id = key(identity || streams[0].url);
      if (episodes.has(id)) return;
      const text = label(name, "影片 " + (episodes.size + 1));
      episodes.set(id, {id, label:text, streams});
      cacheWeight += 128 + text.length;
      for (const stream of streams) cacheWeight += 64 + stream.url.length;
    }
    function streamsFor(nodes, attribute, fallbackType) {
      const unique = new Map();
      for (const node of nodes) {
        const url = href(node.attr(attribute), base);
        if (!url) continue;
        const mime = node.attr("type") || fallbackType || "";
        const kind = format(url, mime) || (!mime && attribute === "src" ? "progressive" : null);
        if (kind) unique.set(url.href, {url:url.href, format:kind});
      }
      return [...unique.values()];
    }
    for (const video of doc.select("video")) {
      addEpisode(streamsFor([video, ...video.select("source[src]")], "src"), video.attr("title") || video.attr("aria-label"), video.attr("id") || "video-" + episodes.size);
    }
    if (!episodes.size) {
      const tags = doc.select('meta[property="og:video"], meta[property="og:video:url"], meta[property="og:video:secure_url"]');
      if (tags.length) addEpisode(streamsFor(tags, "content", doc.first('meta[property="og:video:type"]')?.attr("content")), title);
    }
    if (!episodes.size) for (const script of doc.select('script[type="application/ld+json"]')) {
      let data;
      try { data = JSON.parse(script.text()); } catch { continue; }
      const pending = Array.isArray(data) ? data.slice(0, 256) : [data];
      for (const node of pending) {
        if (!node || typeof node !== "object") continue;
        if ([node["@type"]].flat().some(t => t === "VideoObject" || t === "https://schema.org/VideoObject")) {
          const url = href(node.contentUrl, base);
          const kind = url && format(url, typeof node.encodingFormat === "string" ? node.encodingFormat : "");
          if (kind) addEpisode([{url:url.href,format:kind}], typeof node.name === "string" ? node.name : title);
        }
        for (const child of Object.values(node)) {
          if (child && typeof child === "object" && pending.length < 256) {
            if (Array.isArray(child)) pending.push(...child.slice(0, 256 - pending.length));
            else pending.push(child);
          }
        }
      }
    }
    const accepted = new Set();
    function addLinks(nodes, articles) {
      for (const a of nodes) {
        const value = a.attr("href");
        if (accepted.has(value)) continue;
        const url = href(value, base);
        if (!url || url.href === finalUrl || links.has(url.href)) continue;
        const kind = format(url);
        if (!kind && (url.origin !== location.origin || (!articles && !/\/(watch|videos?|episodes?)\/[^/]|\/watch\?/.test(url.pathname + url.search)))) continue;
        const name = articles ? a.attr("title") || a.text().trim() || a.first("img")?.attr("alt") : a.text().trim() || a.attr("title");
        if (articles && !name) continue;
        accepted.add(value);
        const title = name || filename(url);
        links.set(url.href, {url:url.href,kind,title});
        cacheWeight += 128 + url.href.length + title.length;
      }
    }
    addLinks(doc.select("a[href]"), false);
    addLinks(doc.select('article a[href], a[rel~="bookmark"][href], a[itemprop="url"][href]'), true);
    const items = [...links.values()], parts = [...episodes.values()];
    if (isRoot && parts.length) items.unshift({id:"start",title,episodes:parts});
    const pageKind = parts.length ? "media" : doc.first("iframe[src]") ? "embed" : doc.first("script") ? "script" : "html";
    return {title, items, episodes:parts, pageKind, cacheWeight};
  }

  // Reuse parsed data only after the host has rechecked policy and returned a cache hit.
  // Keep just the directory and the last detail page. No native HTML handles survive a call.
  const memo = [];
  async function readPage(url, ctx, fresh) {
    const response = await hg.http.fetch({url, signal:ctx.signal, credentials:"omit", responseType:"text", ...(fresh ? {} : {cache:{ttlSec:30}})});
    if (!response.ok) throw new hg.PluginError("UPSTREAM_ERROR", "網站讀取失敗（HTTP " + response.status + "）。");
    const slot = url === entryUrl ? 0 : 1, previous = memo[slot];
    if (response.fromCache && previous?.url === response.url && previous.body === response.data) return previous.page;
    const page = parse(response.data, response.url, slot === 0);
    memo[slot] = response.fromCache && page.cacheWeight <= 262144
      ? {url:response.url, body:response.data, page} : null;
    return page;
  }
  const url = new URL(entryUrl), direct = format(url);
  async function directory(ctx, fresh) {
    if (direct) return [{id:"start", url:entryUrl, title:label(filename(url),url.hostname), kind:direct}];
    const page = await readPage(entryUrl, ctx, fresh);
    if (!page.items.length) throw missing(page.pageKind);
    return page.items;
  }
  async function list({query, cursor, limit}, ctx) {
    let items = await directory(ctx, false);
    if (query) { const term = query.toLowerCase(); items = items.filter(item => item.title.toLowerCase().includes(term)); }
    const from = Number(cursor || 0);
    const size = Number.isInteger(limit) ? Math.max(1, Math.min(100, limit)) : 40;
    const end = from + size;
    if (!Number.isSafeInteger(from) || from < 0) throw new hg.PluginError("INVALID_ARGUMENT", "片單頁碼無效。");
    return {items:items.slice(from,end).map(item => ({id:entryId(item),title:label(item.title,"影片")})), next:end < items.length ? String(end) : null};
  }
  const directEpisode = (item, id) => ({id, label:label(item.title,"影片"), streams:[{url:item.url,format:item.kind}]});
  async function lookup(id, ctx, fresh) {
    const item = (await directory(ctx, fresh)).find(entry => entryId(entry) === id);
    if (!item) throw new hg.PluginError("NOT_FOUND", "網站已移除這套影片。");
    if (item.kind) return {title:item.title, episodes:[directEpisode(item,"main")]};
    if (item.episodes) return item;
    const page = await readPage(item.url, ctx, fresh);
    const episodes = page.episodes.length ? page.episodes : page.items.filter(entry => entry.kind).map(entry => directEpisode(entry,entryId(entry)));
    if (!episodes.length) throw missing(page.pageKind);
    return {title:page.title, episodes};
  }
  return {
    catalog:{getCategories(){return [{id:"videos",label:"網站影片"}];}, list}, search:{search:list},
    media:{
      async getDetail({id}, ctx) {
        const item = await lookup(id, ctx, false);
        const episodes = item.episodes.map(({id,label}, i) => ({id,label,index:i + 1}));
        return {id,title:label(item.title,"影片"),episodeCount:episodes.length,playlists:[{id:"main",episodes}]};
      },
      async resolvePlayback({mediaId,episodeId,reason}, ctx) {
        const item = await lookup(mediaId, ctx, reason === "refresh");
        const episode = item.episodes.find(ep => ep.id === episodeId);
        if (!episode) throw new hg.PluginError("NOT_FOUND","網站已移除這段影片。");
        return {streams:episode.streams};
      }
    }
  };
}
