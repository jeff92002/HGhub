// Exercise the upstream format over the same local TLS distribution server as ZIP import.
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";

export async function testGuoCatalog({invoke, files, requests, distributionBase, moduleCode}) {
  const request = (action, params) => invoke(action, {...params, requestId:randomUUID()});
  const dir = "/mirror";
  const index = dir + "/guoapp-modules/index/main/index.json";
  const modulePath = (id, version) => dir + "/fixtures/" + id + "/v" + version;
  const hash = value => createHash("sha256").update(value).digest("hex");
  const install = (preview, selected) => request("distribution.apply", {
    token: preview.token, selected, allowDowngrade: false, installOnly: true
  });
  const moduleId = "catalog-fixture";
  const pluginId = "guo." + moduleId;
  const indexUrl = distributionBase + index;
  function entry(id, version, manifestId = id, manifestVersion = version) {
    const raw = JSON.stringify({id: manifestId, version: manifestVersion, api: 1, adult: false, runtime: "js",
      name: "目錄測試", capabilities: ["search"], hosts: ["127.0.0.1"]});
    const path = modulePath(id, version);
    files.set(path + "/manifest.json", raw);
    files.set(path + "/main.js", moduleCode);
    return {id, version, adult: false, name: "目錄測試", api: 1, repo: "fixtures/" + id,
      tag: "v" + version, sha256: {"manifest.json": hash(raw), "main.js": hash(moduleCode)}};
  }
  function publish(entries) {
    files.set(index, JSON.stringify({format: 1, modules: entries}));
  }
  const initial = entry(moduleId, "1.0.0");
  const other = entry("unselected", "1.0.0");
  publish([initial, other]);
  const before = requests.length;
  const preview = await request("distribution.preview", {locations:[indexUrl]});
  assert.equal(preview.items.length, 2);
  assert.equal(preview.subscriptions[0].location, indexUrl);
  assert.deepEqual(requests.slice(before).map(r => r.path), [index]);
  const selected = preview.items.find(i => i.id === pluginId);
  const report = await install(preview, [selected.key]);
  assert.equal(report.items[0].plugin.meta.version, "1.0.0");
  assert.equal(report.items[0].plugin.origin.manifest, indexUrl);
  assert.ok(requests.slice(before).every(r => !r.path.includes("/unselected/")));

  const check = () => request("updates.check", {ids: [pluginId]});
  for (const [published, damaged, message] of [
    [entry(moduleId, "1.0.1"), "manifest.json", /SHA-256/],
    [entry(moduleId, "1.0.2"), "main.js", /SHA-256/],
    [entry(moduleId, "1.0.3", "unexpected"), null, /ID/],
    [entry(moduleId, "1.0.4", moduleId, "1.2.3"), null, /版本/],
  ]) {
    if (damaged) files.set(modulePath(moduleId,published.version) + "/" + damaged, "tampered");
    publish([published]);
    const failed = await check();
    assert.equal(failed.statuses[0].status, "failed");
    assert.match(failed.statuses[0].error.message, message);
    assert.equal(failed.preview.items.length, 0);
  }
  publish([entry(moduleId, "1.0.5")]);
  const update = await check();
  assert.equal(update.statuses[0].status, "available");
  assert.equal(update.preview.items[0].installedVersion, "1.0.0");
  const updated = await install(update.preview, [update.preview.items[0].key]);
  assert.equal(updated.items[0].plugin.meta.version, "1.0.5");
  assert.equal(updated.items[0].plugin.enabled, false);
  assert.equal((await check()).statuses[0].status, "current");
}
