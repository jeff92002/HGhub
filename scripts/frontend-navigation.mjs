export async function selectCategorySource(page, name) {
  await page.getByRole("navigation", { name: "主導航" }).getByRole("button", { name: "分類", exact: true }).click();
  const sourceMenu = page.getByRole("button", { name: /^片源 · / });
  if (await sourceMenu.getAttribute("aria-expanded") === "false") await sourceMenu.click();
  const source = page.getByRole("navigation", { name: "分類片源" }).getByRole("button", { name, exact: true });
  if (await source.getAttribute("aria-pressed") !== "true") await source.click();
}
export async function openRecommendations(page, name) {
  await selectCategorySource(page, name);
  await page.getByRole("button", { name: `推薦分區 · ${name}`, exact: true }).click();
}
export const installedTab = page => page.getByRole("navigation", { name: "插件中心分欄" }).getByRole("button", { name: /^已安裝/ }).click();
export const importTab = page => page.getByRole("navigation", { name: "插件中心分欄" }).getByRole("button", { name: /^導入與(列表)?訂閲$/ }).click();

export async function playerPanel(page, panel) {
  const heading = page.locator('.legacy-panel-heading');
  if (await heading.count()) await heading.getByRole('button', {name: panel, exact: true}).click();
  else if (panel === '詳情') await page.getByRole('button', {name: /查看詳情/}).click();
  else await page.getByRole('button', {name: panel, exact: true}).click();
}
export async function chooseEpisode(page, name) {
  await playerPanel(page, '選集');
  await page.getByRole('button', {name, exact: true}).click();
  await playerPanel(page, '播放設定');
}
