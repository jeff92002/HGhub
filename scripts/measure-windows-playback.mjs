// Exercise the installed binary on the disposable Windows runner with local, generated media.
import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { spawn, execFileSync } from "node:child_process";
import { readFile, appendFile } from "node:fs/promises";
import { once } from "node:events";
import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";

const [exe, clipFile, variant] = process.argv.slice(2);
const clip = await readFile(clipFile);
let offset = 0;
while (offset < clip.length && clip.toString("ascii",offset+4,offset+8)!=="moof") {
  const size=clip.readUInt32BE(offset);
  assert(size>=8 && offset+size<=clip.length);
  offset+=size;
}
assert(offset>0 && offset<clip.length);
const playlist='#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:7\n#EXT-X-MAP:URI="init.mp4"\n#EXTINF:6.1,\nsegment.m4s\n#EXT-X-ENDLIST\n';
const assets = new Map([["/clip.mp4",clip],["/init.mp4",clip.subarray(0,offset)],["/segment.m4s",clip.subarray(offset)],["/list.m3u8",Buffer.from(playlist)]]);
const server = createServer((req,res)=>{
  const body=assets.get(req.url);
  if (!body) {res.writeHead(404).end();return;}
  const range=req.headers.range?.match(/^bytes=(\d+)-(\d*)$/);
  const start=Number(range?.[1]||0), end=range?.[2]?Math.min(Number(range[2]),body.length-1):body.length-1;
  if (start>end) {res.writeHead(416).end();return;}
  res.writeHead(range?206:200,{"Content-Type":req.url.endsWith(".m3u8")?"application/vnd.apple.mpegurl":"video/mp4","Content-Length":end-start+1,"Accept-Ranges":"bytes",...(range?{"Content-Range":`bytes ${start}-${end}/${body.length}`}:{})});
  res.end(req.method==="HEAD"?undefined:body.subarray(start,end+1));
});
server.listen(0,"127.0.0.1");await once(server,"listening");
const base="http://127.0.0.1:"+server.address().port;
const app=spawn(exe,["--relaxed"],{env:{...process.env,WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:"--remote-debugging-port=9338"},stdio:"inherit"});
const measurements=[];
try {
  let browser;
  for(let i=0;i<90 && !browser;i++){
    assert.equal(app.exitCode,null,"Installed application quit before opening its WebView");
    try {browser=await chromium.connectOverCDP("http://127.0.0.1:9338",{timeout:1000});} catch {await delay(350);}
  }
  assert(browser,"Installed WebView2 did not expose its test connection");
  const context=browser.contexts()[0];
  const page=context.pages()[0]||await context.waitForEvent("page");
  await page.waitForFunction(()=>!!window.__TAURI_INTERNALS__?.invoke);
  const code=`export const meta={id:"fixture.win-bench",name:"驗收片源",version:"1.0.0",protocol:1,allowInsecureHttp:true};
    export default()=>({catalog:{getCategories(){return [{id:"film",label:"影片"}]},list(){return {items:[{id:"mp4",title:"MP4 fixture"},{id:"hls",title:"HLS fixture"}]}}},
    media:{getDetail({id}){return {id,title:id,playlists:[{id:"main",episodes:[{id:"one",label:"驗收第一集",index:1}]}]}},
    resolvePlayback({mediaId}){return {streams:[mediaId==="hls"?{url:"${base}/list.m3u8",format:"hls"}:{url:"${base}/clip.mp4",format:"progressive"}]}}}})`;
  await page.evaluate(async code=>{
    localStorage.setItem("hpp.startPage",JSON.stringify("category"));
    localStorage.setItem("hpp.preferences",JSON.stringify({homeAutoPlay:false,autoNext:false}));
    await window.__TAURI_INTERNALS__.invoke("hpp_manage",{action:"import",params:{code}});
  }, code);
  for(const format of ["mp4","hls"]){
    await page.reload();
    const row=page.locator(".hg-film-row").filter({hasText:format.toUpperCase()+" fixture"});
    await row.waitFor();
    const categoryMs=Math.round(await page.evaluate(()=>performance.now()));
    await row.dblclick();
    const episode=page.getByRole("dialog").getByRole("button",{name:"驗收第一集",exact:true});
    await episode.waitFor();
    await page.evaluate(()=>{
      const start=performance.now();
      window.__frameTiming=new Promise(resolve=>document.addEventListener("playing",function playing(e){
        if(e.target instanceof HTMLVideoElement) {
          document.removeEventListener("playing",playing,true);
          e.target.requestVideoFrameCallback(()=>resolve(Math.round(performance.now()-start)));
        }
      },true));
    });
    await episode.click();
    await page.waitForFunction(()=>document.querySelector(".hg-watching video")?.currentTime>0);
    const firstFrameMs=await page.evaluate(()=>window.__frameTiming);
    measurements.push({variant,format,categoryMs,firstFrameMs});
  }
  console.log(JSON.stringify(measurements));
  if(process.env.GITHUB_STEP_SUMMARY)await appendFile(process.env.GITHUB_STEP_SUMMARY,'\nInstalled WebView2 local playback (ms)\n\n```json\n'+JSON.stringify(measurements,null,2)+'\n```\n');
} finally {
  if(app.pid && app.exitCode===null)try{execFileSync("taskkill",["/PID",String(app.pid),"/T","/F"],{stdio:"ignore"});}catch{}
  server.closeAllConnections();server.close();
}
