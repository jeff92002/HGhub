import { useEffect, useRef, useState } from "react";
import { APP_VERSION, platform } from "../environment";
import { useHost } from "./HostContext";
import type { WebsiteIssue } from "./websiteDiagnostic";

export default function WebsiteIssueDialog() {
  const { plugins } = useHost();
  const [issues, setIssues] = useState<WebsiteIssue[]>([]);
  const [notice, setNotice] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const receive = (event: Event) => {
      const next = (event as CustomEvent<WebsiteIssue>).detail;
      setNotice("");
      setIssues(current => current.some(issue => issue.id === next.id && issue.host === next.host && issue.step === next.step && issue.code === next.code && issue.reason === next.reason) ? current : [...current, next]);
    };
    window.addEventListener("hpp.website.error", receive);
    return () => window.removeEventListener("hpp.website.error", receive);
  }, []);
  useEffect(() => { if (issues.length && !dialog.current?.open) dialog.current?.showModal(); }, [issues]);
  if (!issues.length) return null;
  const sections = issues.map(issue => {
    const homepage = plugins.find(p => p.meta.id === issue.id)?.meta.homepage;
    let host = issue.host;
    if (!host && homepage) { try { host = new URL(homepage).host; } catch { /* optional metadata */ } }
    return [`網站　${host || "未識別"}`, `步驟　${issue.step}`, `錯誤　${issue.code}`, issue.reason].join("\n");
  });
  const report = [`HGhub ${APP_VERSION} · ${platform}`, ...sections].join("\n\n");
  async function copy() {
    try { await navigator.clipboard.writeText(report); setNotice("已複製"); }
    catch { field.current?.focus(); field.current?.select(); setNotice("已選取訊息，請使用系統複製功能。"); }
  }
  return <dialog ref={dialog} className="website-issue refined-page" aria-labelledby="website-issue-title" onClose={() => setIssues([])}>
    <h2 id="website-issue-title">網站片源出錯</h2>
    <textarea aria-label="錯誤報告" ref={field} readOnly value={report} rows={6}/>
    <div><button onClick={() => void copy()}>複製錯誤訊息</button><button onClick={() => dialog.current?.close()}>關閉</button></div>
    <span role="status">{notice}</span>
  </dialog>;
}
