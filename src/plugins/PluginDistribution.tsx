import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { pluginCommand, pluginError, type InstalledPlugin } from "./client";
import type { PluginFailure } from "./protocol";
import { usePluginRequests } from "./usePluginRequests";
import { useHost } from "./HostContext";
import { makeWebsiteSource, websiteSourceVersion } from "./websiteSource";
import { showWebsiteIssue } from "./websiteDiagnostic";
import { platform } from "../environment";

interface ImportItem {
  key: string; id: string; name: string; description: string; version: string; source: string;
  installedVersion?: string; error?: PluginFailure;
}
interface Preview { token: string; name: string; description: string; items: ImportItem[]; updatesOnly: boolean; subscriptions: { location: string; name: string; description: string }[] }
interface Outcome { key: string; id: string; plugin?: InstalledPlugin; error?: PluginFailure }
interface UpdateStatus { id: string; status: "current" | "available" | "failed" | "noSource"; error?: PluginFailure }
const newer = (next: string, current?: string) => {
  if (!current) return true;
  const a = next.split(".").map(Number), b = current.split(".").map(Number);
  for (let i = 0; i < 3; i++) if ((a[i] || 0) !== (b[i] || 0)) return (a[i] || 0) > (b[i] || 0);
  return false;
};

export default function PluginDistribution({ plugins, reload }: { plugins: InstalledPlugin[]; reload: () => Promise<void> }) {
  const request = usePluginRequests();
  const host = useHost();
  const [location, setLocation] = useState(""), [code, setCode] = useState("");
  const [website, setWebsite] = useState(""), [websiteName, setWebsiteName] = useState("");
  const [websiteUpgrade, setWebsiteUpgrade] = useState<InstalledPlugin | null>(null);
  const [websiteStatus, setWebsiteStatus] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null), [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false), [error, setError] = useState("");
  const [downgrade, setDowngrade] = useState(false), [installOnly, setInstallOnly] = useState(true);
  const [report, setReport] = useState<Outcome[]>([]), [updates, setUpdates] = useState<UpdateStatus[]>([]);
  const [directoryFiles, setDirectoryFiles] = useState<{ name: string; location: string }[]>([]);
  const token = useRef<string | null>(null);
  useEffect(() => () => { if (token.current) void pluginCommand("distribution.discard", { token: token.current }).catch(() => {}); }, []);
  const replacePreview = (next: Preview | null, changedOnly = false, selectAll = true) => {
    if (token.current && token.current !== next?.token) void pluginCommand("distribution.discard", { token: token.current }).catch(() => {});
    token.current = next?.token || null; setPreview(next); setSelected(next?.items.filter(i => selectAll && !i.error && (!changedOnly || newer(i.version, i.installedVersion))).map(i => i.key) || []);
  };
  const run = async (work: () => Promise<void>) => {
    setBusy(true); setError("");
    try { await work(); } catch (e) { setError(pluginError(e)); }
    finally { setBusy(false); }
  };
  const addWebsite = (upgrade?: InstalledPlugin) => run(async () => {
    setWebsiteUpgrade(null);
    setWebsiteStatus("");
    let source: { id?: string; host?: string } = {};
    let step = "檢查網址";
    try {
      const generated = await makeWebsiteSource(website, upgrade?.meta.name || websiteName);
      source = { id: generated.id, host: generated.host };
      step = "建立片源";
      const existing = plugins.find(p => p.meta.id === generated.id);
      if (upgrade && generated.id !== upgrade.meta.id) throw new Error("網址已變更，請重新選擇要更新的片源。");
      const plugin = upgrade
        ? await request<InstalledPlugin>("import.revise", {code: generated.code, revision: upgrade.revision})
        : existing || await request<InstalledPlugin>("import", {code: generated.code, installOnly});
      if (!existing || upgrade) await reload();
      else if (newer(websiteSourceVersion, existing.meta.version) && existing.meta.homepage === new URL(website).origin && !existing.source && !existing.origin) setWebsiteUpgrade(existing);
      if (plugin.error) throw plugin.error;
      if (!plugin.enabled) { setWebsiteStatus("這個網址已加入，可在已安裝插件中啟用。"); return; }
      step = "讀取片單";
      setWebsiteStatus("已加入，正在讀取片單…");
      await request("call", { id: generated.id, method: "catalog.list", args: { categoryId: "videos", limit: 1 } });
      setWebsiteStatus(`已可在「分類」選擇「${plugin.meta.name}」查看影片。`);
    } catch (e) {
      setWebsiteStatus(step === "讀取片單" ? "片源已保留。可修改網址或再試一次。" : "");
      showWebsiteIssue(step, e, source);
    }
  });
  const readLocations = async (locations: string[], selectAll = true) => {
    if (!locations.length) return;
    setReport([]); setUpdates([]);
    replacePreview(await request<Preview>("distribution.preview", { locations }), false, selectAll);
  };
  const apply = () => run(async () => {
    if (!preview) return;
    const result = await request<{ items: Outcome[] }>("distribution.apply", { token: preview.token, selected, allowDowngrade: downgrade, installOnly });
    token.current = null; setPreview(null); setReport(result.items); setUpdates([]); await reload();
  });
  return <div className="plugin-distribution-grid">
    <section className="hpp-subscriptions" aria-label="插件訂閲"><div className="hpp-section-title"><h2>插件訂閲</h2><span>{host.updates.subscriptions.length} 個列表</span></div>
      {host.updates.subscriptions.length ? host.updates.subscriptions.map(subscription => <div className="hpp-subscription" key={subscription.id}><div><strong>{subscription.name}</strong><small>{subscription.location}</small>{subscription.description && <p>{subscription.description}</p>}</div>
        <button disabled={busy} onClick={() => void run(async () => { setUpdates([]); setReport([]); replacePreview(await request<Preview>("subscriptions.refresh", { id: subscription.id }), true); })}>刷新訂閲 · {subscription.name}</button>
        <button disabled={busy} onClick={() => void run(async () => { await request("subscriptions.remove", { id: subscription.id }); await host.refreshUpdates(); })}>取消訂閲 · {subscription.name}</button></div>) : <p className="hpp-muted">讀取遠程插件列表後，可將其保存為訂閲。刷新後勾選新增插件或更新。</p>}
    </section>
    {host.updates.items.length>0&&<section className="hpp-update-queue" aria-label="插件更新隊列"><h2>插件更新</h2>{host.updates.items.map(item => <div className="hpp-subscription" key={item.id}><div><strong>{item.name} · v{item.version}</strong><small>{item.error?.message || ({available:"有新版本",deferred:"等待播放結束後安裝",installed:"已更新",current:"已是此版本或更高版本",failed:"更新失敗，可重新檢查或恢復上一版本"})[item.status]}</small></div>
      {["available","deferred"].includes(item.status)&&<button disabled={busy} onClick={() => void run(async () => { await request("updates.install", { ids: [item.id] }); await host.refreshUpdates(); await reload(); })}>安裝更新 · {item.name}</button>}
      <button disabled={busy} onClick={() => void run(async () => { await request("updates.dismiss", { id: item.id }); await host.refreshUpdates(); })}>忽略更新 · {item.name}</button>
    </div>)}</section>}
    <section className="hpp-import"><div><h2>從網址導入插件或訂閲列表</h2></div>
      <form className="hpp-distribution-location" onSubmit={e => { e.preventDefault(); void run(() => readLocations([location.trim()])); }}>
        <input aria-label="插件或列表地址" placeholder="HTTPS 插件、ZIP 或目錄網址" value={location} onChange={e => setLocation(e.target.value)} />
        <button disabled={busy || !location.trim()}>讀取列表或插件</button>
        <button type="button" disabled={busy} onClick={() => void run(() => readLocations(["https://raw.githubusercontent.com/guoapp-modules/index/main/index.json"], false))}>瀏覽小果模組目錄</button>
      </form>
      <div className="hpp-distribution-buttons"><label className="hpp-check"><input type="checkbox" checked={downgrade} disabled={busy} onChange={e => setDowngrade(e.target.checked)} />允許導入更低版本</label>
        <label className="hpp-check"><input type="checkbox" checked={installOnly} disabled={busy} onChange={e => setInstallOnly(e.target.checked)} />僅安裝，暫不啓用</label></div>
      <form className="website-source-form" onSubmit={e => { e.preventDefault(); void addWebsite(); }}>
        <h2>網站轉片源</h2>
        <label>網站或影片網址<input disabled={busy} placeholder="https://…" value={website} onChange={e => { setWebsite(e.target.value); setWebsiteUpgrade(null); setWebsiteStatus(""); }}/></label>
        <label>片源名稱（選填）<input disabled={busy} maxLength={60} value={websiteName} onChange={e => setWebsiteName(e.target.value)}/></label>
        <button className="primary" disabled={busy || !website.trim()}>建立網站片源</button>
        {websiteUpgrade && <button type="button" disabled={busy} onClick={() => void addWebsite(websiteUpgrade)}>用新版內置範本取代「{websiteUpgrade.meta.name}」</button>}
        {websiteStatus && <p role="status">{websiteStatus}</p>}
      </form>
      {busy && <button onClick={() => request.cancelAll()}>取消當前操作</button>}
    </section>
    <section className="plugin-local-import"><h2>本地檔案與開發調試</h2>      <div className="hpp-distribution-buttons">
        <button className="primary" disabled={busy} onClick={() => void run(async () => readLocations(await invoke<string[]>("pick_plugin_files")))} title="支援 JS、JSON 同小果 ZIP">選擇插件檔案</button>
        {platform === "android" && <button disabled={busy} onClick={() => void run(async () => setDirectoryFiles(await invoke<{ name: string; location: string }[]>("pick_plugin_directory")))}>選擇列表所在目錄</button>}
        <button disabled={busy || !plugins.length} onClick={() => void run(async () => {
          setReport([]); const result = await request<{ preview: Preview; statuses: UpdateStatus[] }>("updates.check", { ids: plugins.map(p => p.meta.id) });
          replacePreview(result.preview.items.length ? result.preview : null); if (!result.preview.items.length) void pluginCommand("distribution.discard", { token: result.preview.token });
          setUpdates(result.statuses);
        })}>檢查插件更新</button>
      </div>
      {directoryFiles.length > 0 && <div className="hpp-distribution-buttons" aria-label="目錄中的插件列表">{directoryFiles.map(file => <button key={file.location} disabled={busy} onClick={() => void run(async () => { await readLocations([file.location]); setDirectoryFiles([]); })}>{file.name}</button>)}<button disabled={busy} onClick={() => setDirectoryFiles([])}>關閉目錄</button></div>}
      <details><summary>粘貼代碼導入</summary><textarea aria-label="插件代碼" placeholder="export const meta = …" spellCheck={false} value={code} onChange={e => setCode(e.target.value)} />
        <button disabled={busy || !code.trim()} onClick={() => void run(async () => {
          const plugin = await request<InstalledPlugin>("import", { code, allowDowngrade: downgrade, installOnly });
          replacePreview(null); setReport([{ key: plugin.meta.id, id: plugin.meta.id, plugin }]); await reload();
        })}>導入代碼</button>
      </details>
