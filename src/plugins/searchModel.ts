import type { MediaItem } from "./protocol";
export interface SearchHit { pluginId: string; item: MediaItem }
export function normalizedTitle(title: string) { return title.normalize("NFKC").replace(/[\p{P}\p{Z}\s]/gu, "").toLowerCase(); }

interface Group {
  hits: SearchHit[];
  members: Set<string>;
  year?: MediaItem["year"];
  type?: MediaItem["type"];
}

export function mergeSearch(hits: SearchHit[]) {
  const groups: SearchHit[][] = [];
  const byTitle = new Map<string, Group[]>();
  for (const hit of hits) {
    const { title, year, type, id } = hit.item;
    const key = normalizedTitle(title), candidates = byTitle.get(key);
    let group = candidates?.find(g =>
      (g.year === undefined || year === undefined || g.year === year) &&
      (g.type === undefined || type === undefined || g.type === type));
    if (!group) {
      group = { hits: [], members: new Set() };
      if (candidates) candidates.push(group);
      else byTitle.set(key, [group]);
      groups.push(group.hits);
    }
    const member = JSON.stringify([hit.pluginId, id]);
    if (group.members.has(member)) continue;
    group.members.add(member);
    group.hits.push(hit);
    group.year ??= year;
    group.type ??= type;
  }
  return groups;
}
