import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";

export async function testHongguoCovers({page, invoke, dispatch, files, requests, distributionBase, report}) {
  const bytes = await readFile(new URL("../tests/fixtures/hongguo-cover.heic", import.meta.url));
  const png = Buffer.from(await page.evaluate(async () => {
    const canvas = document.createElement('canvas');
    canvas.width = 240; canvas.height = 320;
    return canvas.toDataURL().split(',')[1];
  }), 'base64');
  for (const [path, content] of [['/cover/a.heic', bytes], ['/cover/b', bytes], ['/cover/disguised.heic', png]]) {
    files.set(path, (req, res) => {
      if (new URL(req.url, distributionBase).searchParams.get('signature') !== 'fixture' ||
          req.headers.referer !== 'https://hongguoduanju.com/' || !req.headers.accept?.includes('image/webp')) {
        res.writeHead(403); return res.end();
      }
      res.writeHead(200, {'Content-Type': 'application/octet-stream'});
      res.end(content);
    });
  }
  const urls = ['/cover/a.heic', '/cover/b', '/cover/disguised.heic'].map(path => distributionBase + path + '?signature=fixture');
  await page.evaluate(async urls => {
    const {mount} = await import('/tests/fixtures/hongguo-cards.tsx');
    window.coverTest = mount();
    window.coverTest.show(urls.slice(0, 2));
  }, urls);
  const ready = n => page.waitForFunction(n => {
    const images = [...document.querySelectorAll('#cover-test img')];
    return images.length === n && images.every(img => img.naturalWidth === 240 && img.naturalHeight === 320);
  }, n, {timeout: 20000});
  try {
    await ready(2);
    const first = await page.locator('#cover-test img').evaluateAll(imgs => imgs.map(i => i.src));
    await page.evaluate(urls => window.coverTest.show(urls), urls);
    await ready(3);
    assert.deepEqual(await page.locator('#cover-test img').evaluateAll(imgs => imgs.slice(0,2).map(i => i.src)), first);
    for (const path of ['/cover/a.heic', '/cover/b', '/cover/disguised.heic']) {
      assert.equal(requests.filter(r => r.path === path).length, 1, path);
    }
    const asset = {url: urls[0], headers: {referer: 'https://hongguoduanju.com/', accept: 'image/webp'}};
    const {sessionId, urls: [broker]} = await invoke('assets.prepare', {id: 'guo.hongguo', assets: [asset]});
    try {
      const foreign = await dispatch({action:'assets.prepare', params:{id:'fixture.local', assets:[asset], sessionId}});
      assert.equal(foreign.ok, false);
      const metrics = await page.evaluate(async url => {
        const {acquireCover, forgetCoverSession} = await import('/src/plugins/hongguoCover.ts');
        const native = new Image();
        native.src = url;
        const nativeReadable = await native.decode().then(() => true, () => false);
        async function display() {
          const start = performance.now();
          const image = new Image();
          const cover = await acquireCover(url);
          try {
            image.src = cover.address;
            await image.decode();
            if (image.naturalWidth !== 240) throw Error('Wrong cover width');
            return performance.now() - start;
          } finally { cover.release(); }
        }
        const cold = [], warm = [];
        const session = new URL(url).pathname.split('/')[2];
        for (let i = 0; i < 7; i++) {
          forgetCoverSession(session);
          cold.push(await display());
          warm.push(await display());
        }
        forgetCoverSession(session);
        const median = values => values.sort((a, b) => a - b)[3];
        return {nativeReadable, coldMedianMs:median(cold), cachedMedianMs:median(warm)};
      }, broker + '#hongguo-cover');
      report.hongguoCover = metrics;
    } finally { await invoke('media.release', {sessionId}); }
    report.passed.push("Protected Hongguo HEIC, extensionless HEIC and a PNG with a HEIC file name render in actual cards. Appending one downloads one new image and preserves the first two.");
  } finally { await page.evaluate(() => window.coverTest.close()); }
}
