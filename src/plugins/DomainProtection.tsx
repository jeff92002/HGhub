import { useEffect, useState } from "react";
import { pluginCommand, pluginError } from "./client";
import { ICheck, IRefresh, ITrash } from "../icons";
import "./domain-protection.css";

type Rules = { whitelistOnly: boolean; blacklist: string[]; whitelist: string[] };
type Owner = { pluginId: string; pluginName: string; domain: string };
type Event = Owner & { at: number; purpose: string; reason: string | null };
type Summary = Owner & { attempts: number; blocked: number };
type Activity = { recent: Event[]; blocked: Event[]; domains: Summary[] };
type View = keyof Activity;
const labels: Record<View,string> = { domains: "所有域名", recent: "最近連線", blocked: "封鎖紀錄" };
const lines = (value: string) => value.split(/\r?\n/).map(s => s.trim()).filter(Boolean);

export default function DomainProtection() {
  const [rules, setRules] = useState<Rules | null>(null);
  const [black, setBlack] = useState(""), [white, setWhite] = useState("");
  const [only, setOnly] = useState(false);
  const [activity, setActivity] = useState<Activity | null>(null);
  const [view, setView] = useState<View>("domains"), [limit,setLimit] = useState(40);
  const [error,setError] = useState(""), [message,setMessage] = useState(""), [busy,setBusy] = useState(false);
  function showRules(value: Rules) {
    setRules(value); setBlack(value.blacklist.join("\n")); setWhite(value.whitelist.join("\n")); setOnly(value.whitelistOnly);
  }
  async function run(action: () => Promise<void>) {
    setBusy(true); setError(""); setMessage("");
    try { await action(); } catch (e) { setError(pluginError(e)); } finally { setBusy(false); }
  }
  const refresh = async () => { setActivity(await pluginCommand<Activity>("domains.activity")); };
  const load = () => run(async () => { showRules(await pluginCommand<Rules>("domains.get")); await refresh(); });
  useEffect(() => { void load(); }, []);
  const save = () => run(async () => {
    showRules(await pluginCommand<Rules>("domains.set", { whitelistOnly: only, blacklist: lines(black), whitelist: lines(white) }));
    setMessage("已儲存，新連線會使用呢份名單。");
  });
  return <section className="domain-panel" aria-label="域名防護與連線紀錄">
    <h3>域名防護與連線紀錄</h3>
    <p>規則適用於插件請求、影片同封面、插件下載，以及 Windows 登入頁同內置 YouTube 嘅網頁請求。應用程式更新、手動代理測試同外部程式由各自管理。</p>
    <p>每行一個域名，包括佢嘅子域名。黑名單優先。</p>
    <fieldset disabled={!rules || busy}>
      <label>黑名單<textarea rows={3} placeholder="example.com" value={black} onChange={e=>{setBlack(e.target.value);setMessage("");}}/></label>
      <label><input type="checkbox" checked={only} onChange={e=>{setOnly(e.target.checked);setMessage("");}}/> 只允許白名單連線</label>
      <label>白名單<textarea rows={3} placeholder="media.example.org" value={white} onChange={e=>{setWhite(e.target.value);setMessage("");}}/></label>
      {only && !lines(white).length && <p>白名單留空會封鎖所有受管連線。</p>}
      <button className="domain-save" onClick={()=>void save()}><ICheck size={16}/>儲存域名設定</button>
    </fieldset>
    {error && <p role="alert">{error}{!rules && <button onClick={()=>void load()}>重新讀取</button>}</p>}
    {message && <p role="status">{message}</p>}
    <div className="domain-log">
      <h4>網絡紀錄</h4>
      <p>域名按插件統計，最多保留 512 項，滿額後先移除最早加入嘅項目。最近連線同封鎖紀錄各保留 512 次，關閉程式後清空。</p>
      <nav aria-label="網絡紀錄種類">{(Object.keys(labels) as View[]).map(key =>
        <button key={key} aria-pressed={view===key} onClick={()=>{setView(key);setLimit(40);}}>{labels[key]}</button>)}</nav>
      <div className="domain-log-actions"><button disabled={busy} onClick={()=>void run(refresh)}><IRefresh size={16}/>重新整理紀錄</button>
        <button className="domain-clear" disabled={busy || !activity?.domains.length} onClick={()=>void run(async()=>{await pluginCommand("domains.clear");await refresh();})}><ITrash size={16}/>清空網絡紀錄</button></div>
      {activity && (activity[view].length ? <><ul>{activity[view].slice(0,limit).map((row,i)=><li key={i}>
        <strong>{row.domain}</strong> · {row.pluginName} <small>({row.pluginId})</small><br/>
        {"attempts" in row ? <>共 {row.attempts} 次 · 已封鎖 {row.blocked} 次</> :
          <>{new Date(row.at).toLocaleString()} · {row.purpose} · {row.reason ? "已攔截 · "+row.reason : "允許嘗試連線"}</>}
      </li>)}</ul>{activity[view].length>limit && <button onClick={()=>setLimit(n=>n+40)}>顯示更多</button>}</> : <p>暫無紀錄。</p>)}
    </div>
  </section>;
}
