// Usage: node scripts/bench-website-source.mjs [baseline-template.js] [candidate-template.js]
// HPP_DEV_HOST selects the candidate host. HPP_BASE_HOST may select a different host for the first template.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:https";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { createInterface } from "node:readline";
import { once } from "node:events";

const files = process.argv.slice(2);
if (!files.length) files.push("src/plugins/websiteSourcePlugin.js");
const templates = await Promise.all(files.map(file => readFile(file, "utf8")));
const root = await mkdtemp(join(tmpdir(), "hghub-site-bench-"));
const executable = process.env.HPP_DEV_HOST || resolve("src-tauri/crates/hpp/target/debug/examples/dev_host" + (process.platform === "win32" ? ".exe" : ""));
const clients = [], hosts = [], fixture = join(root, "0");
const median = a => Number(a.toSorted((x,y) => x-y)[Math.floor(a.length / 2)].toFixed(2));
let server;
try {
  for (const i of templates.keys()) {
    const path = i === 0 ? process.env.HPP_BASE_HOST || executable : executable;
    const host = spawn(path, [join(root, String(i)), "--relaxed", ...(i === 0 ? ["--fixture-tls"] : [])],
      {env: {...process.env, SSL_CERT_FILE:join(fixture, "fixture-cert.pem")}, stdio:["pipe","pipe","inherit"]});
    hosts.push(host);
    const lines = createInterface({input:host.stdout})[Symbol.asyncIterator]();
    assert.equal(JSON.parse((await lines.next()).value).ready, true);
    let serial = 0;
    clients.push(async (action, params) => {
      host.stdin.write(JSON.stringify({id:++serial,action,params}) + "\n");
      const reply = JSON.parse((await lines.next()).value);
      assert.ok(reply.ok, JSON.stringify(reply.error));
      return reply.value;
    });
  }
  server = createServer({key:await readFile(join(fixture,"fixture-key.pem")),cert:await readFile(join(fixture,"fixture-cert.pem"))}, (req,res) => {
    const url = new URL(req.url, "https://localhost");
    const count = Number(url.pathname.split("/").at(-1));
    res.writeHead(200,{"content-type":"text/html; charset=utf-8"});
    if (url.pathname.startsWith("/index/")) res.end(Array.from({length:count}, (_,i) => `<article><a href="/video/${i}">Film ${i}</a></article>`).join(""));
    else res.end('<title>A title</title><video title="Episode" src="/video.mp4"></video>');
  });
  server.listen(0,"127.0.0.1"); await once(server, "listening");
  const base = "https://127.0.0.1:" + server.address().port;
  const samples = 7;
  for (const links of [0, 1, 192]) {
    const results = templates.map(() => ({firstList:[], firstDetail:[], firstPlay:[], firstRoute:[], list:[],detail:[],play:[]}));
    for (let run = 0; run < samples; run++) {
      // Alternate order to reduce time/order bias. A new ID gives each run a cold plugin/HTTP cache.
      for (const i of templates.keys()) {
        const t = (i + run) % templates.length, id = `bench.${links}.${run}.${t}`;
        const command = clients[t];
        const source = links ? base + "/index/" + links : base + "/video.mp4";
        const code = 'export const meta=' + JSON.stringify({id,name:"benchmark",version:"1.0.0",protocol:1}) + ';\nconst entryUrl=' + JSON.stringify(source) + ';\n' + templates[t];
        await command("import", {code});
        const call = async (method,args,measure) => {
          const start = performance.now();
          const response = await command("call",{id, method, args, requestId:crypto.randomUUID()});
          if (measure) results[t][measure].push(performance.now() - start);
          return response;
        };
        const args = {categoryId:"videos",limit:20};
        const start = performance.now();
        const items = await call("catalog.list",args,"firstList");
        const mediaId = items.items[0].id;
        assert.equal(items.items[0].title,links ? "Film 0" : "video.mp4");
        const detail = await call("media.getDetail",{id:mediaId},"firstDetail");
        const media = {mediaId,episodeId:detail.playlists[0].episodes[0].id,reason:"play",codecs:["h264"]};
        const firstPlayback = await call("media.resolvePlayback",media,"firstPlay");
        results[t].firstRoute.push(performance.now() - start);
        assert.equal(firstPlayback.streams[0].url,base+"/video.mp4");
        const list = await call("catalog.list",args,"list");
        assert.deepEqual(list,items);
        assert.deepEqual(await call("media.getDetail",{id:mediaId},"detail"),detail);
        assert.equal((await call("media.resolvePlayback",media,"play")).streams[0].url,base+"/video.mp4");
        await command("remove",{id});
      }
    }
    console.log(JSON.stringify({links,samples, unit:"median ms per native IPC call; cold catalog → detail → URL resolution (firstRoute), warmed list/detail/play", results:results.map((r,i) => ({template:files[i], ...Object.fromEntries(Object.entries(r).map(([k,v])=>[k,median(v)]))}))}));
  }
} finally {
  if (server) {server.closeAllConnections(); server.close();}
  for (const host of hosts) { host.stdin.end(); host.kill(); }
  await rm(root,{recursive:true,force:true});
}
