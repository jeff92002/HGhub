import { useEffect, useRef, useState } from "react";
import { IChevR, IClose, ILink } from "../icons";
import { pluginCommand, pluginError } from "./client";
import { useHost } from "./HostContext";
import { registerBackHandler } from "../back";

type Mode = "system" | "custom" | "off";
type Config = { mode: Mode; url: string };
type Probe = { ok: boolean; ms: number; status?: number; error?: string };
const labels: Record<Mode, string> = { system: "跟隨系統", custom: "自定義", off: "直連" };

export default function ProxySettings() {
  const [saved, setSaved] = useState<Config | null>(null), [open, setOpen] = useState(false);
  useEffect(() => { let live = true; void pluginCommand<Config>("proxy.get").then(v => { if(live)setSaved(v); }).catch(()=>{}); return()=>{live=false;}; }, []);
  return <><button className="hg-proxy-setting" onClick={()=>setOpen(true)} aria-haspopup="dialog"><span className="hg-proxy-icon"><ILink size={17}/></span><span><b>代理訪問</b><small>{saved ? labels[saved.mode] : "設定應用使用的代理"}</small></span><IChevR size={16}/></button>
    {open&&<ProxyDialog onClose={()=>setOpen(false)} onSaved={v=>{setSaved(v);setOpen(false);}}/>}</>;
}

function ProxyDialog({ onClose, onSaved }: { onClose: () => void; onSaved: (v: Config) => void }) {
  const { sources } = useHost(), ref = useRef<HTMLDialogElement>(null), pending = useRef(false);
  const [mode, setMode] = useState<Mode>("system"), [url, setUrl] = useState("");
  const [ready, setReady] = useState(false), [busy, setBusy] = useState(""), [error, setError] = useState("");
  const [probe, setProbe] = useState<Probe | null>(null), [visible, setVisible] = useState(false);
  const targets = sources.filter(p=>p.endpoint?.url);
  const [target, setTarget] = useState(targets[0]?.endpoint?.url || "");
  const close = () => { if(!pending.current)onClose(); };
  const load = async () => { try { const v = await pluginCommand<Config>("proxy.get");setMode(v.mode);setUrl(v.url);setReady(true);setError(""); } catch(e){setError(pluginError(e));} };
  useEffect(() => { ref.current!.showModal(); void load(); const un = registerBackHandler(()=>{close();return true;}); return()=>{un();}; }, []);
  const run = async (action: "test" | "save") => {
    if(pending.current)return;pending.current=true;setBusy(action);setError("");setProbe(null);
    try {
      if(action==="test") setProbe(await pluginCommand<Probe>("proxy.test",{mode,url:mode==="custom"?url:"",target}));
      else { const v=await pluginCommand<Config>("proxy.set",{mode,url:mode==="custom"?url:""});onSaved(v); }
    } catch(e){setError(pluginError(e));} finally {pending.current=false;setBusy("");}
  };
  const disabled = !ready || !!busy;
  return <dialog className="hg-proxy-dialog" ref={ref} aria-labelledby="proxy-title" onCancel={e=>{e.preventDefault();close();}} onClick={e=>{if(e.target===e.currentTarget)close();}}>
    <header><h2 id="proxy-title"><ILink size={20}/>代理訪問</h2><button aria-label="關閉代理設定" disabled={!!busy} onClick={close}><IClose size={20}/></button></header>
    <p>僅應用於 HGhub 的插件、圖片與影片請求。測試當前設定後，保存即可生效。</p>
    <div className="hg-proxy-modes" aria-label="代理模式">{(["system","custom","off"] as const).map(m=><button key={m} disabled={disabled} aria-pressed={mode===m} onClick={()=>{setMode(m);setProbe(null);setError("");}}>{labels[m]}</button>)}</div>
    {mode==="custom" ? <><label>代理地址<input aria-label="代理地址" type={visible?"text":"password"} autoComplete="off" spellCheck={false} placeholder="http://127.0.0.1:7890" value={url} disabled={disabled} onChange={e=>{setUrl(e.target.value);setProbe(null);}}/></label><button className="hg-proxy-reveal" onClick={()=>setVisible(v=>!v)}>{visible?"隱藏地址":"顯示地址"}</button><p>支持 HTTP、HTTPS、SOCKS。手機上的 127.0.0.1 指手機自身；使用電腦代理請填寫電腦局域網地址。</p></> : <p>{mode==="system"?"沿用系統固定代理與環境變量。VPN / TUN 由操作系統接管。":"不使用應用層代理和代理環境變量；系統 VPN / TUN 仍由操作系統接管。"}已保存的自定義地址會保留。</p>}
    <p>嚴格安全模式只使用直連或系統 VPN / TUN，不使用應用層代理；自定義代理需先關閉嚴格安全模式。</p>
    <label>測試地址<input aria-label="測試地址" list="proxy-test-targets" type="url" placeholder="https://你的片源地址" value={target} disabled={disabled} onChange={e=>{setTarget(e.target.value);setProbe(null);}}/></label>
    <datalist id="proxy-test-targets">{targets.map(p=><option key={p.meta.id} value={p.endpoint!.url}>{p.meta.name}</option>)}</datalist>
    <p>測試僅檢查所填地址的 HTTP 連通性，不修改已保存的代理。</p>
    {error&&<p role="alert" className="hg-proxy-error">{error}{!ready&&<button onClick={()=>void load()}>重新讀取</button>}</p>}
    <p role="status">{busy==="test"?"正在測試連接…":probe?`${probe.ok?"連接正常":probe.error||"連接失敗"} · ${probe.ms} ms`:"保存後，新請求立即使用所選模式。"}</p>
    <footer><button disabled={disabled||!target.trim()} onClick={()=>void run("test")}>測試連接</button><button className="hg-watch-action" disabled={disabled} onClick={()=>void run("save")}>{busy==="save"?"保存中…":"保存代理"}</button></footer>
  </dialog>;
}
