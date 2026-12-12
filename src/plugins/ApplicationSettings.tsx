import DomainProtection from "./DomainProtection";
import ProxySettings from "./ProxySettings";
import { playbackSources, SourcePicker } from "./ImmersiveHome";
import { IBack, IChevR, IGrid, ISettings, IMoon, ISun, IVolMute, IPlayF, IRefresh, ILockF, IHeart, IInfo } from "../icons";
import type { ReactNode } from "react";
import { Toggle } from "../components/ui";
import { useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { checkAppUpdate, type AppRelease } from "../appUpdates";
import { useStore, type Tab } from "../store";
import { APP_VERSION, isMobile, platform } from "../environment";
import { useHost } from "./HostContext";
import { BrowseFrame, Notice } from "./BrowsePages";
import { pluginError } from "./client";
import { usePluginRequests } from "./usePluginRequests";
import type { UpdatePolicy, UpdateState } from "./updateClient";
export default function ApplicationSettings({ onBack }: { onBack: () => void }) {
  const app = useStore(), host = useHost(), [error, setError] = useState("");
  const [picker, setPicker] = useState(false);
  const available = playbackSources(host.sources), selected = available.filter(p => host.prefs.homeIds.includes(p.meta.id));
  const request = usePluginRequests(), [resolverPrefs, setResolverPrefs] = useState<Record<string, string>>({}), [clearing, setClearing] = useState(false);
  useEffect(() => { let live = true; void request<Record<string, string>>("resolver.preferences.get").then(p => { if (live) setResolverPrefs(p); }).catch(e => { if (live) setError(pluginError(e)); }); return () => { live = false; }; }, [request]);
  const clearResolver = async (site?: string) => {
    setClearing(true); setError("");
    try {
      await request(site ? "resolver.preferences.set" : "resolver.preferences.clear", site ? { host: site, pluginId: null } : {});
      setResolverPrefs(await request<Record<string, string>>("resolver.preferences.get"));
    } catch (error) { setError(pluginError(error)); } finally { setClearing(false); }
  };
  const updatePolicy = async (changes: Partial<UpdatePolicy>) => {
    setClearing(true); setError("");
    try { await request("updates.policy.set", { ...host.updates.policy, ...changes }); await host.refreshUpdates(); }
    catch (e) { setError(pluginError(e)); } finally { setClearing(false); }
  };
  return <div className={"absolute inset-0 bg-bg flex flex-col legacy-settings refined-page"+(isMobile?" refined-mobile":"")}>
    <div className="shrink-0 relative overflow-hidden bg-s1" style={{paddingTop:"var(--sat, 0px)"}}>
      <div className="absolute inset-0 pointer-events-none" style={{background:"radial-gradient(90% 120% at 100% 0%, var(--p-pc) 0%, transparent 60%)",opacity:.32}}/>
      <div className="relative px-3 pt-2 pb-4"><button onClick={onBack} aria-label="返回" className="w-10 h-10 rounded-full flex items-center justify-center text-on hover:bg-s3 pressable"><IBack size={20}/></button>
        <div className="px-2 mt-1"><div className="flex items-center gap-2"><span className="w-9 h-9 rounded-(--r-sm) bg-pc text-on-pc flex items-center justify-center"><ISettings size={20}/></span><h1 className="text-[24px] font-bold tracking-wide text-on">設定</h1></div><p className="text-[11px] text-mut mt-1">外觀 · 播放 · 插件 · 本地資料</p></div>
      </div>
    </div>
    <nav className="hg-settings-links" aria-label="設定分類">
      {([["播放","播放"],["片源","片源"],["網絡與私隱","網絡"],["更新","HGhub 程式更新"]] as const).map(([label,title]) =>
        <button key={title} onClick={e => {
          const section = e.currentTarget.closest(".legacy-settings")?.querySelector<HTMLElement>(`[data-section="${title}"]`);
          section?.focus({preventScroll:true}); section?.scrollIntoView({block:"start"});
        }}>{label}</button>)}
    </nav>
    <div className="flex-1 min-h-0 scroll-y px-4 pt-1 pb-10"><div className="refined-settings-grid"><Notice error={error||app.error}/><div className="refined-settings-column">
      <Section title="外觀"><Setting icon={app.theme==="dark"?<IMoon size={16}/>:<ISun size={16}/>} title="深色外觀" description="切換應用的深色與淺色外觀"><Toggle label="深色外觀" on={app.theme==="dark"} onChange={on=>app.setTheme(on?"dark":"light")}/></Setting>
        <Setting icon={<IGrid size={16}/>} title="介面字體"><select className="settings-select" aria-label="介面字體" value={host.prefs.largeText ? "large" : "standard"} onChange={e=>host.setPrefs({largeText:e.target.value === "large"})}><option value="standard">標準</option><option value="large">大字</option></select></Setting>
        <Setting icon={<IGrid size={16}/>} title="分類排版"><select className="settings-select" aria-label="分類排版" value={app.cardColumns} onChange={e=>app.setCardColumns(Number(e.target.value))}><option value={0}>清單與詳情</option>{[4,5,6,7,8].map(n=><option value={n} key={n}>每行 {n} 張海報</option>)}</select></Setting>
        <Setting icon={<IGrid size={16}/>} title="啓動後打開"><select className="settings-select" aria-label="啓動後打開" value={app.startPage} onChange={e=>app.setStartPage(e.target.value as Tab)}><option value="home">首頁</option><option value="search">搜尋</option><option value="category">分類</option><option value="profile">我的</option></select></Setting>
      </Section>
      <Section title="播放">
        <Setting icon={<IPlayF size={16}/>} title="首頁自動播放" description="關閉後，首頁會顯示最近觀看及收藏"><Toggle label="首頁自動播放" on={host.prefs.homeAutoPlay} onChange={homeAutoPlay=>host.setPrefs({homeAutoPlay})}/></Setting>

        <Setting icon={<IVolMute size={16}/>} title="啓動時靜音" description="每次啓動預設靜音，下次啓動生效"><Toggle label="啓動時靜音" on={app.muteOnStartup} onChange={app.setMuteOnStartup}/></Setting>
        <Setting icon={<IPlayF size={16}/>} title="自動播放下一條" description="播完後繼續下一集或下一部作品"><Toggle label="自動播放下一條" on={host.prefs.autoNext} onChange={autoNext=>host.setPrefs({autoNext})}/></Setting>
        <Setting icon={<IRefresh size={16}/>} title="播放失敗後嘗試其他播放流" description="嘗試當前來源可用的其他播放流"><Toggle label="播放失敗後嘗試其他播放流" on={host.prefs.playbackFallback} onChange={playbackFallback=>host.setPrefs({playbackFallback})}/></Setting>
      </Section>
      <Section title="片源">
        <button className="w-full text-left" onClick={()=>setPicker(true)} aria-haspopup="dialog"><Setting icon={<IGrid size={16}/>} title="首頁播放片源" description={host.prefs.homeMode==="all"?`全部片源 · ${available.length} 個`:host.prefs.homeMode==="single"?selected[0]?.meta.name||"尚未選擇片源":`已選擇 ${selected.length} 個片源`}><IChevR size={15}/></Setting></button>
        <Setting icon={<ILockF size={16}/>} title="顯示成人內容" description="控制來源中的成人內容展示"><Toggle label="顯示成人內容" on={host.prefs.mature} onChange={mature=>host.setPrefs({mature})}/></Setting>
      </Section>
      </div><div className="refined-settings-column"><Section title="本地資料"><Setting icon={<IHeart size={16}/>} title="我的片庫" description={`${host.library.filter(e=>e.favorite).length} 部收藏 · ${host.library.filter(e=>e.lastProgress).length} 條觀看記錄`}/>
        <details className="px-3.5 py-3 hpp-resolver-preferences" aria-label="解析器站點偏好"><summary className="text-[12.5px] cursor-pointer">解析器站點偏好</summary><div className="mt-3 text-xs text-mut">
          {Object.entries(resolverPrefs).map(([site,id])=><div className="flex gap-2 py-2" key={site}><span className="flex-1 break-all">{site} · {host.plugins.find(p=>p.meta.id===id)?.meta.name||id}</span><button aria-label={`忘記 ${site} 的解析器`} disabled={clearing} onClick={()=>void clearResolver(site)}>忘記</button></div>)}
          {!Object.keys(resolverPrefs).length&&<p>暫無記住的站點。</p>}<button className="mt-3 text-primary" disabled={clearing||!Object.keys(resolverPrefs).length} onClick={()=>void clearResolver()}>清空解析器偏好</button>
        </div></details>
      </Section>
      <Section title="網絡"><DomainProtection/><ProxySettings/><Setting icon={<ILockF size={16}/>} title="嚴格安全模式" description="用於插件與媒體請求。自建服務需要訪問局域網時可關閉。"><Toggle label="嚴格安全模式" on={app.strictSecurity} disabled={!app.strictSecurityReady||app.securityPending} onChange={on=>void app.setStrictSecurity(on).catch(e=>setError(pluginError(e)))}/></Setting></Section>
      <Section title="觀看進度私隱">
        <p className="px-3.5 py-3 text-xs text-mut">預設只在本機記住播放位置。開啟後，所選片源可收到影片、集數及播放位置。</p>
        {host.plugins.filter(p=>p.methods.includes("progress.report")).map(p=><Setting key={p.meta.id} icon={<ILockF size={16}/>} title={p.meta.name} description={p.meta.id}><Toggle label={`向 ${p.meta.name} 回報觀看進度`} on={host.prefs.progressSourceIds.includes(p.meta.id)} onChange={allow=>host.setPrefs({progressSourceIds:allow ? [...new Set([...host.prefs.progressSourceIds,p.meta.id])] : host.prefs.progressSourceIds.filter(id=>id!==p.meta.id)})}/></Setting>)}
        {!host.plugins.some(p=>p.methods.includes("progress.report")) && <p className="px-3.5 py-3 text-xs text-mut">目前沒有支援進度回報的片源。</p>}
      </Section>
      <Section title="HGhub 程式更新"><Setting icon={<IInfo size={16}/>} title={`HGhub ${APP_VERSION}`} description="由用戶自行導入內容源與解析器的插件影片播放器"/><AppUpdateSetting/></Section>
      <Section title="插件更新">
        <ManualPluginCheck/>
        <Setting icon={<IRefresh size={16}/>} title="啓動時自動檢查插件更新" description="同一地址的自動檢查至少間隔 24 小時"><Toggle label="啓動時自動檢查插件更新" on={host.updates.policy.checkOnStartup} disabled={clearing} onChange={checkOnStartup=>void updatePolicy({checkOnStartup})}/></Setting>
        <Setting icon={<IGrid size={16}/>} title="自動安裝插件更新" description="在當前播放結束後安裝更高版本"><Toggle label="自動安裝插件更新" on={host.updates.policy.autoInstall} disabled={clearing} onChange={autoInstall=>void updatePolicy({autoInstall})}/></Setting>
      </Section>
    </div></div></div>
    {picker&&<SourcePicker plugins={available} close={()=>setPicker(false)} manage={()=>app.push({kind:"plugins"})}/>}
  </div>;
}

function ManualPluginCheck() {
  const host = useHost(), app = useStore(), request = usePluginRequests();
  const [busy, setBusy] = useState(false), [message, setMessage] = useState("");
  const [available, setAvailable] = useState(false);
  async function check() {
    setBusy(true); setAvailable(false); setMessage("正在檢查已安裝嘅插件…");
    try {
      const {preview, statuses} = await request<{preview:{token:string}; statuses:UpdateState["checks"]}>(
        "updates.check", {ids:host.plugins.map(p => p.meta.id)});
      await request("distribution.discard", {token:preview.token});
      await host.refreshUpdates();
      const groups = [["available","有更新"],["current","已是最新"],["noSource","沒有更新地址"],["failed","檢查失敗"]] as const;
      setMessage(groups.map(([status,label]) => {
        const count = statuses.filter(s => s.status === status).length;
        return count ? label+" "+count+" 個" : "";
      }).filter(Boolean).join(" · ") || "沒有已安裝的插件");
      setAvailable(statuses.some(s => s.status === "available"));
    } catch (e) { setMessage(pluginError(e)); } finally { setBusy(false); }
  }
  return <Setting icon={<IRefresh size={16}/>} title="手動檢查" description={<span role="status">{host.plugins.length ? message : "沒有已安裝的插件"}</span>}>
    <div className="flex flex-wrap gap-2">
      <button className="settings-select pressable" disabled={busy || !host.plugins.length} onClick={() => void check()}>{busy ? "檢查中…" : "立即檢查插件更新"}</button>
      {available && <button className="settings-select pressable" onClick={() => app.push({kind:"plugins",initialTab:"import"})}>查看可用更新</button>}
    </div>
  </Setting>;
}


type UpdateProgress = { phase: "downloading" | "verifying" | "installing"; downloaded: number; total: number };
const mb = (bytes: number) => (bytes / 1_000_000).toFixed(1);
function updateStatus(progress: UpdateProgress | null) {
  if (!progress) return "正在連接 GitHub…";
  switch (progress.phase) {
    case "downloading": return `正在下載 ${mb(progress.downloaded)} / ${mb(progress.total)} MB`;
    case "verifying": return "下載完成，正在核對 SHA-256…";
    case "installing": return "驗證成功，正在啟動安裝程式…";
  }
}
function AppUpdateSetting() {
  const [checking, setChecking] = useState(false), [opening, setOpening] = useState(false);
  const [message, setMessage] = useState("從 jeff92002/HGhub 檢查正式版本"), [error, setError] = useState("");
  const [release, setRelease] = useState<AppRelease | null>(null);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => { active.current?.abort(); active.current = null; }, []);
  const check = async () => {
    if (active.current) return;
    const controller = new AbortController();
    active.current = controller;
    setChecking(true); setError(""); setRelease(null); setMessage("正在檢查更新…");
    const timeout = window.setTimeout(() => controller.abort(), 15_000);
    try {
      const result = await checkAppUpdate(APP_VERSION, controller.signal);
      if (active.current !== controller) return;
      setRelease(result);
      setMessage(result ? result.available ? `發現新版本 ${result.tag}${platform === "windows" && !result.windowsInstaller ? " · 尚未有可驗證的 Windows 安裝檔" : ""}` : `暫無更新 · 最新發佈 ${result.tag}` : "暫無正式發佈版本");
    } catch (e) {
      if (active.current !== controller) return;
      setMessage("檢查未完成");
      setError(controller.signal.aborted ? "檢查超時，請重試" : e instanceof Error ? e.message : "檢查更新失敗，請重試");
    } finally {
      window.clearTimeout(timeout);
      if (active.current === controller) { active.current = null; setChecking(false); }
    }
  };
  const windows = platform === "windows";
  const update = async () => {
    if (!release?.available || opening) return;
    setOpening(true); setProgress(null); setError("");
    try {
      if (windows) {
        const channel = new Channel<UpdateProgress>();
        channel.onmessage = setProgress;
        await invoke<void>("install_app_update", { tag: release.tag, onProgress: channel });
      }
      else await invoke<void>("open_url", { url: release.url });
    } catch (e) {
      setError(windows ? String(e) : "無法開啟瀏覽器，請重試");
    } finally { setOpening(false); }
  };
  return <div>
    <Setting icon={<IRefresh size={16}/>} title="檢查更新" description={<span role="status">{opening && windows ? updateStatus(progress) : message}</span>}>
      <div className="flex flex-col items-end gap-2 text-[12px] text-primary">
        {release?.available && (!windows || release.windowsInstaller) && <button className="pressable disabled:opacity-50" disabled={opening || checking} onClick={() => void update()}>{windows ? opening ? "更新中…" : "下載並安裝" : opening ? "正在開啟…" : "前往發佈頁"}</button>}
        <button className="pressable disabled:opacity-50" disabled={checking || opening} onClick={() => void check()}>{checking ? "檢查中…" : release ? "重新檢查" : "檢查更新"}</button>
      </div>
    </Setting>
    {error && <div className="px-3.5 pb-3"><Notice error={error}/></div>}
  </div>;
}

// Reused Settings row/section structure from 5f88442.
function Section({title,children}:{title:string;children:ReactNode}) {return <div className="refined-settings-group" data-section={title} tabIndex={-1}><h2 className="text-[10.5px] font-semibold text-dim tracking-wide px-1 mt-4 mb-1.5">{title}</h2><section className="rounded-(--r-md) bg-s2 divide-y divide-s3">{children}</section></div>;}
function Setting({icon,title,description,children}:{icon:ReactNode;title:string;description?:ReactNode;children?:ReactNode}) {return <div className="flex items-center gap-3 px-3.5 py-3"><span className="shrink-0 w-8 h-8 rounded-full bg-s3 flex items-center justify-center text-primary">{icon}</span><div className="flex-1 min-w-0"><div className="text-[12.5px] text-on">{title}</div>{description&&<div className="text-[10.5px] text-mut">{description}</div>}</div><div className="shrink-0 flex">{children}</div></div>;}
