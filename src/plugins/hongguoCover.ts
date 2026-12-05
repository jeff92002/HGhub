import type {ImageRef} from './protocol';

// Guo's cover client asks the CDN for common image formats using the source origin.
export function hongguoAsset(ref: ImageRef): ImageRef {
  const asset = typeof ref === "string" ? {url: ref} : ref;
  const headers: Record<string, string> = {
    accept: "image/webp,image/jpeg,image/png,image/gif,*/*;q=0.5",
    referer: "https://hongguoduanju.com/",
  };
  for (const [name, value] of Object.entries(asset.headers || {})) headers[name.toLowerCase()] = value;
  return {...asset, headers};
}

// Only URLs issued by the local media broker reach this decoder.
const MAX_BYTES = 8 * 1024 * 1024;
const MAX_PIXELS = 8 * 1024 * 1024;
const MAX_CACHE = 16 * 1024 * 1024;
type Cover = {blob: Blob; address?: string; users: number; cached: boolean};
const completed = new Map<string, Cover>();
// A mounted row already owns these blobs; keep them discoverable even if the LRU fills.
const displayed = new Map<string, Cover>();
const pending = new Map<string, Promise<Cover>>();
let cacheBytes = 0;
// Overlap network reads while keeping memory and concurrent conversions bounded.
const lanes: Promise<unknown>[] = [Promise.resolve(), Promise.resolve()];
let nextLane = 0;

function checkDimensions(bytes: Uint8Array) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const tag = (at: number) => String.fromCharCode(...bytes.subarray(at, at + 4));
  if (bytes.length < 20 || tag(4) !== 'ftyp') throw Error('Unrecognised cover');
  let found = false;
  function boxes(from: number, end: number, level: number) {
    for (let i = from; i + 8 <= end;) {
      const size = view.getUint32(i) || end - i, type = tag(i + 4);
      if (size < 8 || size > end - i) throw Error('Invalid cover box');
      if (type === ['meta', 'iprp', 'ipco'][level]) {
        boxes(i + (level === 0 ? 12 : 8), i + size, level + 1);
      } else if (level === 3 && type === 'ispe') {
        if (size < 20) throw Error('Invalid cover dimensions');
        const width = view.getUint32(i + 12), height = view.getUint32(i + 16);
        if (!width || !height || width > 8192 || height > 8192 || width * height > MAX_PIXELS) throw Error('Cover too large');
        found = true;
      }
      i += size;
    }
  }
  boxes(0, bytes.length, 0);
  if (!found) throw Error('Missing cover dimensions');
}

async function readCover(url: string): Promise<Blob> {
  const response = await fetch(url, { credentials: 'omit', redirect: 'error' });
  if (!response.ok || !response.body) throw Error('Cover unavailable');
  if (Number(response.headers.get('content-length')) > MAX_BYTES) {
    await response.body.cancel();
    throw Error('Cover too large');
  }
  const reader = response.body.getReader();
  const chunks: ArrayBuffer[] = [];
  let size = 0;
  try {
    while (true) {
      const {done, value} = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > MAX_BYTES) { await reader.cancel(); throw Error('Cover too large'); }
      chunks.push(value.slice().buffer);
    }
  } finally { reader.releaseLock(); }
  const input = new Blob(chunks);
  const bytes = new Uint8Array(await input.arrayBuffer());
  const tag = (offset: number) => String.fromCharCode(...bytes.subarray(offset, offset + 4));
  if (tag(4) !== 'ftyp' || ['avif', 'avis'].includes(tag(8))) {
    // Only the image element receives these blobs. Reject error pages and unknown file formats.
    let mime: string;
    if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) mime = 'image/jpeg';
    else if (bytes[0] === 0x89 && tag(1).startsWith('PNG')) mime = 'image/png';
    else if (tag(0) === 'RIFF' && tag(8) === 'WEBP') mime = 'image/webp';
    else if (tag(0) === 'GIF8') mime = 'image/gif';
    else if (tag(4) === 'ftyp') mime = 'image/avif';
    else {
      const originalType = response.headers.get('content-type')?.split(';')[0];
      if (!originalType?.startsWith('image/')) throw Error('Unknown cover format');
      mime = originalType;
    }
    return input.slice(0, input.size, mime);
  }
  checkDimensions(bytes);
  const {heicTo} = await import('heic-to/csp');
  return heicTo({blob: input, type: 'image/jpeg', quality: 0.87});
}

async function decodedCover(url: string): Promise<Cover> {
  const target = new URL(url);
  if (target.origin !== 'http://127.0.0.1:' + target.port || target.username || target.password ||
      !/^\/hpp\/[a-f0-9-]{36}\/\d+$/.test(target.pathname)) throw Error('Invalid cover session');
  const cached = completed.get(url);
  if (cached) {
    completed.delete(url); completed.set(url, cached);
    return cached;
  }
  const visible = displayed.get(url);
  if (visible) return visible;
  const existing = pending.get(url);
  if (existing) return existing;
  const lane = nextLane++ % lanes.length;
  const read = lanes[lane].then(() => {
    if (pending.get(url) !== job) throw Error('Cover session released');
    return readCover(url);
  });
  lanes[lane] = read.catch(() => {});
  const job: Promise<Cover> = read.then(blob => {
    if (pending.get(url) !== job) throw Error('Cover session released');
    const cover: Cover = {blob, users: 0, cached: false};
    if (blob.size <= MAX_CACHE) {
      while (completed.size >= 128 || cacheBytes + blob.size > MAX_CACHE) {
        const oldest = completed.entries().next().value!;
        evict(oldest[0], oldest[1]);
      }
      cover.cached = true;
      completed.set(url, cover); cacheBytes += blob.size;
    }
    return cover;
  }).finally(() => { if (pending.get(url) === job) pending.delete(url); });
  pending.set(url, job);
  return job;
}

function disposeIfUnused(cover: Cover) {
  if (!cover.cached && !cover.users && cover.address) {
    URL.revokeObjectURL(cover.address);
    cover.address = undefined;
  }
}

function evict(key: string, cover: Cover) {
  completed.delete(key);
  cacheBytes -= cover.blob.size;
  cover.cached = false;
  disposeIfUnused(cover);
}

// A stable object URL lets the WebView reuse its decoded bitmap for a second view.
// A still-visible image can outlive its cache entry until its consumer lets go.
export async function acquireCover(url: string) {
  const cover = await decodedCover(url);
  const address = cover.address ??= URL.createObjectURL(cover.blob);
  cover.users++;
  if (cover.cached) displayed.set(url, cover);
  return {address, release() {
    cover.users--;
    if (!cover.users && displayed.get(url) === cover) displayed.delete(url);
    disposeIfUnused(cover);
  }};
}

export function forgetCoverSession(sessionId: string) {
  const segment = '/hpp/' + sessionId + '/';
  for (const [key, value] of completed) if (key.includes(segment)) {
    evict(key, value);
  }
  for (const key of displayed.keys()) if (key.includes(segment)) displayed.delete(key);
  for (const key of pending.keys()) if (key.includes(segment)) pending.delete(key);
}
