import assert from "node:assert/strict";

export async function testLibraryScale({page, dispatch, base, report}) {
  const id = "fixture.library-scale";
  const invoke = async (action, params) => {
    const r = await dispatch({action, params});
    assert(r.ok, JSON.stringify(r)); return r.value;
  };
  await page.getByRole("button",{name:"匯入其他片源"}).click();
  await page.getByRole("textbox",{name:"插件或列表地址",exact:true}).waitFor();
  await page.getByRole("button",{name:"返回",exact:true}).click();
  if ((await invoke("distribution.builtins", {})).some(s=>s.id==="guo.hongguo")) {
    await page.getByRole("button",{name:"啟用內置紅果"}).click();
    await page.getByRole("button",{name:"選擇片源",exact:true}).waitFor();
    assert((await invoke("list", {})).find(s=>s.meta.id==="guo.hongguo")?.enabled);
    await invoke("enable",{id:"guo.hongguo",enabled:false});
  }
  const code = `export const meta={id:"${id}",name:"片庫驗收",version:"1.0.0",protocol:1,allowInsecureHttp:true,defaultHeaders:{"X-Fixture-Token":"local-fixture"}};
    export default()=>({catalog:{getCategories(){return [{id:"all",label:"影片"}]},list(){return {items:[{id:"item-0",title:"作品 0"}]}}},
    media:{getDetail({id}){return {id,title:"作品 0",playlists:[{id:"main",episodes:[{id:"e8",index:8,label:"第 8 集"}]}]}},
    resolvePlayback(){return {streams:[{url:${JSON.stringify(base)}+"/clip.mp4",format:"progressive"}]}}}})`;
  await invoke("import", {code});
  for (let i=0; i<100; i++) {
    await invoke("library.put", {pluginId:id, item:{id:"item-"+i,title:"作品 "+i,cover:base+"/cover.svg?i="+i}, favorite:true,tracking:i===0});
  }
  await invoke("library.progress.set",{pluginId:id,mediaId:"item-0",playlistId:"main",episodeId:"e8",positionSec:2,episodeLabel:"第 8 集"});
  await page.evaluate(()=>{ localStorage.setItem("hpp.startPage",JSON.stringify("category")); localStorage.setItem("hpp.preferences",JSON.stringify({homeAutoPlay:false})); });
  const calls=[];
  page.on("request", r=>{if(r.url().endsWith("/__hpp_test_ipc")) calls.push(r.postDataJSON());});
  await page.reload();
  await page.locator(".hg-film-row").first().waitFor();
  report.categoryReadyMs = Math.round(await page.evaluate(()=>performance.now()));
  const rail = page.getByRole("navigation",{name:"主導航"});
  await rail.getByRole("button",{name:"我的片庫",exact:true}).click();
  const imgs=page.locator(".hpp-local-library .hpp-library-cover img");
  await imgs.nth(99).waitFor({state:"attached"});
  await imgs.evaluateAll(nodes=>nodes.forEach(img=>img.loading="eager"));
  await page.waitForFunction(()=>[...document.querySelectorAll(".hpp-local-library img")].filter(i=>i.complete && i.naturalWidth>0).length===100);
  const sessions=calls.filter(c=>c.action==="assets.prepare" && c.params.assets.length===100);
  assert.equal(sessions.length,1,"100 covers and the duplicate tracking card share one preparation");
  calls.length=0;
  await rail.getByRole("button",{name:"首頁",exact:true}).click();
  const home = page.locator(".cinema-home");
  await home.getByRole("heading",{name:"作品 0"}).waitFor();
  await home.locator(".cinema-backdrop img").waitFor();
  assert.equal(await home.locator(".cinema-tile").count(),8);
  assert(!calls.some(c=>c.action==="media.prepare" || c.params?.method==="catalog.list"), "manual home never starts the queue");
  await home.getByRole("button",{name:"選集",exact:true}).click();
  const dialog=page.getByRole("dialog",{name:"作品詳情"});
  await dialog.getByRole("button",{name:"第 8 集",exact:true}).waitFor();
  assert.equal(await page.locator("video").count(),0);
  await dialog.getByRole("button",{name:"關閉詳情"}).click();
  await home.getByRole("button",{name:/續播.*第 8 集/}).click();
  await page.waitForFunction(()=>document.querySelector(".hg-watching video")?.currentTime>=2);
  await page.getByRole("button",{name:"返回",exact:true}).click();
  await home.getByRole("heading",{name:"作品 0"}).waitFor();
  await rail.getByRole("button",{name:"我的片庫",exact:true}).click();
  await imgs.nth(99).waitFor({state:"attached"});
  report.passed.push("Manual home: local posters, episode selection without autoplay, direct resume and return.");
  calls.length=0;
  const started=performance.now();
  await rail.getByRole("button",{name:"繼續觀看 · 作品 0",exact:true}).click();
  await page.waitForFunction(()=>document.querySelector(".hg-watching video")?.currentTime>=2);
  await page.locator(".hg-watching video").evaluate(v=>new Promise(resolve=>v.requestVideoFrameCallback(resolve)));
  report.resumeFirstFrameMs=Math.round(performance.now()-started);
  const saved=page.waitForResponse(r=>r.url().endsWith("/__hpp_test_ipc") && r.request().postDataJSON().action==="library.progress.set");
  await page.locator(".hg-watching video").evaluate(v=>v.pause());
  await saved;
  const row=await invoke("library.get",{pluginId:id,mediaId:"item-0"});
  assert(row.lastProgress.positionSec>=2);
  assert.equal(calls.filter(c=>c.action==="library.list").length,0);
  report.passed.push("100 distinct library covers loaded in one asset session, one-click resume at the saved episode/position, pause checkpoint with no full-library read.");
}
