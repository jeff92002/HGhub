import { useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { IBack } from "../icons";

// Preserve open/resize/close order, including a quick Back followed by another video.
let pending = Promise.resolve();
function setPlayer(videoId: string | null, bounds?: { x: number; y: number; width: number; height: number }, pluginId?: string) {
  const task = pending.then(() => invoke<void>("set_youtube_player", { videoId, bounds, pluginId }));
  pending = task.catch(() => {});
  return task;
}

export default function YouTubePlayer({videoId, back, pluginId}: {videoId: string; pluginId?: string; back: () => void}) {
  const surface = useRef<HTMLDivElement>(null);
  const [error, setError] = useState(""), [attempt, retry] = useState(0);
  useLayoutEffect(() => {
    const el = surface.current!;
    let live = true, last = "";
    const sync = () => {
      const r = el.getBoundingClientRect(), scale = window.devicePixelRatio;
      const bounds = {x: Math.round(r.left * scale), y: Math.round(r.top * scale),
        width: Math.round(r.width * scale), height: Math.round(r.height * scale)};
      const key = JSON.stringify(bounds);
      if (key === last || r.width <= 0 || r.height <= 0) return;
      last = key;
      void setPlayer(videoId, bounds, pluginId).catch(() => { if (live) setError("未能開啟 YouTube 播放器，請重試。"); });
    };
    const observer = new ResizeObserver(sync);
    observer.observe(el); window.addEventListener("resize", sync); sync();
    return () => {
      live = false; observer.disconnect(); window.removeEventListener("resize", sync);
      void setPlayer(null).catch(() => {});
    };
  }, [videoId, attempt, pluginId]);

  return <section className="absolute inset-0 flex flex-col bg-black text-white" aria-label="YouTube 播放器">
    <header className="flex shrink-0 items-center gap-3 px-4 py-3">
      <button aria-label="返回" onClick={back}><IBack size={22}/></button><h1>YouTube</h1>
    </header>
    {error && <p className="px-4 py-2" role="alert">{error} <button onClick={()=>{setError("");retry(n=>n+1);}}>重試</button></p>}
    <div className="flex-1 min-h-0" ref={surface}/>
  </section>;
}
