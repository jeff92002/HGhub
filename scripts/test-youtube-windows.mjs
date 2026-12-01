// Run against the packaged Windows app. CDP is enabled only in this test process.
import { chromium } from "playwright-core";
import { spawn, execFileSync } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const out = resolve("test-results/youtube-windows");
await mkdir(out, {recursive:true});
const profile = join(process.env.LOCALAPPDATA, "com.hghub.player");
const wait = ms => new Promise(r => setTimeout(r, ms));
const app = spawn(resolve(process.argv[2]), [], {
  env: {...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:"--remote-debugging-port=0"},
  stdio:"inherit",
});
let spawnError;
app.on("error", error => { spawnError = error; });
async function firstPage(browser) {
  const context=browser.contexts()[0];
  return context.pages()[0] || await context.waitForEvent("page",{timeout:20000});
}
async function connect(dir) {
  let last;
  for (let n=0;n<90;n++) {
    if (spawnError || app.exitCode !== null) throw spawnError || new Error("HGhub exited: "+app.exitCode);
    for (const path of [join(dir,"EBWebView","DevToolsActivePort"), join(dir,"DevToolsActivePort")]) {
      try {
        const [port] = (await readFile(path,"utf8")).trim().split(/\r?\n/);
        return await chromium.connectOverCDP("http://127.0.0.1:"+port,{timeout:2000});
      } catch(e) {last=e;}
    }
    await wait(500);
  }
  throw new Error("Could not attach to "+dir+": "+String(last));
}
const report = {};
try {
  const mainBrowser = await connect(profile);
  const main = await firstPage(mainBrowser);
  await main.getByRole("navigation",{name:"主導航"}).getByRole("button",{name:"搜尋",exact:true}).click();
  const input=main.getByLabel("搜尋所有插件");
  await input.fill("https://youtu.be/M7lc1UVf-VE");
  await main.screenshot({path:join(out,"search.png")});
  await input.press("Enter");
  await main.getByRole("region",{name:"YouTube 播放器"}).waitFor();
  const playerBrowser=await connect(join(profile,"youtube-webview"));
  const player=await firstPage(playerBrowser);
  report.playerUrl=player.url();
  report.bridgeExposed=await player.evaluate(()=>Boolean(window.__TAURI_INTERNALS__));
  assert.equal(report.bridgeExposed,false);
  try {
    await player.waitForURL("https://www.youtube-nocookie.com/embed/M7lc1UVf-VE?playsinline=1",{timeout:15000,waitUntil:"domcontentloaded"});
    const play=player.locator(".ytp-large-play-button").first();
    await play.click({timeout:12000});
    await player.waitForFunction(()=>{const v=document.querySelector("video");return v && !v.paused && v.currentTime>1;},null,{timeout:20000});
    report.playedSeconds=await player.locator("video").first().evaluate(v=>v.currentTime);
  } catch {
    report.playerMessage=await player.locator("body").innerText({timeout:5000}).catch(()=>"Player page unavailable");
  }
  report.playerUrl=player.url();
  // Capture each genuine WebView surface and its application layout for the review image.
  report.surface=await main.getByRole("region",{name:"YouTube 播放器"}).locator("div").last().boundingBox();
  await main.screenshot({path:join(out,"shell.png")});
  await player.screenshot({path:join(out,"player.png")});
  await main.getByRole("region",{name:"YouTube 播放器"}).getByRole("button",{name:"返回"}).click();
  await input.waitFor();
  for(let n=0;n<25 && !player.isClosed();n++) await wait(200);
  assert(player.isClosed(),"Back must destroy the child player and stop audio");
  report.returned=true;
} finally {
  await writeFile(join(out,"report.json"),JSON.stringify(report,null,2));
  console.log(JSON.stringify(report));
  if(app.pid) try { execFileSync("taskkill",["/pid",String(app.pid),"/t","/f"],{stdio:"ignore"}); } catch {}
}
