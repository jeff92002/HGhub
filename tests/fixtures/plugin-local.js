// Synthetic fixture. The integration runner substitutes its loopback server URL.
export const meta = {
  id:"fixture.local",name:"本地虛構影院",version:"1.0.0",protocol:1,allowInsecureHttp:true,
  description:"僅含本地生成的測試畫面，用於驗證 HGhub 插件協議。",
  defaultHeaders:{"X-Fixture-Token":"local-fixture"},
  settings:[{key:"label",type:"text",label:"展示名稱",default:"本地虛構影院"}]
};
export default function(hg) {
  const base="__FIXTURE_BASE__";
  return {
    endpoints:{list(){return [{id:"local",label:"本機測試線路",url:base}];}},
    home:{getSections(){return {items:[{id:"recommended",title:"虛構推薦",layout:"row",items:[{id:"one",title:"合成影像 · HGhub",type:"short",year:2026,cover:base+"/cover.svg"}],more:true}],next:null};},listSection(){return {items:[{id:"one",title:"合成影像 · HGhub",type:"short"}],next:null};}},
    catalog:{getCategories(){return [{id:"shorts",label:"虛構短劇",filters:[{id:"year",label:"年份",options:[{id:"2026",label:"2026"}]}],sorts:[{id:"latest",label:"最新"}]}];},list({filters,sort}){return {items:[{id:"one",title:filters?.year?.[0]?"篩選後的虛構短劇":"分類中的虛構短劇",badge:sort==="latest"?"最新":undefined}],next:null};}},
    feed:{async list(){return (await hg.http.fetch({url:base+"/search",headers:{"X-Fixture-Token":"local-fixture"},responseType:"json"})).data;}},
    search:{async search({query}){if(query==="fail")throw new hg.PluginError("UPSTREAM_ERROR","虛構源暫時不可用");return (await hg.http.fetch({url:base+"/search",query:{query},headers:{"X-Fixture-Token":"local-fixture"},responseType:"json"})).data;}},
    media:{
      getDetail({id}){return {id,title:hg.settings.get("label"),description:"使用真實 QuickJS 運行時、HTTP 與媒體代理播放的本地合成畫面。",playlists:[{id:"main",label:"正片",episodes:[{id:"progressive",index:1,season:1,episodeNumber:1,label:"普通影片"},{id:"hls",index:2,season:1,episodeNumber:2,label:"HLS 清單"},{id:"page",index:3,season:1,episodeNumber:3,label:"解析器播放"},{id:"unsupported",index:4,season:1,episodeNumber:4,label:"備用流測試"}]}]};},
      async resolvePlayback({episodeId,serverId,reason}){
        if(serverId&&!["source-main","source-backup"].includes(serverId))throw new Error("解析器線路誤傳給源");
        await hg.storage.set("lastPlayback",{episodeId,serverId,reason});
        if(episodeId==="unsupported")return {streams:[{url:base+"/unsupported.mpd",format:"dash",label:"不可用格式"},{url:base+"/clip.mp4",format:"progressive",label:"可用備用流"}]};
        if(episodeId==="page")return {streams:[{kind:"page",url:base+"/watch/one",serverId:serverId||"source-main"}],servers:[{id:"source-main",label:"源主線"},{id:"source-backup",label:"源備用"}]};
        const url=base+(episodeId==="hls"?"/hls/list.m3u8":"/clip.mp4"),format=episodeId==="hls"?"hls":"progressive";
        return {servers:[{id:"source-main",label:"源主線"},{id:"source-backup",label:"源備用"}],streams:[
          {url,format,serverId:serverId||"source-main",label:"720p",height:720,codec:"h264"},
          {url,format,serverId:serverId||"source-main",label:"1080p",height:1080,codec:"h264"}
        ]};
      }
    }
  };
}
