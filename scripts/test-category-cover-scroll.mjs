import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import AdmZip from "adm-zip";

export async function testCategoryCoverScroll({page, dispatch, distributionBase, distributionFiles, distributionRequests, report}) {
  const zip = new AdmZip();
  zip.addFile("manifest.json", Buffer.from(JSON.stringify({id:"hongguo", name:"紅果捲動測試", version:"1.0.0",
    runtime:"js", api:1, hosts:["127.0.0.1"], capabilities:[], adult:false})));
  zip.addFile("main.js", Buffer.from(`
    module.exports = {
      validCategory(id) { return !!id; },
      categories() { return Array.from({length:8}, (_,i) => ({id:String(i+1), name:"清單"+(i+1)})); },
      catalogPage(page, category) {
        const items = Array.from({length:8}, (_,i) => {
          const id = category+"-"+i;
          return {sourceId:id, title:id, desc:"測試影片", cover:${JSON.stringify(distributionBase)}+"/art/"+i+".heic"};
        });
        return {items, hasMore:false};
      },
      detail() { throw Error("Unexpected detail request"); }, resolveMedia() { throw Error("Unexpected playback"); }
    };
  `));
  distributionFiles.set("/scroll.zip", zip.toBuffer());
  const img = await readFile(new URL("../tests/fixtures/hongguo-cover.heic", import.meta.url));
  for (let i=0;i<8;i++) distributionFiles.set("/art/"+i+".heic", img);
  const invoke = async (action, params) => {
    const result = await dispatch({action, params:{...params, requestId:crypto.randomUUID()}});
    assert.ok(result.ok, JSON.stringify(result)); return result.value;
  };
  const preview = await invoke("distribution.preview", {locations:[distributionBase+"/scroll.zip"]});
  await invoke("distribution.apply", {token:preview.token, selected:[preview.items[0].key], installOnly:false});
  await page.reload();
  await page.getByRole("navigation",{name:"主導航"}).getByRole("button",{name:"分類",exact:true}).click();
  const groups = page.locator(".hg-group");
  await groups.nth(7).waitFor({state:"attached"});
  const sources = [];
  for (const index of [...Array(8).keys(), ...Array.from({length:8}, (_,i)=>7-i)]) {
    const group = groups.nth(index);
    await group.scrollIntoViewIfNeeded();
    const imgs = group.locator("img");
    await imgs.nth(7).waitFor({state:"attached"});
    for (const row of [0,7]) {
      await imgs.nth(row).scrollIntoViewIfNeeded();
      await page.waitForFunction(({index,row}) => {
        const img = document.querySelectorAll(".hg-group")[index].querySelectorAll("img")[row];
        return img?.complete && img.naturalWidth === 240;
      }, {index,row});
    }
    sources.push(await imgs.first().getAttribute("src"));
  }
  const counts = Array.from({length:8}, (_,i)=>distributionRequests.filter(r=>r.path==="/art/"+i+".heic").length);
  report.scrollCoverDownloads = counts;
  assert.deepEqual(counts, Array(8).fill(1), "Each cover should be downloaded once across visible categories");
  assert.equal(new Set(sources).size, 1, "The first poster should keep its decoded URL across the scroll");
  report.passed.push("Scrolled through eight Hongguo category sections and back. Eight distinct HEIC covers were each downloaded once.");
  // A row still holds its image while scrolled out of view. Fill the ordinary
  // cache before showing the same artwork again, as a later row or detail panel would.
  const png = Buffer.from(await page.evaluate(() => document.createElement("canvas").toDataURL().split(",")[1]), "base64");
  distributionFiles.set("/pressure.png", png);
  const assets = Array.from({length:130}, (_, i) => distributionBase + "/pressure.png?id=" + i);
  const batch = await invoke("assets.prepare", {id:"guo.hongguo", assets});
  try {
    const same = await page.evaluate(async urls => {
      const {acquireCover} = await import("/src/plugins/hongguoCover.ts");
      const first = await acquireCover(urls[0]);
      try {
        for (const url of urls.slice(1)) (await acquireCover(url)).release();
        const again = await acquireCover(urls[0]);
        try { return again.address === first.address; } finally { again.release(); }
      } finally { first.release(); }
    }, batch.urls.map(url => url+"#hongguo-cover"));
    assert.equal(distributionRequests.filter(r => r.path === "/pressure.png").length, assets.length);
    assert.ok(same, "An image held by a mounted row should survive cache eviction");
  } finally { await invoke("media.release", {sessionId:batch.sessionId}); }
  report.passed.push("An image held by a mounted row is reused after loading 129 other distinct resources.");
}
