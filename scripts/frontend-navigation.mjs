export async function selectCategorySource(page, name) {
  await page.getByRole("navigation", { name: "主導航" }).getByRole("button", { name: "分類", exact: true }).click();
  const sourceMenu = page.getByRole("button", { name: /^片源 · / });
  if (await sourceMenu.getAttribute("aria-expanded") === "false") await sourceMenu.click();
  const source = page.getByRole("navigation", { name: "分類片源" }).getByRole("button", { name, exact: true });
  if (await source.getAttribute("aria-pressed") !== "true") await source.click();
}
export async function openCategoryContent(page, label, source) {
  const navigation = page.getByRole("navigation", {name:"內容類型"});
  const picker = navigation.getByRole("button", {name:label+" · 選擇片源", exact:true});
  if (await picker.count() && await picker.getAttribute("aria-expanded") !== "true") await picker.click();
  await navigation.getByRole("button", {name:label+" · "+source, exact:true}).click();
}
export async function openRecommendations(page, name) {
  await selectCategorySource(page, name);
  await openCategoryContent(page, "推薦分區", name);
}
export const installedTab = page => page.getByRole("navigation", { name: "插件中心分欄" }).getByRole("button", { name: /^已安裝/ }).click();
export const importTab = page => page.getByRole("navigation", { name: "插件中心分欄" }).getByRole("button", { name: /^導入與(列表)?訂閲$/ }).click();

export async function playerPanel(page, panel) {
  const title = panel === '播放設定' ? '畫質與線路' : panel === '詳情' ? '作品詳情' : panel;
  const sheet = page.getByRole('dialog', { name: '作品詳情', exact: true });
  if (await sheet.isVisible() && (panel === '詳情' || panel === '選集')) return;
  const heading = page.locator('.legacy-panel-heading:visible');
  if (await heading.getByRole('heading', { name: title, exact: true }).isVisible()) return;
  if (await heading.count()) await heading.getByRole('button', { name: '關閉面板' }).click();
  await page.locator('.hg-watching').hover();
  if (panel === '選集') {
    await page.getByRole('button', { name: '選集', exact: true }).click();
    return;
  }
  await page.getByRole('button', { name: '更多', exact: true }).click();
  await page.getByRole('button', { name: title, exact: true }).click();
}
export async function chooseEpisode(page, name) {
  const sheet = page.getByRole('dialog', { name: '作品詳情', exact: true });
  await sheet.or(page.locator('.hg-watching')).first().waitFor();
  await playerPanel(page, '選集');
  await page.getByRole('button', {name, exact: true}).click();
  await playerPanel(page, '播放設定');
}

export async function leavePlayer(page) {
  const player = page.locator('.hg-watching:visible');
  const close = player.getByRole('button', { name: '關閉面板', exact: true });
  if (await close.isVisible()) await close.click();
  await player.hover();
  await player.getByRole('button', { name: '返回', exact: true }).click();
}
