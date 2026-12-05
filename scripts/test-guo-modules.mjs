import {testHongguoCovers} from "./test-hongguo-covers.mjs";
import { testGuoCatalog } from "./test-guo-catalog.mjs";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import AdmZip from "adm-zip";
import { chooseEpisode, importTab, installedTab, leavePlayer, selectCategorySource } from "./frontend-navigation.mjs";

export async function testGuoModules({page, dispatch, root, data, base, distributionBase, distributionFiles: files, distributionRequests: requests, clip, initialization, fragment, report}) {
  const rail = page.getByRole("navigation", {name: "主導航"});
  const invoke = async (action, params) => {
    const result = await dispatch({action, params});
    assert.ok(result.ok, JSON.stringify(result));
    return result.value;
  };
  const search = async query => {
    await rail.getByRole("button", {name: "搜尋", exact: true}).click();
    await page.getByRole("textbox", {name: "搜尋所有插件"}).fill(query);
    await page.locator(".hpp-search").getByRole("button", {name: "搜尋", exact: true}).click();
  };
  const decoded = async () => {
    await page.waitForFunction(() => {
      const v = document.querySelector("video");
      return v?.videoWidth === 320 && v.currentTime > 0.5 && v.getVideoPlaybackQuality().totalVideoFrames > 1;
    });
  };
  // Create old HPP history before installing a Guo module.
  const hpp = (await readFile(join(root, "tests/fixtures/plugin-local.js"), "utf8")).replaceAll("__FIXTURE_BASE__", base);
  await invoke("import", {code: hpp});
  await page.reload();
  await search("虛構");
  await page.getByRole("button", {name: /合成影像/}).click();
  await chooseEpisode(page, "普通影片");
  await decoded();
  await page.evaluate(() => { const v = document.querySelector("video"); v.pause(); v.currentTime = 2; });
  await page.waitForFunction(() => { const v = document.querySelector("video"); return v.paused && !v.seeking && v.currentTime >= 2; });
  await leavePlayer(page);
  const library = () => readFile(join(data, "library.json"), "utf8").then(JSON.parse);
  assert.ok(Object.values((await library()).progress).some(p => p.pluginId === "fixture.local" && p.episodeId === "progressive" && p.positionSec >= 2));

  const zip = new AdmZip();
  zip.addFile("manifest.json", Buffer.from(JSON.stringify({
    id: "fixture", name: "小果測試片源", description: "本機生成測試畫面", version: "1.0.0",
    runtime: "js", api: 1, hosts: ["127.0.0.1"], capabilities: ["search"], adult: false,
  })));
  const moduleCode = (await readFile(join(root, "tests/fixtures/guo-module.js"), "utf8")).replaceAll("__FIXTURE_BASE__", distributionBase);
  await testGuoCatalog({invoke, files, requests, distributionBase, moduleCode});
  report.passed.push("Original-format HTTPS module index, selective import, SHA-256 checks for both files, identity and version checks, and update to a newer version.");
  zip.addFile("main.js", Buffer.from(moduleCode));
  files.set("/guo/module.zip", zip.toBuffer());
  files.set("/guo/search", JSON.stringify({available: true}));
  files.set("/guo/detail", JSON.stringify({chapters: ["第一集", "第二集", "第三集 HLS"]}));
  files.set("/guo/second.mp4", clip);
  files.set("/guo/hls/list.m3u8", '#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:7\n#EXT-X-MAP:URI="init.mp4"\n#EXTINF:6,\nvideo.m4s\n#EXT-X-ENDLIST\n');
  files.set("/guo/hls/init.mp4", initialization);
  files.set("/guo/hls/video.m4s", fragment);

  await rail.getByRole("button", {name: "插件中心", exact: true}).click();
  const builtins = await invoke("distribution.builtins", {});
  const hongguo = builtins.find(source => source.id === "guo.hongguo");
  if (process.env.HGHUB_EXPECT_HONGGUO === "1") assert.ok(hongguo, "Expected the bundled Hongguo module");
  if (hongguo) {
    const firstUse = page.getByRole("switch", {name: "開啟內置紅果"});
    assert.equal(await firstUse.getAttribute("aria-checked"), "false");
    await firstUse.click();
    const red = page.getByRole("switch", {name: "啓用 紅果", exact: true});
    await red.waitFor();
    assert.equal(await red.getAttribute("aria-checked"), "true");
    await testHongguoCovers({page, invoke, dispatch, files, requests, distributionBase, report});
    await red.click();
    await page.waitForFunction(() => document.querySelector('[aria-label="啓用 紅果"]')?.getAttribute("aria-checked") === "false");
    assert.equal((await invoke("list", {})).find(p => p.meta.id === "guo.hongguo").enabled, false);
    const preview = await invoke("distribution.preview", {locations: [hongguo.location], requestId: crypto.randomUUID()});
    const reimport = await invoke("distribution.apply", {token: preview.token, selected: [preview.items[0].key],
      installOnly: false, requestId: crypto.randomUUID()});
    assert.equal(reimport.items[0].plugin.enabled, false);
    report.passed.push("Bundled Hongguo is off until selected and can be disabled independently.");
  }
  await importTab(page);
  await page.getByRole("textbox", {name: "插件或列表地址", exact: true}).fill(distributionBase + "/guo/module.zip");
  await page.getByRole("button", {name: "讀取列表或插件", exact: true}).click();
  await page.getByRole("button", {name: "導入所選插件（1）", exact: true}).click();
  await page.getByText(/小果測試片源 · 已安裝，未啓用/).waitFor();
  await installedTab(page);
  await page.getByRole("switch", {name: "啓用 小果測試片源"}).click();

  await selectCategorySource(page, "小果測試片源");
  await page.getByRole("button", {name: "測試影片", exact: true}).click();
  await page.locator(".hg-film-row").filter({hasText: "小果合成影片"}).waitFor();
  await search("小果");
  await page.getByRole("button", {name: /小果合成影片/}).click();
  await chooseEpisode(page, "第二集");
  await decoded();
  assert.ok(requests.some(r => r.path === "/guo/second.mp4"));
  await chooseEpisode(page, "第三集 HLS");
  await page.waitForFunction(() => document.querySelector("video")?.currentSrc.startsWith("blob:"));
  await decoded();
  assert.ok(requests.some(r => r.path === "/guo/hls/video.m4s"));
  await leavePlayer(page);

  // The original HPP title and its episode resume point survive installing and playing the other format.
  await page.reload();
  await rail.getByRole("button",{name:"我的片庫",exact:true}).click();
  await page.getByRole("navigation", {name: "片庫分欄"}).getByRole("button", {name: /^歷史/}).click();
  const old = page.locator("article").filter({hasText: "本地虛構影院"});
  // Observe the host setting the saved position; merely waiting until the clock
  // reaches two seconds would also succeed if a regression restarted at zero.
  await page.evaluate(() => {
    window.__guoResumeSeek = null;
    document.addEventListener("seeking", e => {
      if (e.target instanceof HTMLVideoElement) window.__guoResumeSeek = e.target.currentTime;
    }, {capture: true, once: true});
  });
  await old.getByRole("button", {name: "繼續觀看", exact: true}).click();
  await chooseEpisode(page, "普通影片");
  await page.waitForFunction(() => window.__guoResumeSeek >= 1.9 && window.__guoResumeSeek <= 2.3);
  await decoded();
  await leavePlayer(page);

  const settings = await invoke("domains.get", {});
  await invoke("domains.set", {...settings, blacklist: ["127.0.0.1"]});
  try {
    const before = requests.filter(r => r.path === "/guo/search").length;
    const denied = await dispatch({action:"call", params:{id:"guo.fixture", method:"search.search", args:{query:"blocked"}, requestId:crypto.randomUUID()}});
    assert.equal(denied.ok, false);
    assert.equal(requests.filter(r => r.path === "/guo/search").length, before);
  } finally { await invoke("domains.set", settings); }

  report.passed.push("Guo v1 ZIP imported and enabled from HTTPS; catalogue, synchronous search/detail and the selected MP4 and HLS episodes played with decoded video frames. The existing HPP source played and resumed from stored history after reload; the domain blacklist prevented a new Guo search request.");
}
