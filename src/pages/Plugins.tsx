import { useEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { ICpu, IBack, IPlus } from "../icons";
import { pluginError, type InstalledPlugin } from "../plugins/client";
import type { Endpoint, Setting } from "../plugins/protocol";
import { usePluginRequests } from "../plugins/usePluginRequests";
import PluginForms from "../plugins/PluginForms";
import PluginDistribution from "../plugins/PluginDistribution";
import { useHost } from "../plugins/HostContext";
import { isMobile } from "../environment";
import { registerBackHandler } from "../back";
import { movedBefore } from "../plugins/HomeArrangement";
const statuses: Record<InstalledPlugin["status"], string> = { ready: "已就緒", unloaded: "待載入", failed: "運行失敗", incompatible: "不兼容", disabled: "已停用" };
interface BundledSource { id: string; name: string; location: string }
function ErrorMessage({ error }: { error: string }) { return error ? <div className="hpp-error" role="alert">{error}</div> : null; }
export default function Plugins({onBack,focusId}: {onBack:()=>void;focusId?:string}) {
  const host=useHost();
  const plugins=host.plugins.filter(p=>host.prefs.mature||!p.meta.mature);
  return <div className={`hpp-page hpp-plugins-page refined-page${isMobile ? " refined-mobile" : ""}`}><ErrorMessage error={host.error}/><PluginManagement plugins={plugins} reload={host.reload} focusId={focusId} onBack={onBack}/></div>;
}
function PluginManagement({ plugins, reload, focusId = "", onBack }: { plugins: InstalledPlugin[]; reload: () => Promise<void>; focusId?: string; onBack: () => void }) {
  const request = usePluginRequests();
  const { plugins: installedPlugins, prefs, setPrefs } = useHost();
  const drag = useRef<{ id: string; kind: "source" | "resolver"; pointerId: number; startY: number; y: number; timer: number; active: boolean; targetId: string; after: boolean } | null>(null);
  const [dragging, setDragging] = useState<{ id: string; offsetY: number } | null>(null), [dropTarget, setDropTarget] = useState<{ id: string; edge: "before" | "after" } | null>(null);
  const [error, setError] = useState(""), [busy, setBusy] = useState(false);
  const [options, setOptions] = useState<string | null>(focusId || null);
  const [tab, setTab] = useState<"installed" | "import">("installed");
  useEffect(() => { if (focusId) { setOptions(focusId); setTab("installed"); } }, [focusId]);
  const perform = async (action: string, params: Record<string, unknown>) => { setBusy(true); setError(""); try { await request(action, params); await reload(); } catch (e) { setError(pluginError(e)); } finally { setBusy(false); } };
  const [bundled, setBundled] = useState<BundledSource[]>([]);
  useEffect(() => {
    let active = true;
    void request<BundledSource[]>("distribution.builtins").then(items => {
      if (active) setBundled(items);
    }).catch(e => { if (active) setError(pluginError(e)); });
    return () => { active = false; };
  }, [request]);
  const available = bundled.filter(source => !installedPlugins.some(p => p.meta.id === source.id));
  const enableBundled = async (source: BundledSource) => {
    setBusy(true); setError("");
    try {
      const preview = await request<{token: string; items: {id: string; key: string}[]}>("distribution.preview", {locations: [source.location]});
      const item = preview.items.find(entry => entry.id === source.id);
      if (!item) {
        await request("distribution.discard", {token: preview.token});
        throw new Error("內置片源資料不符，請重新安裝 HGhub");
      }
      const result = await request<{items: {error?: unknown; plugin?: InstalledPlugin}[]}>("distribution.apply", {
        token: preview.token, selected: [item.key], installOnly: false,
      });
      await reload();
      const failure = result.items[0]?.error || result.items[0]?.plugin?.error;
      if (failure) setError(pluginError(failure));
    } catch (e) { setError(pluginError(e)); }
    finally { setBusy(false); }
  };
  const selectedPlugin=plugins.find(p=>p.meta.id===options);
  useEffect(() => {
    if (isMobile && selectedPlugin && tab === "installed") return registerBackHandler(() => { setOptions(null); return true; }, 20);
  }, [selectedPlugin, tab]);
  const [filter,setFilter]=useState("");
  const [kindFilter,setKindFilter]=useState("all");
  const orderedPlugins = useMemo(() => [...plugins].sort((a,b) => {
    const ai=prefs.order.indexOf(a.meta.id), bi=prefs.order.indexOf(b.meta.id);
    return (ai<0?Number.MAX_SAFE_INTEGER:ai)-(bi<0?Number.MAX_SAFE_INTEGER:bi);
  }), [plugins,prefs.order]);
  const orderIds = (kind: "source" | "resolver") => installedPlugins
    .filter(p => (p.meta.kind === "resolver" ? "resolver" : "source") === kind)
    .map(p => p.meta.id)
    .sort((a,b) => {
      const ai=prefs.order.indexOf(a), bi=prefs.order.indexOf(b);
      return (ai<0?Number.MAX_SAFE_INTEGER:ai)-(bi<0?Number.MAX_SAFE_INTEGER:bi);
    });
  const commitOrder = (kind: "source" | "resolver", from: string, target: string, after: boolean) => {
    const ids=orderIds(kind);
    let reordered=movedBefore(ids,from,target);
    if(after&&from!==target){reordered=reordered.filter(id=>id!==from);reordered.splice(reordered.indexOf(target)+1,0,from);}
    const sourceIds=kind==="source"?reordered:orderIds("source");
    const resolverIds=kind==="resolver"?reordered:orderIds("resolver");
    const installedIds=new Set(installedPlugins.map(p=>p.meta.id));
    setPrefs({order:[...sourceIds,...resolverIds,...prefs.order.filter(id=>!installedIds.has(id))]});
  };
  const clearDrag = () => {
    const current=drag.current;
    if(current)window.clearTimeout(current.timer);
    drag.current=null;setDragging(null);setDropTarget(null);
  };
  const beginDrag = (e: ReactPointerEvent<HTMLButtonElement>, id: string, kind: "source" | "resolver") => {
    if(e.button!==0||busy)return;
    e.preventDefault();
    const current={id,kind,pointerId:e.pointerId,startY:e.clientY,y:e.clientY,timer:0,active:false,targetId:id,after:false};
    drag.current=current;
    e.currentTarget.setPointerCapture(e.pointerId);
    current.timer=window.setTimeout(()=>{current.active=true;setDragging({id,offsetY:0});},280);
  };
  const moveDrag = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const current=drag.current;
    if(!current||current.pointerId!==e.pointerId)return;
    current.y=e.clientY;
    if(!current.active){
      if(Math.abs(e.clientY-current.startY)>8){window.clearTimeout(current.timer);drag.current=null;}
      return;
    }
    e.preventDefault();
    setDragging({id:current.id,offsetY:e.clientY-current.startY});
    const target=document.elementsFromPoint(e.clientX,e.clientY).map(element=>element.closest<HTMLElement>("[data-plugin-id]")).find(element=>element&&element.dataset.pluginId!==current.id&&element.dataset.pluginKind===current.kind);
    if(!target?.dataset.pluginId){current.targetId=current.id;current.after=false;setDropTarget(null);return;}
    const rect=target.getBoundingClientRect();
    current.targetId=target.dataset.pluginId;
    current.after=e.clientY>rect.top+rect.height/2;
    setDropTarget({id:current.targetId,edge:current.after?"after":"before"});
  };
  const endDrag = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const current=drag.current;
    if(current&&current.pointerId===e.pointerId&&current.active)commitOrder(current.kind,current.id,current.targetId,current.after);
    clearDrag();
  };
  const keyMove = (id: string, kind: "source" | "resolver", direction: -1 | 1) => {
    const ids=orderIds(kind), index=ids.indexOf(id), target=ids[index+direction];
    if(target)commitOrder(kind,id,target,direction<0);
  };
  return <><header className="hpp-header"><button aria-label="返回" onClick={()=>isMobile&&selectedPlugin&&tab==="installed"?setOptions(null):onBack()}><IBack size={20}/></button><div><h1>{isMobile&&selectedPlugin&&tab==="installed"?selectedPlugin.meta.name:"插件中心"}</h1>{!isMobile&&<p>管理內容來源、解析器、站點線路與 HPP 協議聲明的插件界面</p>}</div>{isMobile&&<button className="plugin-mobile-import" aria-label="導入插件" onClick={()=>setTab("import")}><IPlus size={22}/></button>}</header><nav className="hpp-provider-tabs" aria-label="插件中心分欄" hidden={isMobile&&!!selectedPlugin&&tab==="installed"}>
    <div className="plugin-management-segments">
      <button aria-pressed={tab === "installed"} onClick={() => setTab("installed")}>{isMobile?`已安裝 ${plugins.length}`:`已安裝插件 (${plugins.length})`}</button>
      <button aria-pressed={tab === "import"} onClick={() => setTab("import")}>{isMobile?"導入與訂閲":"導入與列表訂閲"}</button>
    </div>
    <button className="primary plugin-quick-import" onClick={()=>{setTab("import");requestAnimationFrame(()=>document.querySelector<HTMLInputElement>(".hpp-distribution-location input")?.focus());}}><IPlus size={15}/>快速導入</button>
  </nav><div className="hpp-scroll"><div className="hpp-content">
    <div hidden={tab !== "import"} className="plugin-import-layout"><PluginDistribution plugins={plugins} reload={reload} /></div>
    <div hidden={tab !== "installed"}>
    <div className={`refined-plugin-workspace${selectedPlugin?" has-selection":""}`}><div className="refined-plugin-list"><input className="refined-plugin-filter" aria-label="篩選插件名稱" placeholder="篩選插件名稱…" value={filter} onChange={e=>setFilter(e.target.value)}/>
    <nav className="plugin-kind-tabs" aria-label="插件類型">{[["all","全部"],["source","內容源"],["resolver","解析器"]].map(([id,label])=><button key={id} aria-pressed={kindFilter===id} onClick={()=>setKindFilter(id)}>{label} <small>{plugins.filter(p=>id==="all"||(p.meta.kind==="resolver"?"resolver":"source")===id).length}</small></button>)}</nav>
    <ErrorMessage error={error} />

    {kindFilter !== "resolver" && available.filter(source => source.name.includes(filter)).map(source =>
      <div className="hpp-subscription" key={source.id}><div><strong>{source.name}</strong><small>內置片源 · 已關閉</small></div>
        <button role="switch" aria-checked={false} aria-label={`開啟內置${source.name}`} disabled={busy} onClick={() => void enableBundled(source)}>開啟{source.name}</button></div>)}
    {!plugins.length && !available.length && <div className="hpp-empty"><ICpu size={40}/><h2>還沒有安裝插件</h2><p>導入資料源開始觀看，或添加解析器拓展播放能力。</p><button className="primary" onClick={() => setTab("import")}>導入插件</button></div>}
    {(["source","resolver"] as const).map(kind => <section className="hpp-plugin-group" key={kind}>{plugins.some(p => (p.meta.kind === "resolver") === (kind === "resolver") && (kindFilter==="all"||kindFilter===kind)) && <h2>{kind === "source" ? "資料源" : "解析器"}<small>{plugins.filter(p => (p.meta.kind === "resolver") === (kind === "resolver")).length}</small></h2>}<div className="hpp-installed">{orderedPlugins.filter(p => (p.meta.kind === "resolver") === (kind === "resolver") && (kindFilter==="all"||kindFilter===kind) && (!filter || p.meta.name.toLocaleLowerCase().includes(filter.toLocaleLowerCase()))).map(p => <article data-plugin-id={p.meta.id} data-plugin-kind={kind} className={`hpp-plugin ${options===p.meta.id?"is-selected":""} ${dragging?.id===p.meta.id?"is-dragging":""} ${dropTarget?.id===p.meta.id?`is-drop-${dropTarget.edge}`:""}`} style={dragging?.id===p.meta.id?({"--plugin-drag-y":`${dragging.offsetY}px`} as CSSProperties):undefined} key={p.meta.id}>
      <button className="hpp-plugin-heading plugin-select" aria-label={"查看 "+p.meta.name+" 的設定與紀錄"} aria-pressed={options===p.meta.id} onClick={()=>setOptions(p.meta.id)}><span className="hpp-plugin-icon refined-glyph">{p.meta.name.slice(0,1)}</span><div><h3>{p.meta.name}</h3><p>v{p.meta.version} · {p.meta.kind==="resolver"?"解析器":"內容源"}</p></div><span className={`hpp-status ${p.status}`}>{statuses[p.status]}</span></button>
      <button className="plugin-enable-switch" role="switch" aria-checked={p.enabled} aria-label={"啓用 "+p.meta.name} disabled={busy} onClick={()=>void perform("enable",{id:p.meta.id,enabled:!p.enabled})}><span/></button>
      <button className="plugin-reorder-handle" aria-label={`長按拖動 ${p.meta.name} 排序`} title="長按拖動排序；鍵盤可用上下方向鍵" onPointerDown={e=>beginDrag(e,p.meta.id,kind)} onPointerMove={moveDrag} onPointerUp={endDrag} onPointerCancel={clearDrag} onLostPointerCapture={clearDrag} onKeyDown={e=>{if(e.key==="ArrowUp"||e.key==="ArrowDown"){e.preventDefault();keyMove(p.meta.id,kind,e.key==="ArrowUp"?-1:1);}}}>⠿</button>

    </article>)}</div></section>)}
    </div><aside className="refined-plugin-detail">{selectedPlugin?<><div className="plugin-overview"><span className="refined-glyph">{selectedPlugin.meta.name.slice(0,1)}</span><div><h2>{selectedPlugin.meta.name} <small>v{selectedPlugin.meta.version}</small></h2><p>{selectedPlugin.meta.id} · {statuses[selectedPlugin.status]}</p><p>{selectedPlugin.meta.description}</p><small>{selectedPlugin.origin?.kind === "builtin" ? "HGhub 內置片源" : selectedPlugin.origin?.manifestName||selectedPlugin.source||"粘貼代碼"}</small></div><button onClick={()=>setOptions(null)}>收起</button></div><ErrorMessage error={selectedPlugin.error?.message||""}/><PluginOptions key={selectedPlugin.meta.id+selectedPlugin.revision} plugin={selectedPlugin} reload={reload}><section className="plugin-maintenance"><h3>版本維護</h3>{selectedPlugin.enabled&&selectedPlugin.status!=="ready"&&<button disabled={busy} onClick={()=>void perform("retry",{id:selectedPlugin.meta.id})}>重試初始化</button>}{selectedPlugin.canRestore&&<button disabled={busy} onClick={()=>void perform("restore",{id:selectedPlugin.meta.id})}>恢復上一可用版本</button>}<button onClick={()=>setTab("import")}>插件更新與訂閲</button><button className="danger" disabled={busy} onClick={()=>{if(window.confirm("移除「"+selectedPlugin.meta.name+"」及其本地存儲與 Cookie？"))void perform("remove",{id:selectedPlugin.meta.id});}}>移除插件</button></section></PluginOptions></>:<div className="hpp-empty"><ICpu size={32}/><h2>插件詳情</h2><p>從左側選擇插件，查看帳戶、線路、設定與紀錄。</p></div>}</aside></div>
    </div>
  </div></div></>;
}

