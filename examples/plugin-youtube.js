export const meta = {
  id: "hghub.youtube", name: "YouTube", version: "1.0.0", protocol: 1,
  description: "搜尋 YouTube 公開影片，使用官方播放器播放。",
  settings: [
    {key:"apiKey", type:"password", label:"YouTube Data API 金鑰"},
    {key:"channel", type:"text", label:"限定頻道 ID（選填）", placeholder:"UC…"},
  ],
};

export default hg => {
  async function api(resource, query, ctx) {
    const key = hg.settings.get("apiKey");
    if (!key) throw new hg.PluginError("INVALID_ARGUMENT", "請在 YouTube 插件設定填入 Data API 金鑰。");
    const res = await hg.http.fetch({
      url: "https://www.googleapis.com/youtube/v3/" + resource, query,
      headers: {"X-Goog-Api-Key":key}, credentials:"omit", redirect:"manual",
      responseType:"json", signal:ctx.signal,
    });
    if (!res.ok) throw new hg.PluginError("UPSTREAM_ERROR", "YouTube 請求失敗（HTTP " + res.status + "），請檢查金鑰及配額。");
    if (!Array.isArray(res.data.items)) throw new hg.PluginError("UPSTREAM_CHANGED", "YouTube 回應缺少影片列表。");
    return res.data;
  }
  const sorts = [{id:"date",label:"最新發佈"},{id:"relevance",label:"相關程度"},{id:"viewCount",label:"觀看次數"}];
  const firstYear = new Date().getUTCFullYear();
  const years = {id:"year",label:"發佈年份",options:Array.from({length:firstYear-2004},(_,i)=>({id:String(firstYear-i),label:String(firstYear-i)}))};
  function card(id, s) {
    const result = {id,title:s.title,type:"other",description:(s.description || "").slice(0,2000)};
    const cover = s.thumbnails?.medium?.url || s.thumbnails?.default?.url;
    if (cover) result.cover = cover;
    if (s.channelId && s.channelTitle) result.author = {id:s.channelId,name:s.channelTitle};
    const published = Date.parse(s.publishedAt);
    if (Number.isFinite(published)) {result.publishedAt=published;result.year=new Date(published).getUTCFullYear();}
    return result;
  }
  async function list(args, ctx) {
    const year = Number(args.filters?.year?.[0]);
    const query = {part:"snippet",type:"video",videoEmbeddable:"true",videoSyndicated:"true",
      order:args.sort || args.filters?.order?.[0] || (args.query ? "relevance" : "date"),
      maxResults:Math.min(50, args.limit || 20)};
    if (args.query) query.q=args.query;
    if (args.cursor) query.pageToken=args.cursor;
    const channel = hg.settings.get("channel");
    if (channel) query.channelId=channel.trim();
    if (year >= 2005 && year <= firstYear) {
      query.publishedAfter=year+"-01-01T00:00:00Z";
      query.publishedBefore=year+"-12-31T23:59:59Z";
    }
    const page = await api("search",query,ctx);
    return {items:page.items.filter(r=>r.id?.videoId && r.snippet?.title).map(r=>card(r.id.videoId,r.snippet)),next:page.nextPageToken || null};
  }
  return {
    catalog:{getCategories:()=>[{id:"videos",label:"YouTube",sorts,filters:[years]}],list},
    search:{getFilters:()=>[years,{id:"order",label:"排序",options:sorts}],search:list},
    media:{
      async getDetail({id},ctx) {
        const result=await api("videos",{part:"snippet",id},ctx);
        const row=result.items[0];
        if (!row) throw new hg.PluginError("NOT_FOUND","影片已移除或不公開。");
        return {...card(id,row.snippet),playlists:[{id:"main",episodes:[{id,index:1,label:"播放影片"}]}]};
      },
      resolvePlayback({episodeId}) {
        if (!/^[A-Za-z0-9_-]{11}$/.test(episodeId)) throw new hg.PluginError("INVALID_ARGUMENT","YouTube 影片 ID 無效。");
        return {streams:[{kind:"external",url:"https://www.youtube.com/watch?v="+episodeId,external:{app:"YouTube"}}]};
      },
    },
  };
};
