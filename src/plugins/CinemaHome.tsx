import { useMemo, useState } from "react";
import { IChevR, IClock, ICompass, IGrid, IHist, IList, IPlayF, ISearch, IStar, IStarF } from "../icons";
import { useStore } from "../store";
import { libraryKey, useHost, type LibraryEntry } from "./HostContext";
import { useLibraryPosters } from "./LibraryPosters";
import type { MediaItem } from "./protocol";
import CoverImage from "./CoverImage";
import { pluginError } from "./client";

const artwork = (item: MediaItem) => item.backdrop || item.cover;

function clock(seconds: number) {
  const minutes = Math.floor(seconds / 60);
  const remainder = String(Math.floor(seconds % 60)).padStart(2, "0");
  return minutes < 60 ? `${minutes}:${remainder}` :
    `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, "0")}:${remainder}`;
}

function Progress({entry}: {entry: LibraryEntry}) {
  const p = entry.lastProgress;
  if (!p?.durationSec) return null;
  return <progress aria-label={entry.item.title + " 觀看進度"} max={p.durationSec} value={p.positionSec}/>;
}

function Artwork({url}: {url?: string}) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed ? <CoverImage key={url} alt="" src={url} onError={()=>setFailed(url)}
    onLoad={({currentTarget:img})=>img.classList.toggle("is-upright", img.naturalWidth < img.naturalHeight)}/> : null;
}

