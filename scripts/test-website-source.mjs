import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { importTab, selectCategorySource } from "./frontend-navigation.mjs";

export async function testWebsiteSource({ page, distributionFiles: files, distributionBase: base, distributionRequests, clip, dispatch, report }) {
  files.set("/site", '<article><a rel="bookmark" href="/episode">測試影片</a></article><a href="/video/unavailable">無法讀取</a><a href="/bad.mp4">損壞檔案</a>' + `<a href="/long.mp4">${"a".repeat(199)}😀尾字</a>`);
  files.set("/episode", '<title>測試影片</title><video title="第一集"><source src="/movie.mp4" type="video/mp4"></video><video title="第二集" src="/another.webm"></video>');
  files.set("/movie.mp4", clip);
  files.set("/bad.mp4", "not a video");
  files.set("/dynamic", '<iframe src="/embed"></iframe>');
  files.set("/metadata", '<script type="application/ld+json">{"@graph":[{"@type":"VideoObject","name":"結構化影片","contentUrl":"/movie.mp4"}]}</script>');
  const nav = page.getByRole("navigation", {name:"主導航"});
  const open = async () => { await nav.getByRole("button", {name:"插件中心", exact:true}).click(); await importTab(page); };
  const submit = async (url, name = "") => {
    await page.getByLabel("網站或影片網址").fill(url);
    await page.getByLabel("片源名稱（選填）").fill(name);
    await page.getByRole("checkbox", {name:"僅安裝，暫不啓用"}).uncheck();
    await page.getByRole("button", {name:"建立網站片源"}).click();
  };
  const modal = page.getByRole("dialog", {name:"網站片源出錯"});
  const close = () => modal.getByRole("button", {name:"關閉",exact:true}).click();
  const success = async () => {
    await page.getByText(/已可在「分類」選擇/).or(modal).first().waitFor();
    if (await modal.isVisible()) assert.fail(await modal.getByLabel("錯誤報告").inputValue());
  };
  const call = async (path, method, args) => {
    const id = "website." + createHash("sha256").update(base + path).digest("hex").slice(0, 32);
    const r = await dispatch({action:"call",params:{id, method, args, requestId:crypto.randomUUID()}});
    assert.ok(r.ok, JSON.stringify(r)); return r.value;
  };
  await open();
  await submit("http://example.org/");
  assert.match(await modal.getByLabel("錯誤報告").inputValue(), /INVALID_URL/);
  await close();
  // Simulate a saved v0.0.23 website source, including its stable library identity.
  const generated = await page.evaluate(async url => {
    const { makeWebsiteSource } = await import("/src/plugins/websiteSource.ts");
    return makeWebsiteSource(url, "測試網站");
  }, base + "/site");
  const code = generated.code.replace('"version":"1.1.0"', '"version":"1.0.0"');
  const old = await dispatch({action:"import",params:{code, installOnly:true}});
  assert.equal(old.value.meta.version,"1.0.0");
  const mediaId = createHash("sha256").update(base + "/episode").digest("hex");
  const saved = await dispatch({action:"library.put", params:{pluginId:generated.id,item:{id:mediaId,title:"測試影片"},favorite:true}});
  assert.ok(saved.ok, JSON.stringify(saved));
  await page.reload(); await open();
  await submit(base + "/site", "保留原名");
  const upgrade = page.getByRole("button", {name:"用新版內置範本取代「測試網站」"});
  await upgrade.click();
  await upgrade.waitFor({state:"detached"});
  await page.waitForFunction(() => !document.querySelector(".website-source-form button")?.disabled);
  const after = (await dispatch({action:"list",params:{}})).value.find(p => p.meta.id === generated.id);
  assert.equal(after.meta.version,"1.1.0");
  assert.equal(after.enabled,false);
  assert.equal(after.meta.name,"測試網站");
  assert.equal((await dispatch({action:"library.get",params:{pluginId:generated.id,mediaId}})).value.favorite,true);
  assert.equal((await dispatch({action:"import.revise",params:{code, revision:old.value.revision}})).ok,false);
  await dispatch({action:"enable",params:{id:generated.id,enabled:true}});
  await page.reload(); await open();
  await submit(base + "/site", "測試網站");
  await success();
  await submit(base + "/site#again", "重複");
  await success();
  const installed = await dispatch({action:"list", params:{}});
  assert.equal(installed.value.filter(p => p.meta.id.startsWith("website.")).length, 1);
  const items = await call("/site","search.search",{query:"測試",limit:5});
  assert.equal(items.items.length,1);
  assert.equal(items.items[0].id, createHash("sha256").update(base + "/episode").digest("hex"));
  const longTitle = await call("/site","search.search",{query:"尾字",limit:1});
  assert.equal(longTitle.items[0].title, "a".repeat(199) + "😀");
  const detail = await call("/site","media.getDetail",{id:items.items[0].id});
  assert.deepEqual(detail.playlists[0].episodes.map(e => e.label),["第一集","第二集"]);
  await selectCategorySource(page, "測試網站");
  await page.locator(".hg-film-row").filter({hasText:"測試影片"}).dblclick();
  await page.getByRole("dialog", {name:"作品詳情"}).getByRole("button", {name:"第一集", exact:true}).click();
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.3);
  await page.reload();
  await selectCategorySource(page, "測試網站");
  await page.locator(".hg-film-row").filter({hasText:"無法讀取"}).dblclick();
  assert.match(await modal.getByLabel("錯誤報告").inputValue(), /讀取分集[\s\S]*HTTP 404/);
  await close();
  await page.reload();
  await selectCategorySource(page, "測試網站");
  await page.locator(".hg-film-row").filter({hasText:"損壞檔案"}).dblclick();
  await page.getByRole("dialog", {name:"作品詳情"}).getByRole("button", {name:"損壞檔案", exact:true}).click();
  assert.match(await modal.getByLabel("錯誤報告").inputValue(), /播放[\s\S]*(MEDIA_ERROR|NETWORK|UPSTREAM_ERROR)/);
  await close();
  await page.reload();
  await open();
  await submit(base + "/metadata");
  await success();
  const structured = await call("/metadata","media.getDetail",{id:"start"});
  assert.equal(structured.playlists[0].episodes[0].label,"結構化影片");
  await submit(base + "/direct.m3u8");
  await success();
  const playback = await call("/direct.m3u8","media.resolvePlayback",{mediaId:"start",episodeId:"main",reason:"play",codecs:["h264"]});
  assert.equal(playback.streams[0].format,"hls");
  assert.ok(!distributionRequests.some(r => r.path === "/direct.m3u8"));
  // A parsed page may be reused only after host policy accepts the new request.
  await call("/site", "catalog.list", {categoryId:"videos",limit:1});
  await call("/site", "media.getDetail", {id:items.items[0].id});
  const originalRules = (await dispatch({action:"domains.get",params:{}})).value;
  assert.ok((await dispatch({action:"domains.set",params:{...originalRules,blacklist:["127.0.0.1"]}})).ok);
  try {
    await assert.rejects(call("/site","catalog.list",{categoryId:"videos",limit:1}), /NETWORK/);
  } finally { assert.ok((await dispatch({action:"domains.set",params:originalRules})).ok); }
  // Fresh playback must read the current episode URL even while identical HTML was memoized.
  files.set("/episode", '<title>測試影片</title><video title="第一集" src="/renewed.mp4"></video>');
  const updated = await call("/site","media.resolvePlayback",{mediaId:items.items[0].id,episodeId:detail.playlists[0].episodes[0].id,reason:"refresh",codecs:["h264"]});
  assert.equal(updated.streams[0].url,base + "/renewed.mp4");
  await assert.rejects(call("/site","catalog.list",{categoryId:"videos",cursor:"-1",limit:1}), /INVALID_ARGUMENT/);
  await submit(base + "/dynamic?secret=do-not-copy");
  const field = modal.getByLabel("錯誤報告");
  const message = await field.inputValue();
  assert.ok(message.includes("UNSUPPORTED") && message.includes("讀取片單") && message.includes(new URL(base).host));
  assert.match(message, /嵌入式播放器/);
  assert.ok(!message.includes("do-not-copy"));
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await modal.getByRole("button", {name:"複製錯誤訊息"}).click();
  await modal.getByText("已複製", {exact:true}).waitFor();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()),message);
  await close();
  await submit(base + "/unknown");
  assert.match(await field.inputValue(),/HTTP 404/);
  await close();
  assert.ok(distributionRequests.every(r => !r.headers.cookie && !r.headers.authorization));
  report.passed.push("Website source creation, duplicate URL, search, categories, episode selection, in-app MP4 playback, JSON-LD, HLS resolution, invalid URL/cursor, unsupported page, HTTP 404, cache policy change, refreshed episode URL and redacted clipboard report");
}
