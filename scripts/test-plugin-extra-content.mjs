import { openRecommendations, selectCategorySource } from "./frontend-navigation.mjs";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";

export async function testPluginExtraContent({ page, dispatch, root, base, output, report, rail }) {
  const code = (await readFile(join(root, "src-tauri/crates/hpp/tests/fixtures/extra-content.js"), "utf8")).replaceAll("__FIXTURE_BASE__", base);
  const installed = await dispatch({ action: "import", params: { code } });
  assert(installed.ok && installed.value.status === "ready");
  assert(!installed.value.methods.some(m => m.startsWith("media.")));
  const inspect = async () => {
    const response = await dispatch({ action: "call", params: { id: "fixture.extra", method: "ui.submit", args: { actionId: "inspect", values: {} }, requestId: crypto.randomUUID() } });
    assert(response.ok); return JSON.parse(response.value.message);
  };
  await page.reload();
  await selectCategorySource(page,"虛構直播圖文");
  await page.getByRole("button", { name: "直播 · 虛構直播圖文", exact: true }).click();
  await page.getByRole("button", { name: "更多頻道", exact: true }).click();
  await page.getByRole("button", { name: /虛構頻道二/ }).waitFor();
  await page.getByRole("button", { name: "虛構分組", exact: true }).click();
  await page.getByRole("button", { name: /虛構頻道一/ }).waitFor();
  await page.getByRole("button", { name: /虛構頻道一/ }).click();
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.5);
  const beforeProgramme = await inspect();
  assert.equal(beforeProgramme["last.live.getProgrammes"], undefined);
  assert.equal(beforeProgramme["last.live.listChannels"].groupId, "group:one");
  assert.equal(beforeProgramme["last.live.resolve"].channelId, "channel:one");
  assert.equal(beforeProgramme["last.live.resolve"].episodeId, undefined);
  await page.getByRole("button", { name: "節目單", exact: true }).click();
  await page.getByText("虛構節目單", { exact: true }).waitFor();
  await page.locator(".hpp-content-settings summary").click();
  await page.getByLabel("源播放線路", { exact: true }).selectOption("signal:backup");
  await page.waitForFunction(() => document.querySelector('[aria-label="源播放線路"]')?.value === "signal:backup" && !document.querySelector('[aria-label="源播放線路"]').disabled);
  await page.getByLabel("源播放流", { exact: true }).selectOption("1");
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.5);
  await page.getByRole("button", { name: "重試播放", exact: true }).click();
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.5);
  const live = await inspect();
  assert.equal(live["last.live.resolve"].reason, "refresh");
  assert.equal(live["last.live.resolve"].serverId, "signal:backup");
  assert(live["last.live.getProgrammes"].to > live["last.live.getProgrammes"].from);
  await page.screenshot({ path: join(output, "live-channel.png") });
  await page.getByRole("button", { name: "返回", exact: true }).click();
  assert.equal(await page.locator("video").count(), 0);
  await selectCategorySource(page,"虛構直播圖文");
  await page.getByRole("button", { name: "圖文 · 虛構直播圖文", exact: true }).click();
  await page.getByRole("button", { name: "更多圖文", exact: true }).click();
  await page.getByRole("button", { name: /虛構純文本/ }).waitFor();
  await page.getByRole("button", { name: /虛構圖文正文/ }).click();
  await page.getByRole("heading", { name: "清洗後的圖文", exact: true }).waitFor();
  await page.waitForFunction(() => document.querySelector(".hpp-article-html img")?.naturalWidth > 0);
  const markup = await page.locator(".hpp-article-html").evaluate(root => ({
    unsafe: root.querySelectorAll("script,iframe,style,form,input,svg,[style],[onclick],[onerror],[onload]").length,
    images: [...root.querySelectorAll("img")].map(i => i.src), executed: window.__ARTICLE_EXECUTED__,
  }));
  assert.equal(markup.unsafe, 0); assert.equal(markup.executed, undefined);
  assert.equal(markup.images.length, 1); assert(markup.images.every(u => new URL(u).hostname === "127.0.0.1" && new URL(u).pathname.startsWith("/hpp/")));
  assert.equal(await page.getByRole("link", { name: "無效連結", exact: true }).count(), 0);
  await page.getByRole("link", { name: "外部參考連結", exact: true }).click();
  assert((await page.evaluate(() => window.__HPP_TEST_OPENED_URLS__)).includes("https://article.example/read"));
  await page.getByRole("button", { name: "雲端點贊", exact: true }).click();
  await page.getByRole("button", { name: "取消雲端點贊", exact: true }).waitFor();
  await page.getByRole("button", { name: "查看評論", exact: true }).click();
  await page.getByText("圖文評論", { exact: true }).waitFor();
  await page.getByRole("button", { name: "播放文內影片", exact: true }).click();
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.5);
  await page.screenshot({ path: join(output, "article-detail.png") });
  const article = await inspect();
  assert.deepEqual(article["last.articles.getDetail"], { id: "article:html" });
  assert.deepEqual(article["last.interact.like"].target, { kind: "article", articleId: "article:html" });
  assert.deepEqual(article["last.comments.list"].target, { kind: "article", articleId: "article:html" });
  await page.getByRole("button", { name: "返回", exact: true }).last().click();
  await page.getByRole("button", { name: /虛構純文本/ }).click();
  await page.getByText("<b>保留純文本</b>", { exact: true }).waitFor();
  assert.equal(await page.locator(".hpp-article-text b").count(), 0);
  await rail.getByRole("button", { name: "首頁", exact: true }).click();
  report.passed.push("Pure-live source initializes without VOD, home exposes live/articles entries, channel grouping/pagination and HLS playback work, signal/stream selection and refresh retain live identities; programme guide is fetched only on demand");
  report.passed.push("Article pagination, HTML allow-list reconstruction, provider-proxied images, external-only links, literal plain text, embedded playback and article-scoped comments/interactions work without executing or requesting discarded markup");
}