export default function CinemaHome({start, choose}: {start?: () => void; choose: () => void}) {
  const app = useStore(), host = useHost();
  const [saving, setSaving] = useState(false), [error, setError] = useState("");
  const [favorites, setFavorites] = useState(false);
  const sources = useMemo(() => new Map(host.sources
    .filter(p => p.methods.includes("media.getDetail") && !host.prefs.hiddenHomeIds.includes(p.meta.id)
      && (host.prefs.homeMode === "all" || host.prefs.homeIds.includes(p.meta.id)))
    .map(p => [p.meta.id, p.meta.name])), [host.sources, host.prefs]);
  const {recent, saved} = useMemo(() => {
    const visible = host.library.filter(e => sources.has(e.pluginId));
    return {
      recent: visible.filter(e => e.lastProgress?.playlistId).sort((a,b) => b.lastProgress!.at - a.lastProgress!.at).slice(0,9),
      saved: visible.filter(e => e.favorite).sort((a,b) => b.updatedAt - a.updatedAt).slice(0,8),
    };
  }, [host.library, sources]);
  const hero = recent[0], item = hero?.item, progress = hero?.lastProgress;
  const showSaved = (favorites && !!saved.length) || recent.length < 2;
  const shelf = useMemo(() => showSaved ? saved : recent.slice(1), [showSaved, recent, saved]);
  const displayed = useMemo(() => hero ? [hero, ...shelf] : shelf, [hero, shelf]);
  const {poster, loaders} = useLibraryPosters(displayed, artwork);
  const resume = (entry: LibraryEntry) => {
    const p = entry.lastProgress;
    if (p?.playlistId) app.push({kind:"media", pluginId:entry.pluginId, mediaId:entry.mediaId,
      start:{playlistId:p.playlistId, episodeId:p.episodeId, positionSec:p.positionSec}});
  };
  const details = (entry: LibraryEntry) => app.push({kind:"media", pluginId:entry.pluginId, mediaId:entry.mediaId});
  const toggleFavorite = async () => {
    setSaving(true); setError("");
    try { await host.put(hero.pluginId, hero.item, { favorite: !hero.favorite }); }
    catch (e) { setError(pluginError(e)); }
    finally { setSaving(false); }
  };
  const browse = <button className="cinema-action" onClick={()=>app.setTab("category")}><IGrid size={18}/>瀏覽分類</button>;
  const shuffle = start ?
    <button className="cinema-action" aria-label="開始首頁播放" aria-keyshortcuts="Alt+R" title="隨機播放 (Alt+R)" onClick={start}><ICompass size={19}/>隨機播放</button> :
    <button className="cinema-action" onClick={choose}>選擇片源</button>;
  return <div className={hero || shelf.length ? "cinema-home" : "cinema-home cinema-welcome"}>
    {loaders}
    <section className="cinema-feature">
      {hero && item && progress ? <>
        <div className="cinema-backdrop"><Artwork url={poster(hero)}/></div>
        <div className="cinema-feature-content">
          <div className="cinema-kicker"><IHist size={19}/>繼續觀看</div>
          <h1 title={item.title}>{item.title}</h1>
          <div className="cinema-meta">{[item.year, item.tags?.[0], item.episodeCount && item.episodeCount>1 && item.episodeCount+" 集", sources.get(hero.pluginId)].filter(Boolean).join("　·　")}</div>
          {item.description && <p className="cinema-synopsis">{item.description}</p>}
          <div className="cinema-time">
            <Progress entry={hero}/>
            <span>{clock(progress.positionSec)}{progress.durationSec ? " / "+clock(progress.durationSec) : ""}</span>
          </div>
          <div className="cinema-actions">
            <button className="cinema-action primary" onClick={()=>resume(hero)}><IPlayF size={19}/>續播{progress.episodeLabel && item.episodeCount!==1 && <span>{progress.episodeLabel}</span>}</button>
            <button className="cinema-action" onClick={()=>details(hero)}><IList size={19}/>選集</button>
            <button className="cinema-action" aria-pressed={hero.favorite} disabled={saving} onClick={()=>void toggleFavorite()}>
              {hero.favorite ? <IStarF size={18}/> : <IStar size={18}/>}{hero.favorite ? "已收藏" : "收藏"}
            </button>
          </div>
          {error && <p role="alert">{error}</p>}
        </div>
      </> : <div className="cinema-feature-content">
        <div className="cinema-kicker"><ICompass size={20}/>探索片庫</div>
        <h1>今天想看甚麼？</h1>
        <p className="cinema-synopsis">按分類挑一部，或者直接搜尋片名。</p>
        <div className="cinema-actions">{browse}<button className="cinema-action" onClick={()=>app.setTab("search")}><ISearch size={18}/>搜尋影片</button>{shuffle}</div>
      </div>}
    </section>
    {(hero || !!shelf.length) && <div className="cinema-shelf">
      <div className="cinema-section-bar">
        <div className="cinema-switch">
          {recent.length>1 && <button aria-pressed={!showSaved} onClick={()=>setFavorites(false)}>最近觀看</button>}
          {!!saved.length && <button aria-pressed={showSaved} onClick={()=>setFavorites(true)}>我的收藏</button>}
          {!shelf.length && <h2>快速前往</h2>}
        </div>
        {hero && <div className="cinema-shortcuts">{shuffle}{browse}</div>}
      </div>
      {!!shelf.length && <div className="cinema-shelf-grid">
        {shelf.map(entry => {
          const p = entry.lastProgress;
          return <button key={libraryKey(entry.pluginId,entry.mediaId)} className="cinema-tile" onClick={()=>showSaved ? details(entry) : resume(entry)}>
            <span className="cinema-still">
              <Artwork url={poster(entry)}/>
              <span className="cinema-tile-label">{showSaved ? <><IList size={15}/>選集</> : <>
                <IPlayF size={13}/>{p?.episodeLabel && entry.item.episodeCount!==1 ? p.episodeLabel : clock(p!.positionSec)}
              </>}</span>
              <Progress entry={entry}/>
            </span>
            <strong>{entry.item.title}</strong>
            <span className="cinema-tile-caption">{sources.get(entry.pluginId)}{!showSaved && p?.durationSec && p.durationSec>p.positionSec ?
              "　·　餘 "+Math.ceil((p.durationSec-p.positionSec)/60)+" 分鐘" : entry.item.year ? "　·　"+entry.item.year : ""}</span>
          </button>;
        })}
      </div>}
      <button className="cinema-library-link" onClick={()=>app.setTab("profile")}><IClock size={17}/>我的片庫<IChevR size={16}/></button>
    </div>}
  </div>;
}
