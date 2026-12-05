// Exercise a local demonstration challenge. The fixture only checks the UI's event format.
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { installedTab } from "./frontend-navigation.mjs";

export async function testGuoSlider({ page, dispatch, report }) {
  const dir = await mkdtemp(join(tmpdir(), "hpp-slider-"));
  try {
    const picture = await page.evaluate(() => {
      function raster(w, h) {
        const canvas = document.createElement("canvas");
        canvas.width = w; canvas.height = h;
        return canvas.toDataURL("image/png");
      }
      return { backgroundImage: raster(120, 50), templateImage: raster(24, 50),
        backgroundWidth: 120, backgroundHeight: 50, templateWidth: 24, templateHeight: 50 };
    });
    await writeFile(join(dir, "manifest.json"), JSON.stringify({id:"slidertest", name:"拼圖測試", version:"1.0.0",
      api:1, runtime:"js", hosts:[], adult:false, capabilities:["account"]}));
    await writeFile(join(dir, "main.js"), `
      module.exports = {
        categories() { return []; }, catalogPage() { return {items:[],hasMore:false}; },
        detail() {}, resolveMedia() {},
        account(command, input) {
          if (command === "captcha") return {id:"local-challenge", ...${JSON.stringify(picture)}};
          if (command === "login") {
            const points = input.track?.trackList;
            if (input.identifier !== "sample" || input.password !== "test-only" ||
                input.captchaId !== "local-challenge" || points?.[0]?.type !== "down" ||
                points.at(-1)?.type !== "up" || !(points.at(-1).x > 0)) throw Error("測試輸入格式無效");
            host.saveState("signed", "yes");
          }
          return {loggedIn:host.loadState("signed") === "yes",name:"測試用戶",captcha:"slider"};
        }
      };`);
    const preview = await dispatch({action:"distribution.preview",params:{locations:[join(dir,"manifest.json")], requestId:"slider-preview"}});
    assert(preview.ok && !preview.value.items[0].error, JSON.stringify(preview));
    const result = await dispatch({action:"distribution.apply",params:{token:preview.value.token,
      selected:[preview.value.items[0].key], requestId:"slider-install"}});
    assert(result.ok && result.value.items[0].plugin, JSON.stringify(result));
    await page.reload();
    await page.getByRole("navigation", {name:"主導航"}).getByRole("button", {name:"插件中心",exact:true}).click();
    await installedTab(page);
    await page.locator("article.hpp-plugin").filter({hasText:"拼圖測試"}).getByRole("button",{name:/設定與紀錄/}).click();
    const details = page.locator(".refined-plugin-detail");
    await details.getByRole("button", {name:"登入",exact:true}).click();
    await details.getByLabel(/^帳戶/).fill("sample");
    await details.getByLabel(/^密碼/).fill("test-only");
    await details.getByRole("button", {name:"繼續",exact:true}).click();
    const slider = details.getByRole("slider");
    await slider.waitFor();
    const submit = details.locator("form").getByRole("button", {name:"登入",exact:true});
    assert(await submit.isDisabled());
    await slider.focus();
    await slider.press("ArrowRight");
    await submit.click();
    await details.getByText("登入成功", {exact:true}).waitFor();
    report.passed.push("Original Guo multi-step account module, local raster challenge, manual-input UI event shape, preserved credentials and confirmed signed-in state");
  } finally { await rm(dir, {recursive:true, force:true}); }
}
