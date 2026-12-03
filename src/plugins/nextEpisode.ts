import type { PreparedMedia } from './client';

type Entry = {
  key: string; requestId: string; result?: PreparedMedia; expires: number;
  claimed: boolean; promise: Promise<PreparedMedia | undefined>;
  params: Record<string, unknown>; warmAbort?: AbortController; warming?: Promise<void>;
  warmAttempts: number; warmAfter: number; warmed: boolean;
};
export interface PreparationTransport {
  prepare: (params: Record<string, unknown>, requestId: string) => Promise<PreparedMedia>;
  cancel: (requestId: string) => void;
  release: (sessionId: string) => void;
  warm: (media: PreparedMedia, params: Record<string, unknown>, signal: AbortSignal) => Promise<boolean>;
  stopWarm: (sessionId: string) => void;
  activate: (sessionId: string) => Promise<unknown>;
}

/** One speculative episode, with ownership transferred (never copied) on selection. */
export class NextEpisode {
  private next?: Entry;
  constructor(private transport: PreparationTransport, private now = Date.now) {}
  offer(key: string, params: Record<string, unknown>, nearEnd = false) {
    if (this.next?.key === key && !this.next.claimed && (!nearEnd || this.next.expires > this.now() + 5000)) {
      this.warm(this.next); return;
    }
    this.clear();
    const entry: Entry = { key, requestId: crypto.randomUUID(), expires: this.now() + 90_000,
      claimed: false, params, warmAttempts: 0, warmAfter: 0, warmed: false,
      promise: Promise.resolve(undefined) };
    this.next = entry;
    entry.promise = this.transport.prepare(params, entry.requestId).then(media => {
      if (this.next !== entry) { this.transport.release(media.sessionId); return undefined; }
      entry.result = media;
      entry.expires = Math.min(this.now() + 90_000, media.playback.expiresAt ?? Infinity);
      this.warm(entry);
      return media;
    }, () => undefined); // Speculative failures never open auth/selection UI.
  }
  private warm(entry: Entry) {
    if (!entry.result || entry.claimed || entry.warmed || entry.warming ||
      entry.warmAttempts >= 3 || entry.warmAfter > this.now() || entry.expires <= this.now() + 5000) return;
    const abort = new AbortController(); entry.warmAbort = abort; entry.warmAttempts++;
    entry.warming = this.transport.warm(entry.result, entry.params, abort.signal).then(ok => {
      if (!abort.signal.aborted) entry.warmed = ok;
    }, () => {}).finally(() => { entry.warming = undefined; entry.warmAfter = this.now() + 10_000; });
  }
  async take(key: string): Promise<PreparedMedia | undefined> {
    const entry = this.next;
    if (!entry || entry.claimed || entry.key !== key) { this.clear(); return undefined; }
    entry.claimed = true;
    const result = await entry.promise;
    if (this.next !== entry) return undefined;
    if (!result) { this.next = undefined; return undefined; }
    entry.warmAbort?.abort(); this.transport.stopWarm(result.sessionId);
    if (entry.expires <= this.now() + 5000) { this.clear(); return undefined; }
    try { await this.transport.activate(result.sessionId); }
    catch { if (this.next === entry) this.clear(); return undefined; }
    if (this.next !== entry) return undefined;
    this.next = undefined;
    return result;
  }
  stopWarm() {
    this.next?.warmAbort?.abort();
    if (this.next?.result && !this.next.claimed) this.transport.stopWarm(this.next.result.sessionId);
  }
  clear() {
    const entry = this.next;
    if (!entry) return;
    this.next = undefined;
    entry.warmAbort?.abort();
    if (entry.result) this.transport.release(entry.result.sessionId);
    else this.transport.cancel(entry.requestId);
  }
}
