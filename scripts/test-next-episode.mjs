import assert from 'node:assert/strict';
import { build } from 'esbuild';
const bundle = await build({ stdin: {contents: 'export * from "./src/plugins/nextEpisode"; export * from "./src/plugins/episodePage";', resolveDir: process.cwd()}, bundle: true, write: false, format: 'esm', platform: 'node' });
const { NextEpisode, appendEpisodePage } = await import(`data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString('base64')}`);
const deferred = () => { let resolve; const promise = new Promise(r => { resolve = r; }); return { promise, resolve }; };
const media = id => ({ sessionId: id, playback: {}, choices: {} });
let now = 1000, calls = 0, warm = [], released = [], cancelled = [];
let pending = deferred();
const next = new NextEpisode({ prepare: () => { calls++; return pending.promise; }, cancel: id => cancelled.push(id),
  release: id => released.push(id), warm: async value => { warm.push(value.sessionId); return true; }, stopWarm() {}, activate: async () => {} }, () => now);
next.offer('episode-2', {}); next.offer('episode-2', {});
const claimed = next.take('episode-2');
pending.resolve(media('one'));
assert.equal((await claimed).sessionId, 'one');
assert.equal(calls, 1); assert.deepEqual(warm, []); // In-flight promotion never starts speculative bytes.
next.clear(); assert.deepEqual(released, []); // Ownership moved to foreground.
pending = deferred(); next.offer('episode-3', {}); next.clear(); pending.resolve(media('late'));
await Promise.resolve(); await Promise.resolve(); assert.ok(released.includes('late'));
pending = deferred(); next.offer('episode-4', {}); pending.resolve(media('expired')); await Promise.resolve();
now += 100_000; assert.equal(await next.take('episode-4'), undefined); assert.ok(released.includes('expired'));
pending = deferred(); next.offer('episode-5', {}); const switched = next.take('episode-5'); next.clear(); pending.resolve(media('cancelled'));
assert.equal(await switched, undefined); assert.ok(released.includes('cancelled'));
assert.ok(cancelled.length >= 2);
const activation = deferred();
const duringActivation = new NextEpisode({ prepare: async () => media('activating'), cancel() {},
  release: id => released.push(id), warm: async () => true, stopWarm() {}, activate: () => activation.promise });
duringActivation.offer('a', {});
const adoption = duringActivation.take('a'); await Promise.resolve(); await Promise.resolve();
duringActivation.clear(); activation.resolve();
assert.equal(await adoption, undefined); assert.equal(released.filter(id => id === 'activating').length, 1, 'release the cancelled session exactly once');

let warmCalls = 0, warmSignal;
const warmGate = deferred();
const interrupted = new NextEpisode({ prepare: async () => media('warm'), cancel() {}, release() {},
  warm: async (_media, params, signal) => { assert.equal(params.episode, 'next'); warmCalls++; warmSignal = signal; await warmGate.promise; return false; },
  stopWarm() {}, activate: async () => {} }, () => now);
interrupted.offer('next', { episode: 'next' }); await Promise.resolve();
interrupted.stopWarm(); assert.equal(warmSignal.aborted, true); warmGate.resolve();
for (let i = 0; i < 4; i++) await Promise.resolve();
for (let i = 0; i < 6; i++) {
  now += 11_000; interrupted.offer('next', { episode: 'next' });
  for (let j = 0; j < 4; j++) await Promise.resolve();
}
assert.equal(warmCalls, 3, 'interrupted warmups have a bounded retry budget');
interrupted.clear(); assert.equal(warmSignal.aborted, true);
console.log('Next episode: reuse, expiry, cancellation during preparation/activation/warmup and bounded retries passed.');

const episodes = (...ids) => ids.map(id => ({ id }));
const firstPage = {id: 'season', episodes: episodes('a', 'b'), next: 'two'};
const pageTwo = {items: episodes('b', 'c', 'c', 'd'), next: 'three'};
const merged = appendEpisodePage(firstPage, 'two', pageTwo);
assert.deepEqual(merged.episodes, episodes('a', 'b', 'c', 'd'));
assert.deepEqual(firstPage.episodes, episodes('a', 'b'), 'the input snapshot stays unchanged');
assert.equal(appendEpisodePage(merged, 'two', pageTwo), merged, 'a late prefetch cannot apply the same cursor twice');
assert.equal(appendEpisodePage(merged, 'three', {items: [], next: 'three'}).next, null, 'a repeated cursor ends pagination');
assert.deepEqual(appendEpisodePage(merged, 'three', {items: [], next: 'four'}).next, 'four');
for (const items of [episodes('b', 'c'), episodes('c', 'e'), []]) {
  const cycle = appendEpisodePage(merged, 'three', {items, next: 'two'});
  assert.equal(cycle.next, null, 'A → B → A must stop even when B returns new episodes');
  assert.deepEqual(cycle.episodes.map(ep => ep.id), [...new Set([...merged.episodes, ...items].map(ep => ep.id))]);
  assert.equal(appendEpisodePage(cycle, 'two', pageTwo), cycle, 'a stale response cannot reopen a finished chain');
}
const independent = appendEpisodePage({...firstPage, next: 'three'}, 'three', {items: [], next: 'two'});
assert.equal(independent.next, 'two', 'a fresh detail response may reuse cursors from a previous chain');
console.log('Episode pages: duplicate IDs, replayed responses, repeated cursors and empty pages passed.');

if (process.argv.includes('--benchmark-pages')) {
  // The v0.0.23 manual-load path scanned the entire existing episode list for each new episode.
  const baseline = (list, cursor, page) => ({ ...list, next: page.next,
    episodes: [...list.episodes, ...page.items.filter(e => !list.episodes.some(old => old.id === e.id))] });
  for (const count of [50, 1000, 10000]) {
    const rows = Array.from({length: count + 100}, (_, i) => ({id: String(i), index: i + 1}));
    const list = {id: 'series', episodes: rows.slice(0, count), next: 'more'};
    const input = {items: rows.slice(count), next: null};
    assert.deepEqual(baseline(list, 'more', input), appendEpisodePage(list, 'more', input));
    const times = [[], []], rounds = 11, repeat = 20, methods = [baseline, appendEpisodePage];
    for (let round = -2; round < rounds; round++) {
      for (const index of round % 2 === 0 ? [0, 1] : [1, 0]) {
        const start = performance.now();
        for (let j = 0; j < repeat; j++) assert.equal(methods[index](list, 'more', input).episodes.length, count + 100);
        if (round >= 0) times[index].push((performance.now() - start) / repeat);
      }
    }
    const [before, after] = times.map(values => values.sort((a, b) => a - b)[Math.floor(rounds / 2)]);
    console.log(`Merge ${count} + 100 episodes, median ms: ${before.toFixed(3)} before, ${after.toFixed(3)} after (${(before / after).toFixed(1)}x)`);
  }
}
