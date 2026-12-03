type Failure = { code?: string; message?: string; details?: { pageKind?: string } };
export interface WebsiteIssue { id?: string; host?: string; step: string; code: string; reason: string }

const reasons: Record<string, string> = {
  UNSUPPORTED: "未能從網站讀取可播放的影片連結或格式。",
  NETWORK: "連線失敗，請查看網域封鎖紀錄或稍後再試。",
  TIMEOUT: "網站未能在時限內回應。",
  NOT_FOUND: "影片或分集已從片單移除。",
  MEDIA_ERROR: "播放器未能播放可用的影片串流。",
  INVALID_URL: "請輸入不含帳戶密碼的完整 HTTPS 網址。",
};

export function showWebsiteIssue(step: string, error: unknown, source: {id?: string; host?: string}) {
  const failure = error as Failure | null;
  if (failure?.code === "CANCELLED") return;
  const reported = failure?.code || "";
  const code = /^[A-Z_]{2,40}$/.test(reported) ? reported : "UNKNOWN";
  // Copy diagnostic facts only. Native network errors can contain signed URLs.
  const message = String(failure?.message || "");
  const status = message.match(/\bHTTP\s+([1-5]\d\d)\b/i);
  let reason = reasons[code] || "片源未能完成這一步。";
  if (code === "UNSUPPORTED" && failure?.details?.pageKind === "embed") reason = "網頁只提供嵌入式播放器，未找到直接播放連結。";
  if (code === "UNSUPPORTED" && failure?.details?.pageKind === "script") reason = "網頁包含腳本，原始頁面沒有可識別的影片連結。";
  if (status) reason = "網站回應 HTTP " + status[1] + "。";
  else if (/HTML 資源預算超限/.test(message)) reason = "網頁超出 HTML 資源預算。";
  else if (/黑名單|白名單|封鎖|封鎖規則|blocked|denylist|allowlist/i.test(message)) reason = "連線被網域規則封鎖。";
  window.dispatchEvent(new CustomEvent<WebsiteIssue>("hpp.website.error", { detail: {...source, step, code, reason} }));
}

export function reportWebsiteFailure(id: string, step: string, error: unknown) {
  if (/^website\.[a-f0-9]{32}$/.test(id)) showWebsiteIssue(step, error, {id});
}