</section>
    {error && <div className="hpp-error" role="alert">{error}</div>}
    {preview && <section className="hpp-distribution-preview" aria-label="插件導入預覽"><div className="hpp-section-title"><h2>{preview.name}</h2><span>{preview.items.length} 個條目</span></div><p className="hpp-muted">{preview.description}</p>
      {preview.subscriptions?.map(subscription => <button key={subscription.location} disabled={busy || host.updates.subscriptions.some(s => s.location === subscription.location)} onClick={() => void run(async () => { await request("subscriptions.save", { token: preview.token, location: subscription.location }); await host.refreshUpdates(); })}>{host.updates.subscriptions.some(s => s.location === subscription.location) ? "已保存訂閲" : `保存訂閲 · ${subscription.name}`}</button>)}
      <label className="hpp-check"><input type="checkbox" disabled={busy} checked={preview.items.some(i => !i.error) && preview.items.filter(i => !i.error).every(i => selected.includes(i.key))} onChange={e => setSelected(e.target.checked ? preview.items.filter(i => !i.error).map(i => i.key) : [])} />全選可安裝條目</label>
      <div className="hpp-distribution-items">{preview.items.map(item => <label key={item.key} className="hpp-distribution-item">
        <input type="checkbox" aria-label={`選擇 ${item.name}`} checked={selected.includes(item.key)} disabled={busy || !!item.error} onChange={e => setSelected(old => e.target.checked ? [...old, item.key] : old.filter(k => k !== item.key))} />
        <span><strong>{item.name}</strong><small>{item.id} {item.version && `· v${item.version}`}{item.installedVersion && ` · 已安裝 v${item.installedVersion}`}</small>{item.description && <small>{item.description}</small>}<small>{item.source}</small>{item.error && <small className="hpp-danger">{item.error.message}</small>}</span>
      </label>)}</div>
      <div className="hpp-distribution-buttons"><button className="primary" disabled={busy || !selected.length} onClick={() => void apply()}>{preview.updatesOnly ? "安裝所選更新" : "導入所選插件"}（{selected.length}）</button><button disabled={busy} onClick={() => replacePreview(null)}>關閉預覽</button></div>
    </section>}
    {!!report.length && <section className="hpp-distribution-results" aria-label="插件導入結果"><h3>導入結果</h3>{report.map(item => <p key={item.key} className={item.error || item.plugin?.error ? "hpp-danger" : "hpp-muted"}>
      {item.plugin?.meta.name || item.id || "檔案"} · {item.error ? item.error.message : item.plugin?.error ? `已安裝，初始化失敗：${item.plugin.error.message}` : item.plugin?.enabled ? "已安裝並啓用" : "已安裝，未啓用"}
    </p>)}</section>}
    {!!updates.length && <section className="hpp-distribution-results" aria-label="插件更新檢查結果"><h3>更新檢查</h3>{updates.map((item, i) => <p className={item.status === "failed" ? "hpp-danger" : "hpp-muted"} key={item.id + i}>
      {plugins.find(p => p.meta.id === item.id)?.meta.name || item.id} · {item.error?.message || (item.status === "available" ? "有新版本，可在上方選擇安裝" : item.status === "noSource" ? "沒有更新地址" : "已是最新版本")}
    </p>)}</section>}
  </div>;
}
