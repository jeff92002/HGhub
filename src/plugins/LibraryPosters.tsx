import { useCallback, useEffect, useMemo, useState } from "react";
import { useHost, type LibraryEntry } from "./HostContext";
import { useAssetUrls } from "./MediaCards";
import type { ImageRef, MediaItem } from "./protocol";

const cover = (item: MediaItem) => item.cover;

export function useLibraryPosters(entries: LibraryEntry[], artwork = cover) {
  const { sources } = useHost();
  const batches = useMemo(() => {
    const enabled = new Map(sources.map(p => [p.meta.id, p]));
    const groups = new Map<string, Map<string, ImageRef>>();
    for (const {pluginId, item} of entries) {
      const image = artwork(item);
      if (!image || !enabled.has(pluginId)) continue;
      let assets = groups.get(pluginId);
      if (!assets) groups.set(pluginId, assets = new Map());
      assets.set(JSON.stringify(image), image);
    }
    return [...groups].map(([id, assets]) => ({
      id, revision:enabled.get(id)!.revision, assets:[...assets.keys()].sort().map(key => assets.get(key)!),
    }));
  }, [entries, sources, artwork]);
  const [posters, setPosters] = useState<Map<string, Map<string, string>>>(() => new Map());
  const publish = useCallback((id: string, images?: Map<string, string>) => {
    setPosters(old => {
      const next = new Map(old);
      if (images) next.set(id, images); else next.delete(id);
      return next;
    });
  }, []);
  const poster = (entry: LibraryEntry) => posters.get(entry.pluginId)?.get(JSON.stringify(artwork(entry.item)));
  const loaders = batches.map(batch => <LibraryPosters key={JSON.stringify([batch.id,batch.revision])} {...batch} publish={publish}/>);
  return { poster, loaders };
}

function LibraryPosters({id, assets, publish}: {id:string; assets:ImageRef[]; publish:(id:string, images?:Map<string,string>)=>void}) {
  const urls = useAssetUrls(id, assets);
  useEffect(() => {
    publish(id, new Map(urls.map((url,i) => [JSON.stringify(assets[i]), url])));
    return () => publish(id);
  }, [id, assets, urls, publish]);
  return null;
}
