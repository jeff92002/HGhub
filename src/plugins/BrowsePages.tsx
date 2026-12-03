import { reportWebsiteFailure } from "./websiteDiagnostic";
import { useStore } from "../store";
import { youtubeVideoId } from "../youtube";
import { isMobile, platform } from "../environment";
import { useId, useEffect, useMemo, useRef, useState } from "react";
import { useHost } from "./HostContext";
import { pluginError, type InstalledPlugin } from "./client";
import { usePluginRequests } from "./usePluginRequests";
import type { Filter, MediaItem, Page, Section } from "./protocol";
import MediaCards from "./MediaCards";
import type { OpenSection } from "./SectionPage";
import { mergeSearch, type SearchHit } from "./searchModel";
import { PageLoadMore, usePagedPlugin } from "./usePagedPlugin";
import SearchPosters from "./SearchPosters";
import { IGrid, IChevR, ISearch, IClose, ISettings, IFireF } from "../icons";

export type OpenMedia = (pluginId:string,mediaId:string)=>void;
export function BrowseFrame({title,children,tools}:{title:string;children:React.ReactNode;tools?:React.ReactNode}) {
  return <div className="hpp-page"><header className="hpp-header"><div><h1>{title}</h1></div><div className="hpp-header-tools">{tools}</div></header><div className="hpp-scroll"><div className="hpp-content">{children}</div></div></div>;
}
export function Notice({error}:{error:string}){return error?<p role="alert" className="hpp-error">{error}</p>:null;}
export function EmptySources({manage}:{manage:()=>void}) {return <div className="hpp-empty"><h2>從一個插件開始</h2><p>導入你選擇的資料源，發現影視、短劇與更多內容。</p><button className="primary" onClick={manage}>管理插件</button></div>;}
function Scope({kind,plugins}:{kind:"home"|"search";plugins:InstalledPlugin[]}) {
  const {prefs,setPrefs}=useHost(),mode=kind==="home"?prefs.homeMode:prefs.searchMode,ids=kind==="home"?prefs.homeIds:prefs.searchIds;
  const update=(mode:string,ids:string[])=>setPrefs(kind==="home"?{homeMode:mode as typeof prefs.homeMode,homeIds:ids}:{searchMode:mode as typeof prefs.searchMode,searchIds:ids});
  return <div className="hpp-scope"><div className="refined-scope-segments" aria-label="搜尋範圍"><span>搜尋範圍</span>{([["all","綜合"],["single","單個來源"],["multiple","多個來源"]] as const).map(([value,label])=><button key={value} aria-pressed={mode===value} onClick={()=>update(value,ids.length?ids:plugins.slice(0,1).map(p=>p.meta.id))}>{label}</button>)}</div><label className="refined-scope-select">{kind==="home"?"首頁來源":"搜尋範圍"}<select aria-label={kind==="home"?"首頁來源":"搜尋範圍"} value={mode} onChange={e=>update(e.target.value,ids.length?ids:plugins.slice(0,1).map(p=>p.meta.id))}><option value="all">綜合</option><option value="single">單個插件</option><option value="multiple">多個插件</option></select></label>{mode!=="all"&&plugins.map(p=>{const checked=ids.includes(p.meta.id);return <label key={p.meta.id} className={checked?"hpp-scope-option is-checked":"hpp-scope-option"}><input type={mode==="single"?"radio":"checkbox"} name={`${kind}-scope`} checked={checked} onChange={e=>update(mode,mode==="single"?[p.meta.id]:e.target.checked?[...ids,p.meta.id]:ids.filter(id=>id!==p.meta.id))}/>{p.meta.name}</label>;})}</div>;
}
export function PluginRecommendations({plugin,open,openSection,onBack}:{plugin:InstalledPlugin;open:OpenMedia;openSection:OpenSection;onBack:()=>void}) {
  const [refresh,setRefresh]=useState(0);
  return <BrowseFrame title={plugin.meta.name + " · 推薦分區"} tools={<><button onClick={()=>setRefresh(n=>n+1)}>刷新推薦</button><button onClick={onBack}>返回</button></>}><HomeSource plugin={plugin} open={open} openSection={openSection} refreshToken={refresh}/></BrowseFrame>;
}
function HomeSource({plugin:p,open,openSection,refreshToken}:{plugin:InstalledPlugin;open:OpenMedia;openSection:OpenSection;refreshToken:number}) {
  const list=usePagedPlugin<Section>({plugin:p,method:"home.getSections",limit:20}),lastRefresh=useRef(refreshToken);
  useEffect(()=>{if(lastRefresh.current!==refreshToken){lastRefresh.current=refreshToken;list.refresh();}},[refreshToken]);
  return <section className="hpp-home-source" aria-label={p.meta.name+"的推薦"}><Notice error={list.error||list.warning}/>{list.error&&<button onClick={list.retry}>重試 {p.meta.name}</button>}{list.busy&&!list.page&&<div className="hpp-skeleton" aria-label="正在載入推薦"/>}
    {list.page?.items.filter(s=>s.items.length>0).map(s=><HomeSection key={s.id} plugin={p} section={s} open={open} openSection={openSection}/>)}
    {list.page?.next&&<PageLoadMore next={list.page.next} busy={list.busy} error={list.error} more={list.more} label={"更多推薦分區 · "+p.meta.name}/>}
  </section>;
}
function HomeSection({plugin:p,section:s,open,openSection}:{plugin:InstalledPlugin;section:Section;open:OpenMedia;openSection:OpenSection}) {
  return <section className={`hpp-section hpp-layout-${s.layout}`}><div className="hpp-section-title"><h2>{s.title||"推薦"}<small>{p.meta.name}</small></h2>{s.more&&p.methods.includes("home.listSection")&&<button onClick={()=>openSection(p.meta.id,s.id,s.title)}>查看更多</button>}</div><MediaCards pluginId={p.meta.id} items={s.items} landscape={s.layout==="banner"||s.imageAspect==="landscape"} open={i=>open(p.meta.id,i.id)}/></section>;
}
export function FilterControls({filters,values,change}:{filters:Filter[];values:Record<string,string[]>;change:(v:Record<string,string[]>)=>void}) {
  const group = useId();
  return <div className="hpp-filters browse-filters">{filters.map(f => {
    const selected = Object.prototype.hasOwnProperty.call(values, f.id) && Array.isArray(values[f.id]) ? values[f.id] : [];
    const select = (ids: string[]) => change({ ...values, [f.id]: ids });
    return <fieldset key={f.id}><legend>{f.label}</legend>{f.options.map(o => {
      const checked = selected.includes(o.id);
      return <label key={o.id} className={checked ? "is-checked" : undefined}>
        <input type={f.multiple ? "checkbox" : "radio"} name={`${group}-${f.id}`} checked={checked}
          onChange={e => select(!f.multiple ? [o.id] : e.target.checked ? [...selected, o.id] : selected.filter(id => id !== o.id))}/>
        {o.label}</label>;
    })}<button type="button" aria-pressed={!selected.length} onClick={() => select([])}>不限</button></fieldset>;
  })}</div>;
}
export function PluginSearch({open,manage}:{open:OpenMedia;manage:()=>void}) {
  const {sources,prefs}=useHost(),request=usePluginRequests(),metadata=usePluginRequests(),suggestRequest=usePluginRequests(),[query,setQuery]=useState(""),[submitted,setSubmitted]=useState(""),[pages,setPages]=useState(() => new Map<string, Page<MediaItem>>()),[errors,setErrors]=useState(() => new Map<string, string>()),[busy,setBusy]=useState(() => new Map<string, boolean>()),[tab,setTab]=useState<string | null>(null),[choice,setChoice]=useState<SearchHit[]|null>(null),[suggest,setSuggest]=useState<string[]>([]),[trending,setTrending]=useState(() => new Map<string, string[]>()),[filters,setFilters]=useState<Filter[]>([]),[values,setValues]=useState<Record<string,string[]>>({}),epoch=useRef(0);
  const { push } = useStore();
  const videoId = platform === "windows" ? youtubeVideoId(query) : undefined;
  const locks=useRef(new Map<string,number>()), consumed=useRef(new Map<string,Set<string>>()), failedCursors=useRef(new Map<string,string|undefined>()), searchFilters=useRef<Record<string,string[]>>({});
  const [warnings,setWarnings]=useState(() => new Map<string, string>());
  const [viewMode,setViewMode]=useState<"grid"|"detail">("grid");
  const [showScope,setShowScope]=useState(false),inputRef=useRef<HTMLInputElement>(null);
  const [history,setHistory]=useState<string[]>(()=>{try{const saved=JSON.parse(localStorage.getItem("hpp.searchHistory")||"[]");return Array.isArray(saved)?[...new Set<string>(saved.filter((v:unknown):v is string=>typeof v==="string"&&!!v.trim()))].slice(0,20):[];}catch{return [];}});
  useEffect(()=>{try{localStorage.setItem("hpp.searchHistory",JSON.stringify(history));}catch{/* Search remains usable if storage is unavailable. */}},[history]);
  useEffect(()=>{if(!/Android|iPhone|iPad/i.test(navigator.userAgent))inputRef.current?.focus();},[]);

  const available=sources.filter(p=>p.methods.includes("search.search")),chosen=prefs.searchMode==="all"?available:prefs.searchIds.flatMap(id=>available.find(p=>p.meta.id===id)||[]).slice(0,prefs.searchMode==="single"?1:undefined),ids=chosen.map(p=>p.meta.id+p.revision).join("|");
  useEffect(()=>{let live=true;setTrending(new Map());for(const p of chosen)if(p.methods.includes("search.trending"))void metadata<string[]>("call",{id:p.meta.id,method:"search.trending",args:{}}).then(r=>{if(live)setTrending(old => new Map(old).set(p.meta.id, r));}).catch(()=>{});return()=>{live=false;};},[ids]);
  useEffect(()=>{let live=true;setFilters([]);setValues({});const p=prefs.searchMode==="single"?chosen[0]:undefined;if(p?.methods.includes("search.getFilters"))void metadata<Filter[]>("call",{id:p.meta.id,method:"search.getFilters",args:{}}).then(r=>{if(live)setFilters(r);}).catch(()=>{});return()=>{live=false;};},[ids,prefs.searchMode]);
  useEffect(()=>{let live=true;setSuggest([]);const p=prefs.searchMode==="single"?chosen[0]:undefined;const timer=window.setTimeout(()=>{if(query.trim()&&!videoId&&p?.methods.includes("search.suggest"))void suggestRequest<string[]>("call",{id:p.meta.id,method:"search.suggest",args:{query}}).then(r=>{if(live)setSuggest(r);}).catch(()=>{});},300);return()=>{live=false;clearTimeout(timer);suggestRequest.cancelAll();};},[query,ids,prefs.searchMode,videoId]);
  useEffect(()=>{request.cancelAll();epoch.current++;setPages(new Map());setErrors(new Map());setBusy(new Map());setSubmitted("");setTab(prefs.searchMode==="all"?null:chosen[0]?.meta.id??null);return()=>{epoch.current++;request.cancelAll();};},[ids,prefs.searchMode]);
  const load=async(p:InstalledPlugin,q:string,n:number,cursor?:string)=>{
    if(n!==epoch.current||locks.current.get(p.meta.id)===n||cursor!==undefined&&consumed.current.get(p.meta.id)?.has(cursor))return;
    locks.current.set(p.meta.id,n);failedCursors.current.set(p.meta.id,cursor);
    setBusy(old => new Map(old).set(p.meta.id, true));setErrors(old => new Map(old).set(p.meta.id, ""));
    try{
      const r=await request<Page<MediaItem>>("call",{id:p.meta.id,method:"search.search",args:{query:q,filters:searchFilters.current,cursor,limit:40}});
      if(n!==epoch.current)return;
      const seen=cursor===undefined?new Set<string>():consumed.current.get(p.meta.id)||new Set<string>();
      if(cursor!==undefined)seen.add(cursor);consumed.current.set(p.meta.id,seen);
      const repeated=!!r.next&&seen.has(r.next);
      setWarnings(old => new Map(old).set(p.meta.id, repeated?"來源返回了重複分頁遊標，已停止繼續載入。":""));
      setPages(old=>{
        const previous=cursor===undefined?[]:old.get(p.meta.id)?.items||[],ids=new Set(previous.map(i=>i.id));
        return new Map(old).set(p.meta.id, {...r,next:repeated?null:r.next,items:[...previous,...r.items.filter(i=>{if(ids.has(i.id))return false;ids.add(i.id);return true;})]});
      });
    } catch (e) {
      if (n === epoch.current && (e as {code?:string}).code !== "CANCELLED") {
        setErrors(old => new Map(old).set(p.meta.id, pluginError(e)));
        reportWebsiteFailure(p.meta.id, "搜尋影片", e);
      }
    }
    finally{if(locks.current.get(p.meta.id)===n)locks.current.delete(p.meta.id);if(n===epoch.current)setBusy(old => new Map(old).set(p.meta.id, false));}
  };
  const search=(q=query)=>{q=q.trim();if(!q||!chosen.length)return;setQuery(q);setHistory(old=>[q,...old.filter(h=>h!==q)].slice(0,20));request.cancelAll();const n=++epoch.current;locks.current.clear();consumed.current.clear();failedCursors.current.clear();searchFilters.current=values;setSubmitted(q);setPages(new Map());setErrors(new Map());setWarnings(new Map());setBusy(new Map());setChoice(null);setSuggest([]);for(const p of chosen)void load(p,q,n);};
  useEffect(()=>{if(submitted)search(submitted);},[JSON.stringify(values)]);
  const hits = useMemo(() => chosen.flatMap(p => (pages.get(p.meta.id)?.items || []).map(item => ({pluginId:p.meta.id, item}))), [ids, pages]);
  const visibleGroups = useMemo(() => tab === null ? mergeSearch(hits) : hits.filter(h => h.pluginId === tab).map(h => [h]), [tab, hits]);
  const activeSources=tab===null?chosen:chosen.filter(p=>p.meta.id===tab);
  const loading=activeSources.some(p=>busy.get(p.meta.id));
  const clear=()=>{request.cancelAll();suggestRequest.cancelAll();epoch.current++;setQuery("");setSubmitted("");setPages(new Map());setErrors(new Map());setWarnings(new Map());setBusy(new Map());setChoice(null);setSuggest([]);inputRef.current?.focus();};
  const openGroup=(group:SearchHit[])=>group.length>1?setChoice(group):open(group[0].pluginId,group[0].item.id);
  return <div className={"refined-page refined-search legacy-search-page absolute inset-0 bg-bg flex flex-col"+(isMobile?" refined-mobile":"")}>
    <header className="refined-search-heading"><h1>聚合搜尋</h1><span>{chosen.length} 個參與搜尋的來源</span></header>
    <div className="refined-search-console shrink-0 px-4 pb-3 flex items-center gap-2.5" style={{paddingTop:"calc(var(--sat, 0px) + 12px)"}}>
      <form className="hpp-search legacy-search-form flex-1 flex items-center gap-2 h-11 rounded-(--r-ctl) bg-s3 px-3.5 focus-within:bg-s4 transition-colors" onSubmit={e=>{e.preventDefault();if(videoId)push({kind:"youtube",videoId});else search();inputRef.current?.blur();}}>
        <button type="submit" aria-label="搜尋" disabled={!query.trim()||(!videoId&&!chosen.length)} className="text-mut shrink-0 pressable"><ISearch size={17}/></button>
        <input ref={inputRef} aria-label="搜尋所有插件" placeholder={platform==="windows"?"搜尋作品或貼上 YouTube 影片連結":"搜尋作品、作者、題材…"} value={query} onChange={e=>setQuery(e.target.value)} className="flex-1 min-w-0 bg-transparent text-[13.5px] text-on placeholder-dim outline-none"/>
        {query&&<button type="button" aria-label="清除搜尋" onClick={clear} className="w-5 h-5 rounded-full bg-s4 flex items-center justify-center text-mut pressable"><IClose size={11}/></button>}
        <button className="refined-search-submit" type="submit" disabled={!query.trim()||(!videoId&&!chosen.length)}>{videoId?"播放 YouTube":"搜尋片源"}</button>
      </form>
      <button type="button" aria-label="搜尋來源與篩選" aria-expanded={showScope} onClick={()=>setShowScope(v=>!v)} className="w-11 h-11 shrink-0 rounded-(--r-sm) flex items-center justify-center bg-primary text-on-primary pressable elev-2"><ISettings size={19}/></button>
    </div>
    {isMobile&&<button className="search-scope-trigger" aria-expanded={showScope} onClick={()=>setShowScope(v=>!v)}><ISettings size={15}/><span>搜尋範圍</span><strong>{prefs.searchMode==="all"?"綜合 · 全部 "+chosen.length+" 個來源":"已選 "+chosen.length+" 個來源"}</strong><IChevR size={14}/></button>}
    <div className="refined-search-scroll flex-1 min-h-0 scroll-y px-4 pb-6">
      <div className={`legacy-search-options refined-scope ${showScope?"is-open":""}`}><Scope kind="search" plugins={available}/><FilterControls filters={filters} values={values} change={setValues}/><button onClick={manage} className="text-primary text-xs pressable">管理插件</button></div>
      {!!suggest.length&&query!==submitted&&<div className="flex flex-wrap gap-2 mb-3" aria-label="搜尋建議">{suggest.map(s=><button className="px-3 h-8 rounded-(--r-ctl) bg-s3 text-xs text-on pressable" key={s} onClick={()=>search(s)}>{s}</button>)}</div>}
      {!submitted?<div className="refined-search-idle"><div className="refined-search-recents">
        {!!history.length&&<section className="mt-1 a-rise" aria-label="搜尋歷史">
          <div className="flex items-center justify-between"><span className="text-[13px] font-bold text-on">搜尋歷史</span><button onClick={()=>setHistory([])} className="text-[11px] text-dim pressable">清空</button></div>
          <div className="flex flex-wrap gap-2 mt-2.5">{history.map(h=><button key={h} onClick={()=>search(h)} className="px-3.5 h-8 rounded-(--r-ctl) bg-s3 text-[12px] text-on/80 pressable">{h}</button>)}</div>
        </section>}
        {chosen.filter(p=>trending.get(p.meta.id)?.length).map(p=><section key={p.meta.id} className="mt-5 rounded-(--r-md) bg-s2 p-3.5 a-rise"><div className="flex items-center justify-between gap-2"><span className="flex items-center gap-1.5 text-[13px] font-semibold text-on/90"><IFireF size={15} className="text-primary"/>熱門搜尋</span><span className="text-[11px] text-mut">{p.meta.name}</span></div><div className="flex flex-wrap gap-2 mt-3">{trending.get(p.meta.id)?.map(s=><button key={s} onClick={()=>search(s)} className="px-3 h-7 rounded-(--r-ctl) bg-s3 text-[12px] text-on/85 pressable">{s}</button>)}</div></section>)}
        </div><aside className="refined-search-sources"><div className="refined-section-heading"><h2>參與搜尋的來源</h2><button onClick={manage}>管理插件<IChevR size={14}/></button></div><div className="refined-source-list">{chosen.map(p=><div className="refined-source-row" key={p.meta.id}><span className="refined-glyph">{p.meta.name.slice(0,1)}</span><span><strong>{p.meta.name}</strong><small>v{p.meta.version}</small></span><span className="refined-source-check">✓</span></div>)}</div>
        {!available.length?<EmptySources manage={manage}/>:<p className="text-[11.5px] text-dim leading-relaxed mt-6">{chosen.length?"輸入關鍵詞後按回車搜尋，也可以點搜尋歷史或熱門詞直接查看。":"請在右上角選擇搜尋片源。"}</p>}
      </aside></div>:<>
        {chosen.length>1&&<nav className="legacy-search-tabs flex gap-2 overflow-x-auto pb-2" aria-label="搜尋結果來源"><button aria-pressed={tab===null} className={tab===null?"selected":""} onClick={()=>{setTab(null);setChoice(null);}}>全部</button>{chosen.map(p=><button key={p.meta.id} aria-pressed={tab===p.meta.id} className={tab===p.meta.id?"selected":""} onClick={()=>{setTab(p.meta.id);setChoice(null);}}>{p.meta.name}{busy.get(p.meta.id)?" · 載入中":` · ${pages.get(p.meta.id)?.items.length||0}`}</button>)}</nav>}
        <div className="refined-results-toolbar"><div className="text-[11.5px] text-mut mt-1 mb-2.5" aria-live="polite">「{submitted}」共 <span className="text-primary font-bold">{visibleGroups.length}</span> 條結果{loading?" · 搜尋中…":""}</div><div className="refined-view-toggle" aria-label="結果顯示方式"><button aria-pressed={viewMode==="grid"} onClick={()=>setViewMode("grid")}>海報網格</button><button aria-pressed={viewMode==="detail"} onClick={()=>setViewMode("detail")}>詳細卡片</button></div></div>
        {choice?<div className="hpp-source-choice legacy-search-options"><div className="flex items-center justify-between mb-3"><h2 className="text-sm font-bold">選擇內容來源</h2><button onClick={()=>setChoice(null)} className="text-primary text-xs">返回搜尋</button></div>{choice.map(h=><button className="block w-full text-left p-3 mb-2 bg-s3 rounded-(--r-ctl) text-xs" key={h.pluginId+h.item.id} onClick={()=>open(h.pluginId,h.item.id)}>{sources.find(p=>p.meta.id===h.pluginId)?.meta.name} · {h.item.title}</button>)}</div>:
          <SearchPosters viewMode={viewMode} groups={visibleGroups} names={Object.fromEntries(sources.map(p=>[p.meta.id,p.meta.name]))} open={openGroup}/>}
        {!visibleGroups.length&&(loading?<div className="flex justify-center py-12"><div className="w-8 h-8 spinner" aria-label="正在搜尋"/></div>:<div className="py-12 text-center text-mut"><ISearch size={26} className="mx-auto mb-3"/><p className="text-sm">沒有找到相關內容</p><p className="text-xs text-dim mt-2">換個關鍵詞或片源試試</p></div>)}
        {activeSources.map(p=><section key={p.meta.id}><Notice error={errors.get(p.meta.id)||warnings.get(p.meta.id)||""}/>{errors.get(p.meta.id)&&<button className="text-primary text-xs py-3" onClick={()=>void load(p,submitted,epoch.current,failedCursors.current.get(p.meta.id))}>{tab===null?`重試 ${p.meta.name}`:"重試搜尋"}</button>}{pages.get(p.meta.id)?.next&&<PageLoadMore next={pages.get(p.meta.id)?.next} busy={!!busy.get(p.meta.id)} error={errors.get(p.meta.id)||""} more={()=>void load(p,submitted,epoch.current,pages.get(p.meta.id)?.next||undefined)} label={`載入更多 · ${p.meta.name}`}/>}</section>)}
      </>}
    </div>
  </div>;
}
