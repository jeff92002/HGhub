// Exercise the packaged Windows app and capture both the main and child WebView in one OS screenshot.
import { chromium } from "playwright-core";
import { spawn, execFileSync } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const out = resolve("test-results/youtube-windows");
await mkdir(out, {recursive:true});
const wait = ms => new Promise(r => setTimeout(r, ms));
const app = spawn(resolve(process.argv[2]), [], {
  env: {...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:"--remote-debugging-port=9337"},
  stdio:"inherit",
});
let spawnError;
app.on("error", error => { spawnError=error; });
const report = {};
function capture(action, file) {
  const json = execFileSync("powershell.exe", ["-NoProfile","-ExecutionPolicy","Bypass","-File","scripts/capture-youtube-window.ps1",
    "-AppPid",String(app.pid),"-OutputFile",join(out,file),"-Action",action], {encoding:"utf8",timeout:45000});
  return JSON.parse(json.trim().replace(/^\uFEFF/,""));
}
async function mainPage() {
  for(let n=0;n<35;n++){
    if(spawnError || app.exitCode!==null)throw spawnError || new Error("App exited "+app.exitCode);
    try {
      const r=await fetch("http://127.0.0.1:9337/json/version");
      if(r.ok){
        const b=await chromium.connectOverCDP((await r.json()).webSocketDebuggerUrl,{timeout:5000});
        const ctx=b.contexts()[0];return ctx.pages()[0] || await ctx.waitForEvent("page",{timeout:10000});
      }
    }catch{}
    await wait(500);
  }
}
try {
  const main=await mainPage();
  report.automation=main?"WebView2 + desktop":"Windows desktop";
  if(main){
    await main.getByRole("navigation",{name:"主導航"}).getByRole("button",{name:"搜尋",exact:true}).click();
    const input=main.getByLabel("搜尋所有插件");
    await input.fill("https://youtu.be/M7lc1UVf-VE");
    await main.screenshot({path:join(out,"search.png")});
    await input.press("Enter");
    await main.getByRole("region",{name:"YouTube 播放器"}).waitFor();
  }else{
    report.search=capture("search","search.png");
    capture("submit","opening.png");
  }
  await wait(5500);
  const before=capture("capture","before.png");
  report.before=before;
  capture("play","click.png");
  await wait(6500);
  report.player=capture("capture","playing.png");
  if(main){
    assert.equal(await main.getByText("未能開啟 YouTube 播放器，請重試。").count(),0);
    await main.getByRole("region",{name:"YouTube 播放器"}).getByRole("button",{name:"返回"}).click();
    await main.getByLabel("搜尋所有插件").waitFor();
    const rail=main.getByRole("navigation",{name:"主導航"});
    const protection=main.getByText("域名防護與連線紀錄",{exact:true});
    const panel=main.locator(".domain-panel");
    await rail.getByRole("button",{name:"設定",exact:true}).click();
    await protection.click();
    await panel.getByLabel("黑名單",{exact:true}).fill("youtube-nocookie.com");
    await panel.getByRole("button",{name:"儲存域名設定"}).click();
    await panel.getByRole("status").waitFor();
    await rail.getByRole("button",{name:"搜尋",exact:true}).click();
    await main.getByLabel("搜尋所有插件").fill("https://youtu.be/M7lc1UVf-VE");
    await main.getByLabel("搜尋所有插件").press("Enter");
    await main.getByRole("region",{name:"YouTube 播放器"}).waitFor();
    await main.waitForFunction(async () => {
      const data=await window.__TAURI_INTERNALS__.invoke("hpp_manage",{action:"domains.activity",params:{}});
      return data.blocked.some(e=>e.pluginId==="@host.youtube" && e.domain==="www.youtube-nocookie.com");
    },undefined,{timeout:20000});
    await main.getByRole("region",{name:"YouTube 播放器"}).getByRole("button",{name:"返回"}).click();
    report.domainFilterBlockedEmbed=true;
  }else{
    assert(!before.some(x=>x.includes("未能開啟")),"No YouTube player");
    capture("back","closing.png");
    report.back=capture("capture","back.png");
    // Windows UI Automation can expose only the WebView container. Compare the actual
    // search form, player screen and returned search form in that case.
    const [opened,closed]=JSON.parse(execFileSync("powershell.exe",["-NoProfile","-ExecutionPolicy","Bypass","-File","scripts/compare-youtube-window.ps1",out],{encoding:"utf8"}));
    report.screenDifference={opened,closed};
    assert(opened>0.12 && closed<opened*0.65, "The search screen did not change to the player and back");
  }
  report.returned=true;
  const states=report.player.join(" / ");
  assert(!/configuration error|Error 153|設定錯誤/i.test(states), "YouTube rejected the app identity: "+states);
  report.playbackConfirmed=report.player.some(name=>/^(Pause|暫停)(\s|$)/i.test(name));
} finally {
  await writeFile(join(out,"report.json"),JSON.stringify(report,null,2));
  console.log(JSON.stringify(report));
  if(app.pid) try { execFileSync("taskkill",["/pid",String(app.pid),"/t","/f"],{stdio:"ignore"}); } catch {}
}
