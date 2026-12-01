import { openRecommendations, selectCategorySource } from "./frontend-navigation.mjs";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";

export async function testPluginBrowsing({ page, dispatch, root, output, report, rail }) {
  const template = await readFile(join(root, "src-tauri/crates/hpp/tests/fixtures/browsing.js"), "utf8");
  const ids = ["fixture.browse-a", "fixture.browse-b"], names = ["分頁影院甲", "分頁影院乙"];
  const call = async (id, actionId = "inspect") => {
    const r = await dispatch({ action: "call", params: { id, method: "ui.submit", args: { actionId, values: {} }, requestId: crypto.randomUUID() } });
    assert(r.ok, JSON.stringify(r)); return JSON.parse(r.value.message);
  };
  for (let i = 0; i < ids.length; i++) {
    const result = await dispatch({ action: "import", params: { code: template.replaceAll("__PLUGIN_ID__", ids[i]).replaceAll("__PLUGIN_NAME__", names[i]).replace('id: "short"', `id: "short-${i}"`) } });
    assert(result.ok && result.value.status === "ready", JSON.stringify(result));
  }
  await page.reload();
  await selectCategorySource(page,names[0]);
  const tabs = page.getByRole("navigation", {name:"分類片源"});
  for (const name of names) await tabs.getByRole("button", { name, exact: true }).waitFor();
  const beta = tabs.getByRole("button", { name:names[1], exact:true });
  await page.getByRole("button", { name: /分頁影院乙 · 分類預設 · 0/ }).waitFor();
  await page.getByRole("button", { name: /分頁影院甲 · 分類預設 · 0/ }).waitFor();
  assert.equal(await page.getByRole("heading",{name:"分頁短劇",exact:true}).count(),1);
  assert.equal(await page.getByRole("navigation",{name:"分類目錄"}).count(),0);
  assert.deepEqual((await page.locator(".hg-film-row .hg-film-source").allTextContents()).slice(0,4),[...names,...names]);
  const firstSource = await page.locator(".hg-film-row .hg-film-source").first().boundingBox();
  const sourceHeader = await page.locator(".hg-film-columns span").nth(1).boundingBox();
  assert(Math.abs(firstSource.x - sourceHeader.x) < 8, "Source values align with their column heading");
  const secondRow = page.locator(".hg-film-row").nth(1);
  await secondRow.click();
  assert.equal(await page.locator(".hg-film-detail dd").first().innerText(), names[1], "Overlapping source IDs select the correct film");
  assert.equal(await secondRow.getAttribute("aria-pressed"), "true");
  assert.equal(await page.locator(".hg-film-detail").count(), 1);
  assert((await call(ids[1])).some(c => c.method === "catalog.list" && c.args.categoryId === "short-1"));
  await beta.click();
  await page.getByRole("button", { name: /分頁影院乙 · 分類預設 · 0/ }).waitFor({state:"detached"});
  const scrollToBottom = async () => { await page.locator(".hg-film-row:visible, .hpp-media-card:visible, .legacy-search-poster:visible").first().waitFor(); await page.locator(".hpp-more:visible").last().scrollIntoViewIfNeeded(); };
  await scrollToBottom();
  await page.getByRole("alert").filter({ hasText: "虛構下一頁失敗" }).waitFor();
  assert.equal(await page.locator(".hg-film-row:visible").count(), 18, "Failed append retains the first page");
  await page.getByRole("button", { name: "重試分類", exact: true }).click();
  await page.getByRole("button", { name: /分頁影院甲 · 分類預設 · 21/ }).waitFor();
  await scrollToBottom();
  await page.getByRole("alert").filter({ hasText: "重複分頁遊標" }).waitFor();
  assert.equal(await page.locator(".hg-film-row:visible").count(), 23, "All pages deduplicate IDs");
  const catalogCalls = (await call(ids[0])).filter(c => c.method === "catalog.list");
  assert.equal(catalogCalls.filter(c => c.args.cursor === "opaque:second").length, 2);
  assert.equal(catalogCalls.filter(c => c.args.cursor === "opaque:third").length, 1);
  await page.locator(".hg-options summary").first().click();
  await page.getByLabel("分類排序", { exact: true }).selectOption("slow");
  await page.getByLabel("分類排序", { exact: true }).selectOption("fast");
  await page.getByRole("button", { name: /分類fast · 0/ }).waitFor();
  assert.equal(await page.getByRole("button", { name: /分類slow/ }).count(), 0);
  await page.getByLabel("2026", { exact: true }).check();
  await page.getByRole("button", { name: /分類fast2026 · 0/ }).waitFor();
  assert.equal(await page.getByRole("button", { name: /分類fast · / }).count(), 0, "Filter starts a separate cursor chain");
  const metadataCalls = (await call(ids[0])).filter(c => c.method === "catalog.getCategories").length;
  await rail.getByRole("button", { name: "搜尋", exact: true }).click();
  await page.locator(".refined-scope-segments").getByRole("button", { name: "單個來源", exact: true }).click();
  await page.locator(".hpp-scope").getByRole("radio", { name: names[0], exact: true }).check();
  const search = async q => { await page.getByRole("textbox", { name: "搜尋所有插件", exact: true }).fill(q); await page.locator(".hpp-search").getByRole("button", { name: "搜尋", exact: true }).click(); };
  await search("slow"); await search("fast");
  await page.getByRole("button", { name: /搜尋fast · 0/ }).waitFor();
  await scrollToBottom(); await page.getByRole("alert").filter({ hasText: "虛構下一頁失敗" }).waitFor();
  await page.getByRole("button", { name: "重試搜尋", exact: true }).click();
  await page.getByRole("button", { name: /搜尋fast · 21/ }).waitFor();
  await scrollToBottom(); await page.getByRole("alert").filter({ hasText: "重複分頁遊標" }).waitFor();
  assert.equal(await page.locator(".legacy-search-poster:visible").count(), 23);
  assert.equal(await page.getByRole("button", { name: /搜尋slow/ }).count(), 0);
  await page.screenshot({ path: join(output, "browsing-pagination.png") });
  await page.locator(".refined-scope-segments").getByRole("button", { name: "多個來源", exact: true }).click();
  await page.locator(".hpp-scope").getByRole("checkbox", { name: names[1], exact: true }).check();
  await search("partial");
  await page.getByRole("button", { name: `${names[1]} · 0`, exact: true }).waitFor();
  await page.getByRole("button", { name: `${names[1]} · 0`, exact: true }).click();
  await page.getByRole("alert").filter({ hasText: "虛構單源搜尋失敗" }).waitFor();
  await page.getByRole("button", { name: `${names[0]} · 18`, exact: true }).click();
  await page.getByRole("button", { name: /搜尋partial · 0/ }).waitFor();
  await openRecommendations(page,names[0]);
  const alpha = page.getByLabel(`${names[0]}的推薦`, {exact:true});
  await alpha.getByRole("heading", {name:`分頁推薦${names[0]}`,exact:true}).waitFor();
  await call(ids[0], "failHome");
  await page.getByRole("button", { name: "刷新推薦", exact: true }).click();
  await alpha.getByRole("alert").filter({ hasText: "虛構推薦刷新失敗" }).waitFor();
  await alpha.getByRole("heading", { name: `分頁推薦${names[0]}`, exact: true }).waitFor();
  // Full-section list shares viewport loading, retries and opaque cursor behavior.
  await alpha.getByRole("button", { name: "查看更多", exact: true }).click();
  await page.getByRole("button", { name: /分頁影院甲 · 分區 · 0/ }).waitFor();
  await scrollToBottom(); await page.getByRole("alert").filter({ hasText: "虛構下一頁失敗" }).waitFor();
  await page.getByRole("button", { name: "重試分區", exact: true }).click();
  await page.getByRole("button", { name: /分區 · 21/ }).waitFor();
  await scrollToBottom(); await page.getByRole("alert").filter({ hasText: "重複分頁遊標" }).waitFor();
  assert.equal(await page.locator(".hpp-media-card:visible").count(), 23);
  await rail.getByRole("button", { name: "分類", exact: true }).click();
  await page.getByRole("button",{name:/^片源 · /}).click();
  assert.equal(await beta.getAttribute("aria-pressed"),"false");
  await page.getByRole("button", { name: /分頁影院甲 · 分類預設 · 0/ }).waitFor();
  assert.equal((await call(ids[0])).filter(c => c.method === "catalog.getCategories").length, metadataCalls, "Fulfilled category metadata is cached for the plugin revision");
  const revised = template.replaceAll("__PLUGIN_ID__", ids[0]).replaceAll("__PLUGIN_NAME__", names[0]).replace("分頁短劇", "修訂後的分類");
  await page.evaluate(async code => { const { pluginCommand } = await import("/src/plugins/client.ts"); await pluginCommand("import", { code }); }, revised);
  await page.getByRole("heading",{name:"修訂後的分類",exact:true}).waitFor();
  assert((await call(ids[0])).filter(c => c.method === "catalog.getCategories").length > metadataCalls, "Same-version replacement invalidates category metadata");
  const directory = page.getByRole("navigation", { name:"分類目錄" });
  await beta.click();
  await page.waitForFunction(() => document.querySelectorAll('.hg-directory button').length === 3);
  const longNames = ['電影','電視劇','動漫','綜藝','音樂','紀錄片','體育','旅遊','遊戲','生活','科技','美食','親子','歷史'].map((label,i)=>({id:'cat-'+i,label}));
  const expanded = revised.replace('id: "short", label: "修訂後的分類"', 'id: "short", label: "分頁短劇"')
    .replace('label: "快速排序" }] }];', 'label: "快速排序" }] }, ...'+JSON.stringify(longNames)+'];');
  await page.evaluate(async code => { const {pluginCommand} = await import("/src/plugins/client.ts"); await pluginCommand("import",{code}); },expanded);
  await directory.getByRole("button",{name:"歷史",exact:true}).waitFor();
  await directory.getByRole("button",{name:"分頁短劇",exact:true}).click();
  await page.waitForFunction(()=>new Set([...document.querySelectorAll(".hg-film-row .hg-film-source")].map(el=>el.textContent)).size===2);
  for (const width of [1180, 760, 390]) {
    await page.setViewportSize({width,height:820});
    const navRect = await directory.boundingBox(), gridRect = await page.locator(".hg-workbench").boundingBox();
    assert(navRect.y + navRect.height <= gridRect.y);
    assert(await directory.evaluate(row => row.scrollWidth > row.clientWidth &&
      new Set([...row.children].map(button => button.offsetTop)).size === 1), "Overflow stays on one line");
  }
  const pane = await page.locator(".hg-film-detail").boundingBox();
  assert(Math.abs((await page.locator(".hg-catalog-cover").boundingBox()).width - pane.width) <= 2, "Narrow cover fills the details pane");
  assert(pane.y + pane.height <= (await page.locator(".hg-results").boundingBox()).y + 1, "Narrow screens place details above the list");
  const strip = await directory.boundingBox();
  const startX = strip.x + strip.width * 0.8, y = strip.y + strip.height / 2;
  await page.mouse.move(startX, y);
  await page.mouse.down();
  await page.mouse.move(startX - strip.width * 0.6, y, {steps:8});
  await page.mouse.up();
  assert(await directory.evaluate(row => row.scrollLeft > 60), "Dragging the strip reveals later categories");
  assert.equal(await directory.getByRole("button",{name:"分頁短劇",exact:true}).getAttribute("aria-pressed"), "true", "Dragging leaves the active category selected");
  const lastCategory = directory.getByRole("button",{name:"歷史",exact:true});
  await lastCategory.focus();
  await page.keyboard.press("Enter");
  assert.equal(await lastCategory.getAttribute("aria-pressed"), "true");
  for (const width of [1560, 610, 1600]) {
    await page.setViewportSize({width,height:820});
    await page.waitForFunction(() => {
      const row = document.querySelector(".hg-directory");
      const active = row.querySelector('[aria-pressed="true"]').getBoundingClientRect();
      const strip = row.getBoundingClientRect();
      const grid = document.querySelector(".hg-category-layout").getBoundingClientRect();
      return active.left >= strip.left - 1 && active.right <= strip.right + 1 &&
        Math.abs(strip.left-grid.left) <= 1 && Math.abs(strip.width-grid.width) <= 1;
    });
  }
  await page.setViewportSize({width:900,height:700});
  await directory.getByRole("button",{name:"分頁短劇",exact:true}).click();
  await page.waitForFunction(()=>new Set([...document.querySelectorAll(".hg-film-row .hg-film-source")].map(el=>el.textContent)).size===2);
  await page.screenshot({path:join(output,"category-strip.png")});
  await page.setViewportSize({width:1180,height:820});
  await rail.getByRole("button", { name: "首頁", exact: true }).click();
  for (const id of ids) assert((await dispatch({ action: "remove", params: { id } })).ok);
  await page.reload();
  report.passed.push("Shared category directory, independent source IDs, interleaved cards, single-line desktop and mobile category strip with mouse dragging and keyboard selection, recommendation refresh preserving existing content, viewport pagination with failed-cursor retry, ID deduplication, repeated-cursor termination, filter/query cancellation and independent multi-source search all use production UI");
}
