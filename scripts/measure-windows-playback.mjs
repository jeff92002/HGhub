// Exercise the installed binary on the disposable Windows runner with local, generated media.
import { join } from "node:path";
import { createInterface } from "node:readline";
import { createServer } from "node:http";
import { spawn, execFile } from "node:child_process";
import { readFile, appendFile } from "node:fs/promises";
import { once } from "node:events";
import assert from "node:assert/strict";
import { promisify } from "node:util";
const execute = promisify(execFile);
assert.equal(process.env.RUNNER_ENVIRONMENT, "github-hosted", "Windows measurement needs a disposable hosted runner");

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
const data = join(process.env.APPDATA, "com.hghub.player", "hpp");
const host = join(process.env.CARGO_TARGET_DIR || "src-tauri/crates/hpp/target", "debug/examples/dev_host.exe");
const identifier = "fixture.win-bench";
async function manage(action, params) {
  const process = spawn(host, [data, "--relaxed"], {stdio:["pipe", "pipe", "inherit"]});
  const lines = createInterface({input:process.stdout});
  try {
    for await (const line of lines) {
      const message = JSON.parse(line);
      if (message.ready) process.stdin.write(JSON.stringify({id:1, action, params}) + "\n");
      else {
        assert(message.ok, JSON.stringify(message));
        return;
      }
    }
    throw new Error("Fixture host closed before replying to " + action);
  } finally {
    lines.close();
    process.stdin.end();
  }
}
const measurements = [];
try {
  for (const format of ["mp4", "hls"]) {
    const stream = format === "mp4" ? {url:base+"/clip.mp4", format:"progressive"} : {url:base+"/list.m3u8", format:"hls"};
    const code = `export const meta={id:"${identifier}",name:"Windows playback fixture",version:"1.0.0",protocol:1,allowInsecureHttp:true};
      export default()=>({feed:{list(){return {items:[{id:"${format}",title:"Original test clip"}]}}},
      media:{getDetail({id}){return {id,title:id,playlists:[{id:"main",episodes:[{id:"one",label:"Episode",index:1}]}]}},
      resolvePlayback(){return {streams:[${JSON.stringify(stream)}]}}}})`;
    await manage("import", {code});
    try {
      const {stdout, stderr} = await execute("powershell.exe", ["-NoProfile","-File","scripts/time-windows-frame.ps1","-Executable",exe], {timeout:55000});
      if (stderr.trim()) console.log(stderr.trim());
      const launchToFrameMs = Number(stdout.trim());
      assert(launchToFrameMs > 0 && Number.isFinite(launchToFrameMs));
      measurements.push({variant, format, launchToFrameMs});
      console.log(JSON.stringify(measurements.at(-1)));
    } finally {
      await manage("remove", {id:identifier});
    }
  }
  if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY, "\nInstalled app launch including manual playback click to first visible local video frame (ms)\n\n"+JSON.stringify(measurements)+"\n");
} finally {
  server.closeAllConnections();
  server.close();
}
