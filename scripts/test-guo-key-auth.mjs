// Synthetic HLS key authorization on the existing trusted local HTTPS fixture.
import assert from "node:assert/strict";
import AdmZip from "adm-zip";

export async function testGuoKeyAuth({dispatch, distributionBase: base, distributionFiles: files, distributionRequests: requests, report}) {
  const invoke = async (action, params) => {
    const r = await dispatch({action, params:{...params, requestId:crypto.randomUUID()}});
    assert.ok(r.ok, JSON.stringify(r)); return r.value;
  };
  const manifest = {id:"key-fixture", version:"1.0.0", name:"HLS key fixture", runtime:"js", api:1,
    adult:false, hosts:["127.0.0.1"], capabilities:["mediaAuth"], mediaAuthPaths:["/keyauth/allowed/"]};
  const archive = new AdmZip();
  const main = `
    let credential = "old";
    module.exports = {
      categories() { return []; }, catalogPage() { return {items:[]}; },
      detail(id) { return {drama:{id:host.dramaId(id),sourceId:id,title:id}, chapters:[{id:"1"}]}; },
      resolveMedia(task) {
        const title = task.dramaId.split(":")[1];
        const media = {url:${JSON.stringify(base)} + "/keyauth/" + title + ".m3u8"};
        if (title === "inline") media.hlsKey = Array.from(host.utf8Encode("inline0123456789"));
        return media;
      },
      mediaAuthorization() { return {header:"X-Own-Fixture", value:credential}; },
      rejectMediaAuthorization(url, rejected) { if (rejected === "old") credential = "new"; }
    }
  `;
  archive.addFile("manifest.json", Buffer.from(JSON.stringify(manifest)));
  archive.addFile("main.js", Buffer.from(main));
  files.set("/keyauth/module.zip", archive.toBuffer());
  const key = Buffer.from("fixture-16-bytes");
  files.set("/keyauth/allowed/key", (req, res) => {
    if (req.headers["x-own-fixture"] !== "new") { res.writeHead(401); return res.end(); }
    res.end(key);
  });
  files.set("/keyauth/allowed/redirect", (req, res) => {
    res.writeHead(302, {location:"/keyauth/elsewhere"}); res.end();
  });
  files.set("/keyauth/unlisted", key);
  for (const [kind, path] of [["ordinary","allowed/key"], ["redirect","allowed/redirect"], ["outside","unlisted"], ["inline","never-download-inline"]]) {
    files.set("/keyauth/" + kind + ".m3u8", '#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-KEY:METHOD=AES-128,URI="' +
      path + '"\n#EXTINF:1,\nsegment.ts\n#EXT-X-ENDLIST\n');
  }
  const preview = await invoke("distribution.preview", {locations:[base + "/keyauth/module.zip"]});
  assert.equal(preview.items[0].error, null, JSON.stringify(preview));
  const installed = await invoke("distribution.apply", {token:preview.token, selected:[preview.items[0].key]});
  assert.ok(installed.items[0].plugin, JSON.stringify(installed));
  const id = installed.items[0].plugin.meta.id;
  async function getKey(mediaId) {
    const prepared = await invoke("media.prepare",{id,args:{mediaId,episodeId:"1",reason:"play"}});
    try {
      const list = await (await fetch(prepared.url)).text();
      const match = /#EXT-X-KEY:[^\n]*URI="([^"]+)"/.exec(list);
      assert.ok(match, list);
      const response = await fetch(match[1]);
      return {status:response.status, body:Buffer.from(await response.arrayBuffer())};
    } finally { await invoke("media.release",{sessionId:prepared.sessionId}); }
  }
  const ok = await getKey("ordinary");
  assert.equal(ok.status, 200, ok.body.toString()); assert.deepEqual(ok.body, key);
  assert.deepEqual(requests.filter(r=>r.path === "/keyauth/allowed/key").map(r=>r.headers["x-own-fixture"]),["old","new"]);
  assert.deepEqual((await getKey("outside")).body, key);
  assert.equal(requests.find(r=>r.path === "/keyauth/unlisted").headers["x-own-fixture"], undefined);
  const inline = await getKey("inline");
  assert.equal(inline.body.toString(), "inline0123456789");
  assert.ok(!requests.some(r=>r.path === "/keyauth/never-download-inline"));
  const display = await invoke("call", {id,method:"media.resolvePlayback",args:{mediaId:"inline",episodeId:"1"}});
  assert.ok(!JSON.stringify(display).includes("guoHlsKey"));
  assert.notEqual((await getKey("redirect")).status, 200);
  assert.ok(!requests.some(r=>r.path === "/keyauth/elsewhere"));
  report.passed.push("Guo HLS key authorization used its owning module and path, retried one rejected credential, and did not forward credentials on redirect or to an unlisted path. The selected stream’s inline AES-128 key stayed within the media session and required no upstream key download.");
}
