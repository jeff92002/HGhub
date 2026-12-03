// HGhub supplies meta and entryUrl when it installs this bundled HPP source.
export default function (hg) {
  function href(value, base) {
    if (typeof value !== "string" || !value.trim() || value.trim().startsWith("#")) return null;
    try {
      const url = new URL(value, base);
      if (url.protocol !== "https:" || url.username || url.password) return null;
      if (url.hash) url.hash = "";
      return url;
    } catch {
      return null;
    }
  }

  function format(url, mime = "") {
    const type = mime.split(";")[0].trim().toLowerCase();
    if (/\.m3u8$/i.test(url.pathname) || ["application/vnd.apple.mpegurl", "application/x-mpegurl"].includes(type)) return "hls";
    if (/\.(mp4|m4v|webm)$/i.test(url.pathname) || ["video/mp4", "video/webm"].includes(type)) return "progressive";
    return null;
  }

  const key = value => hg.codec.hexEncode(hg.crypto.digest("sha256", value));
  const filename = url => url.pathname.split("/").filter(Boolean).pop() || url.hostname;
  const missing = pageKind => new hg.PluginError("UNSUPPORTED", "此頁未提供可直接播放的影片。請試公開影片頁、MP4 或 M3U8 網址。", {details:{pageKind}});

  async function readPage(url, ctx, fresh) {
    const response = await hg.http.fetch({
      url, signal: ctx.signal, credentials: "omit", responseType: "text",
      ...(fresh ? {} : {cache: {ttlSec: 30}})
    });
    if (!response.ok) throw new hg.PluginError("UPSTREAM_ERROR", "網站讀取失敗（HTTP " + response.status + "）。");
    const doc = hg.html.parse(response.data);
    const base = href(doc.first("base[href]")?.attr("href"), response.url)?.href || response.url;
    const origin = new URL(response.url).origin;
    const title = doc.first('meta[property="og:title"]')?.attr("content") || doc.first("title")?.text() || new URL(response.url).hostname;
    const entries = new Map();
    const episodes = [];

    function streamsFor(nodes) {
      const streams = new Map();
      for (const node of nodes) {
        const url = href(node.attr("src") || node.attr("content"), base);
        if (!url) continue;
        const mime = node.attr("type") || (node.tag === "meta" && doc.first('meta[property="og:video:type"]')?.attr("content")) || "";
        const kind = format(url, mime) || (!mime && node.tag !== "meta" ? "progressive" : null);
        if (kind) streams.set(url.href, {url: url.href, format: kind});
      }
      return Array.from(streams.values());
    }

    function addEpisode(streams, label, identity) {
      if (!streams.length) return;
      const id = key(identity || streams[0].url);
      if (!episodes.some(ep => ep.id === id)) episodes.push({id, label: label || "影片 " + (episodes.length + 1), streams});
    }

    for (const video of doc.select("video")) {
      addEpisode(streamsFor([video, ...video.select("source[src]")]), video.attr("title") || video.attr("aria-label"), video.attr("id") || "video-" + episodes.length);
    }
    if (!episodes.length) {
      addEpisode(streamsFor(doc.select('meta[property="og:video"], meta[property="og:video:url"], meta[property="og:video:secure_url"]')), title);
    }
    if (!episodes.length) {
      // JSON-LD is data. Never run the scripts supplied by a website.
      for (const script of doc.select('script[type="application/ld+json"]')) {
        let data;
        try { data = JSON.parse(script.text()); } catch { continue; }
        const pending = Array.isArray(data) ? data.slice(0, 256) : [data];
        for (let i = 0; i < pending.length; i++) {
          const node = pending[i];
          if (!node || typeof node !== "object") continue;
          if ([node["@type"]].flat().some(type => type === "VideoObject" || type === "https://schema.org/VideoObject")) {
            const url = href(node.contentUrl, base);
            const kind = url && format(url, typeof node.encodingFormat === "string" ? node.encodingFormat : "");
            if (kind) addEpisode([{url:url.href, format:kind}], typeof node.name === "string" ? node.name : title);
          }
          for (const child of Object.values(node)) {
            if (child && typeof child === "object" && pending.length < 256) {
              if (Array.isArray(child)) pending.push(...child.slice(0, 256 - pending.length));
              else pending.push(child);
            }
          }
        }
      }
    }
    for (const a of doc.select("a[href]")) {
      const url = href(a.attr("href"), base);
      if (!url || url.href === response.url || entries.has(url.href)) continue;
      const direct = format(url);
      const watchPage = url.origin === origin && /\/(watch|videos?|episodes?)\/[^/]|\/watch\?/.test(url.pathname + url.search);
      if (direct || watchPage) entries.set(url.href, {url, title:a.text().trim() || a.attr("title") || filename(url)});
    }
    // Recognise ordinary article cards and explicit permalinks without crawling navigation.
    for (const a of doc.select('article a[href], a[rel~="bookmark"][href], a[itemprop="url"][href]')) {
      const url = href(a.attr("href"), base);
      const name = a.attr("title") || a.text().trim() || a.first("img")?.attr("alt");
      if (url && name && url.origin === origin && url.href !== response.url && !entries.has(url.href)) {
        entries.set(url.href, {url, title:name});
      }
    }
    const pageKind = episodes.length ? "media" : doc.first("iframe[src]") ? "embed" : doc.first("script") ? "script" : "html";
    return {title, episodes, entries, pageKind};
  }

  async function directory(ctx, fresh) {
    const url = new URL(entryUrl);
    const root = {id:"start", title:filename(url), url:entryUrl};
    if (format(url)) return [root];
    const page = await readPage(entryUrl, ctx, fresh);
    const items = page.episodes.length ? [{...root, title:page.title.trim().slice(0, 200) || root.title, episodes:page.episodes}] : [];
    for (const item of page.entries.values()) {
      items.push({id:key(item.url.href), title:item.title, url:item.url.href});
    }
    if (!items.length) throw missing(page.pageKind);
    return items;
  }

  async function list({query, cursor, limit}, ctx) {
    let items = await directory(ctx, false);
    if (query) items = items.filter(item => item.title.toLowerCase().includes(query.toLowerCase()));
    const from = Number(cursor || 0), size = limit || 40;
    return {items:items.slice(from, from + size).map(({id,title}) => ({id,title:title.slice(0, 200)})), next:from + size < items.length ? String(from + size) : null};
  }

  async function lookup(id, ctx, fresh) {
    const entry = (await directory(ctx, fresh)).find(item => item.id === id);
    if (!entry) throw new hg.PluginError("NOT_FOUND", "網站已移除這套影片。");
    const url = new URL(entry.url);
    const kind = format(url);
    if (kind) return {...entry, episodes:[{id:"main", label:entry.title, streams:[{url:url.href,format:kind}]}]};
    if (entry.episodes) return entry;
    const page = await readPage(entry.url, ctx, fresh);
    if (!page.episodes.length) {
      for (const item of page.entries.values()) {
        const kind = format(item.url);
        if (kind) page.episodes.push({id:key(item.url.href),label:item.title,streams:[{url:item.url.href,format:kind}]});
      }
    }
    if (!page.episodes.length) throw missing(page.pageKind);
    return {...entry, title:page.title, episodes:page.episodes};
  }

  return {
    catalog:{getCategories(){return [{id:"videos",label:"網站影片"}];}, list},
    search:{search:list},
    media:{
      async getDetail({id}, ctx) {
        const item = await lookup(id, ctx, false);
        const episodes = item.episodes.map(({id,label}, i) => ({id,label:label.slice(0, 200),index:i + 1}));
        return {id,title:item.title.slice(0, 200),episodeCount:episodes.length,playlists:[{id:"main",episodes}]};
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
