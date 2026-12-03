// Compare the production grouping function on identical hits. Run from the repo root.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transform } from "esbuild";

const path = "src/plugins/searchModel.ts";
async function load(text) {
  const { code } = await transform(text, { loader: "ts", format: "esm" });
  return (await import("data:text/javascript;base64," + Buffer.from(code).toString("base64"))).mergeSearch;
}
// git show 8dddc75:src/plugins/searchModel.ts > /tmp/search-base.ts
const baseline = await load(readFileSync(process.argv[2], "utf8"));
const candidate = await load(readFileSync(path, "utf8"));
const median = values => values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)];
for (const [size, sameTitle] of [[40, false], [400, false], [2000, false], [2000, true]]) {
  // Four sources, overlapping titles, inconsistent metadata and repeated hits.
  const hits = Array.from({ length: size }, (_, i) => {
    const source = Math.floor(i / (size / 4)), work = i % (size / 4);
    const title = sameTitle ? "同一片名" : source % 2 ? `片 名：${work}` : `片名 ${work}`;
    return { pluginId: String(source), item: { id: String(work), title,
      year: i % 5 ? 2000 + ((work + source % 2) % 10) : undefined,
      type: i % 3 ? "movie" : undefined } };
  });
  hits.push(hits[0], hits[1]);
  assert.deepEqual(candidate(hits), baseline(hits));
  const times = { baseline: [], candidate: [] };
  // Warm both functions, then alternate order and take seven paired samples.
  for (let i = -2; i < 7; i++) {
    for (const name of i % 2 ? ["baseline", "candidate"] : ["candidate", "baseline"]) {
      const fn = name === "baseline" ? baseline : candidate;
      const start = performance.now();
      for (let j = 0; j < 5; j++) fn(hits);
      if (i >= 0) times[name].push((performance.now() - start) / 5);
    }
  }
  console.log(JSON.stringify({sameTitle, hits:hits.length, groups:baseline(hits).length,
    baselineMs:median(times.baseline), candidateMs:median(times.candidate)}));
}