function PluginOptions({ plugin: p, reload, children }: { plugin: InstalledPlugin; reload: () => Promise<void>; children?: ReactNode }) {
  const request = usePluginRequests();
  const [connections, setConnections] = useState<{at:number;domain:string;purpose:string;blocked?:boolean}[] | null>(null);
  const [settings, setSettings] = useState<Record<string, unknown>>({}), [endpoints, setEndpoints] = useState<Endpoint[]>([]), [logs, setLogs] = useState<unknown[]>([]), [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [probes, setProbes] = useState<{id:string;url:string;ok:boolean;latencyMs:number;status?:number;error?:string}[]>([]);
  const [settingsLoaded, setSettingsLoaded] = useState(false), [notice, setNotice] = useState("");
  useEffect(() => {
    void request<Record<string, unknown>>("settings.get", { id: p.meta.id }).then(values => { setSettings(values); setSettingsLoaded(true); }).catch(e => setError(pluginError(e)));
    if (p.enabled && p.methods.includes("endpoints.list")) void request<Endpoint[]>("endpoint.list", { id: p.meta.id, refresh: false }).then(setEndpoints).catch(e => setError(pluginError(e)));
  }, [p.meta.id]);
  const update = async (action: string, data: Record<string, unknown>) => {
    setBusy(true); setError(""); setNotice(""); try { await request(action, { id: p.meta.id, ...data }); await reload(); setNotice("設定已保存"); } catch (e) { setError(pluginError(e)); } finally { setBusy(false); }
  };
  return <div className="hpp-options"><ErrorMessage error={error} />
    <div className="plugin-forms-column"><PluginForms plugin={p} /></div><div className="plugin-options-column">
    {p.meta.settings?.map(s => <div className="hpp-setting" key={s.key}><label htmlFor={`setting-${s.key}`}>{s.label}<small>{s.description}</small></label><SettingInput setting={s} value={settings[s.key]} disabled={busy || !settingsLoaded} onChange={v => setSettings(old => ({ ...old, [s.key]: v }))} /><button disabled={busy || !settingsLoaded} onClick={() => void update("settings.set", { key: s.key, value: settings[s.key] })}>保存</button></div>)}
    {notice && <p role="status" className="hpp-muted">{notice}</p>}
    {!!endpoints.length && <label className="hpp-setting">站點線路<select value={p.endpoint?.id || ""} disabled={busy} onChange={e => void update("endpoint.set", { endpointId: e.target.value })}>{endpoints.map(e => <option value={e.id} key={e.id}>{e.label || e.id} · {e.url}</option>)}</select></label>}
    {p.enabled && p.methods.includes("endpoints.list") && <div className="hpp-distribution-buttons"><button disabled={busy} onClick={() => {
      setBusy(true); setError(""); void request<Endpoint[]>("endpoint.list", {id:p.meta.id,refresh:true}).then(async r=>{setEndpoints(r);setProbes([]);await reload();}).catch(e=>setError(pluginError(e))).finally(()=>setBusy(false));
    }}>刷新站點線路</button><button disabled={busy} onClick={() => {
      setBusy(true);setError("");void request<typeof probes>("endpoint.probe", {id:p.meta.id}).then(setProbes).catch(e=>setError(pluginError(e))).finally(()=>setBusy(false));
    }}>探測站點線路</button></div>}
    {!!probes.length && <ul className="hpp-probes">{probes.map(result=><li key={result.id}>{endpoints.find(e=>e.id===result.id)?.label||result.id} · {result.ok?`可達 · ${result.latencyMs} ms`:result.error||`HTTP ${result.status}`}</li>)}</ul>}
    <button onClick={() => void request<NonNullable<typeof connections>>("connections.recent", {id:p.meta.id}).then(setConnections).catch(e=>setError(pluginError(e)))}>{connections === null ? "查看最近連線" : "重新整理最近連線"}</button>
    {connections && <section aria-label="最近連線"><p className="hpp-muted">本次使用期間，插件透過宿主發出的最近 64 次連線嘗試。</p>
      {connections.length ? <ul>{connections.map((c,i)=><li key={i}><time>{new Date(c.at).toLocaleTimeString()}</time> · {c.domain} · {c.purpose}{c.blocked && " · 已攔截"}</li>)}</ul> : <p>暫無連線紀錄。</p>}
    </section>}
    <button onClick={() => void request<unknown[]>("logs", { id: p.meta.id }).then(setLogs).catch(e => setError(pluginError(e)))}>讀取運行紀錄</button>
    {!!logs.length && <pre className="hpp-logs">{logs.map(x => JSON.stringify(x)).join("\n")}</pre>}{children}</div>
  </div>;
}
function SettingInput({ setting: s, value, disabled, onChange }: { setting: Setting; value: unknown; disabled: boolean; onChange: (v: unknown) => void }) {
  const id = `setting-${s.key}`;
  if (s.type === "switch") return <input id={id} type="checkbox" disabled={disabled} checked={value === true} onChange={e => onChange(e.target.checked)} />;
  if (s.type === "select") return <select id={id} disabled={disabled} value={String(value ?? "")} onChange={e => onChange(e.target.value)}>{s.options?.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}</select>;
  return <input id={id} autoComplete="off" type={s.type === "number" ? "number" : s.type === "password" ? "password" : "text"} disabled={disabled} placeholder={s.placeholder} min={s.min} max={s.max} value={String(value ?? "")} onChange={e => onChange(s.type === "number" ? Number(e.target.value) : e.target.value)} />;
}
