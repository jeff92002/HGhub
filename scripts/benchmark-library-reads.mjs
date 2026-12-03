// Usage: node scripts/benchmark-library-reads.mjs <dev_host> [other-dev_host]
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { once } from "node:events";
import { performance } from "node:perf_hooks";

const hosts = process.argv.slice(2);
assert.ok(hosts.length, "Pass one or more compiled HPP dev_host executable paths");
const pluginId = "fixture.library";
const key = (...ids) => JSON.stringify(ids);
async function run(host, root, mediaId) {
  const child = spawn(resolve(host), [root], {stdio: ["pipe", "pipe", "inherit"]});
  const lines = createInterface({input: child.stdout})[Symbol.asyncIterator]();
  const closed = once(child, "close");
  async function call(action, params) {
    child.stdin.write(JSON.stringify({id:1, action, params}) + "\n");
    const reply = JSON.parse((await lines.next()).value);
    assert.ok(reply.ok, JSON.stringify(reply.error));
    return reply.value;
  }
  try {
    assert.equal(JSON.parse((await lines.next()).value).ready, true);
    for (const action of ["library.get", "library.progress.get"]) {
      const params = {pluginId, mediaId, playlistId:"main", episodeId:"first"};
      const times = [];
      for (let i = 0; i < 56; i++) {
        const start = performance.now();
        const value = await call(action, params);
        const elapsed = performance.now() - start;
        assert.equal(value.mediaId, mediaId);
        assert.equal(action === "library.get" ? value.favorite : value.positionSec, action === "library.get" ? true : 24);
        if (i >= 5) times.push(elapsed);
      }
      times.sort((a,b) => a-b);
      console.log(JSON.stringify({host, action, medianMs:times[25], p95Ms:times[48], samples:times.length}));
    }
  } finally {
    child.stdin.end();
    await closed;
  }
}

for (const entries of [1, 1000, 4000]) {
  const root = await mkdtemp(join(tmpdir(), "hghub-library-read-"));
  try {
    // Use the persisted library shape. File generation and host startup are untimed.
    const data = {entries:{}, progress:{}};
    for (let i = 0; i < entries; i++) {
      const mediaId = "film-" + i;
      const lastProgress = {pluginId, mediaId, playlistId:"main", episodeId:"first", positionSec:24, at:1};
      data.entries[key(pluginId,mediaId)] = {pluginId, mediaId, favorite:true, tracking:false, updatedAt:1, item:{id:mediaId,title:"測試影片 " + i}, lastProgress};
      data.progress[key(pluginId,mediaId,"main","first")] = lastProgress;
    }
    await writeFile(join(root, "library.json"), JSON.stringify(data));
    console.log(JSON.stringify({entries, progressRecords:entries}));
    for (const host of hosts) await run(host, root, "film-" + Math.floor(entries / 2));
  } finally {
    await rm(root, {recursive:true,force:true});
  }
}
