import {hongguoAsset} from './hongguoCover';
import CoverImage from './CoverImage';
import { IPlayF } from "../icons";
import { useEffect, useRef, useState } from "react";
import type { ImageRef, MediaItem } from "./protocol";
import { pluginCommand, releaseMedia } from "./client";

interface AssetBatch { id: string; count: number }
interface PreparedAssets { owner: string; keys: string[]; urls: string[]; batches: AssetBatch[] }
const emptyUrls: string[] = [];

function hasPrefix(keys: string[], prefix: string[]) {
  return keys.length >= prefix.length && prefix.every((key, index) => key === keys[index]);
}

export function useAssetUrls(pluginId: string, assets: ImageRef[]) {
  const keys = assets.map(asset => JSON.stringify(asset));
  const encoded = JSON.stringify(keys);
  const current = useRef<PreparedAssets | null>(null);
  const [visible, setVisible] = useState<PreparedAssets | null>(null);
  function clear() {
    for (const batch of current.current?.batches || []) releaseMedia(batch.id);
    current.current = null;
  }
  useEffect(() => clear, []);
  useEffect(() => {
    let live = true;
    if (current.current?.owner !== pluginId || !hasPrefix(keys, current.current.keys)) {
      clear();
      current.current = {owner: pluginId, keys: [], urls: [], batches: []};
      setVisible(null);
    }
    async function prepare() {
      let freshBatch = false;
      while (live && current.current && current.current.keys.length < assets.length) {
        const previous = current.current;
        const last = previous.batches[previous.batches.length - 1];
        const extend = !freshBatch && last && last.count < 200 ? last : undefined;
        const start = previous.keys.length;
        const batch = assets.slice(start, start + 200 - (extend?.count || 0));
        let result: {sessionId: string; urls: string[]};
        try {
          result = await pluginCommand("assets.prepare", {
            id: pluginId, assets: pluginId === "guo.hongguo" ? batch.map(hongguoAsset) : batch, sessionId: extend?.id,
          });
        } catch (error) {
          // An obsolete concurrent append can fill the final batch. Retry the suffix once.
          if (!live || !extend) throw error;
          freshBatch = true;
          continue;
        }
        freshBatch = false;
        if (!live) {
          if (!extend) releaseMedia(result.sessionId);
          return;
        }
        const prepared = {
          owner: pluginId, keys: keys.slice(0, start + batch.length),
          urls: [...previous.urls, ...result.urls.map(url => pluginId === "guo.hongguo" ? url + "#hongguo-cover" : url)],
          batches: [...(extend ? previous.batches.slice(0, -1) : previous.batches),
            {id: result.sessionId, count: (extend?.count || 0) + batch.length}],
        };
        current.current = prepared;
        setVisible(prepared);
      }
    }
    void Promise.resolve().then(prepare).catch(() => { /* Existing covers remain usable if the next batch fails. */ });
    return () => { live = false; };
  }, [pluginId, encoded]);
  return visible?.owner === pluginId && hasPrefix(keys, visible.keys) ? visible.urls : emptyUrls;
}
export default function MediaCards({ pluginId, items, open, landscape=false }: {pluginId:string;items:MediaItem[];open:(item:MediaItem)=>void;landscape?:boolean}) {
  const assets=items.flatMap(i=>(landscape?i.backdrop||i.cover:i.cover)?[landscape?i.backdrop||i.cover!:i.cover!]:[]);
  const urls=useAssetUrls(pluginId,assets);let n=0;
  return <div className={`hpp-cards ${landscape?"hpp-landscape":""}`}>{items.map((item,index)=>{
    const cover=(landscape?item.backdrop||item.cover:item.cover)?urls[n++]:undefined;
    return <button className="hpp-media-card" key={`${item.id}-${index}`} onClick={()=>open(item)}><div className="hpp-poster">{cover?<CoverImage src={cover} alt="" loading="lazy"/>:<span>{item.title.slice(0,2)}</span>}{item.badge&&<small>{item.badge}</small>}</div><strong>{item.title}</strong><p>{[item.year,item.type,item.episodeCount?`${item.episodeCount} 集`:null].filter(Boolean).join(" · ")}</p></button>;
  })}</div>;
}

export function RowCard({ v, onOpen, cover }: { v: MediaItem; onOpen: () => void; cover?: string }) {
  return (
    <button onClick={onOpen} className="legacy-row-card w-[104px] shrink-0 text-left snap-start pressable group">
      <div className="relative w-full rounded-(--r-sm) overflow-hidden bg-s1 elev-1" style={{ paddingTop: "133%" }}>
        {cover ? <CoverImage src={cover} alt="" loading="lazy" className="absolute inset-0 w-full h-full object-cover"/> : <span className="absolute inset-0 grid place-items-center text-mut">{v.title.slice(0,2)}</span>}
        <div className="absolute inset-x-0 bottom-0 h-1/2 bg-gradient-to-t from-black/75 to-transparent" />
        <span className="absolute top-1.5 left-1.5 px-1.5 py-0.5 rounded-md text-[8.5px] font-bold brand-grad">
          {v.badge || (v.status === "finished" ? "完結" : v.episodeCount ? `${v.episodeCount}集` : v.type || "")}
        </span>
        <span className="absolute bottom-1.5 right-1.5 flex items-center gap-0.5 text-[9px] font-semibold text-white/90 tsh"><IPlayF size={9} />{v.stats?.plays ?? ""}</span>
      </div>
      <div className="mt-1.5 text-[11.5px] font-medium text-on clamp-1 leading-tight">{v.title}</div>
      <div className="text-[10px] text-mut clamp-1 mt-0.5">{v.tags?.slice(0, 2).join(" · ")}</div>
    </button>
  );
}


export function MediaRow({pluginId,items,open}:{pluginId:string;items:MediaItem[];open:(item:MediaItem)=>void}) {const urls=useAssetUrls(pluginId,items.flatMap(i=>i.cover?[i.cover]:[]));let index=0;return <>{items.map(item=><RowCard key={item.id} v={item} cover={item.cover?urls[index++]:undefined} onOpen={()=>open(item)}/>)}</>;}
