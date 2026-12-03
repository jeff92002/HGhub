import type { Episode, Page, Playlist } from "./protocol";

// Keep cursor history with its in-memory playlist snapshot, including cached detail views.
const consumedCursors = new WeakMap<Playlist, ReadonlySet<string>>();

/** Apply a page once, preserving the first occurrence and the provider's episode order. */
export function appendEpisodePage(list: Playlist, cursor: string, page: Page<Episode>): Playlist {
  if (list.next !== cursor) return list;
  const additions = new Map<string, Episode>();
  for (const episode of page.items) {
    if (!additions.has(episode.id)) additions.set(episode.id, episode);
  }
  for (const episode of list.episodes) {
    if (!additions.size) break;
    additions.delete(episode.id);
  }
  const episodes = additions.size ? list.episodes.concat([...additions.values()]) : list.episodes;
  const consumed = consumedCursors.get(list);
  const repeated = page.next === cursor || (page.next != null && consumed?.has(page.next));
  const updated = { ...list, episodes, next: repeated ? null : page.next };
  if (updated.next) consumedCursors.set(updated, new Set(consumed).add(cursor));
  return updated;
}
