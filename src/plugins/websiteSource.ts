import template from "./websiteSourcePlugin.js?raw";

export const websiteSourceVersion = "1.1.0";

export async function makeWebsiteSource(input: string, label: string) {
  let url: URL;
  try {
    url = new URL(input.trim());
  } catch {
    throw { code: "INVALID_URL" };
  }
  if (url.protocol !== "https:" || url.username || url.password) {
    throw { code: "INVALID_URL" };
  }
  url.hash = "";
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(url.href));
  const key = Array.from(new Uint8Array(digest).slice(0, 16), b => b.toString(16).padStart(2, "0")).join("");
  const id = "website." + key;
  const name = label.trim() || url.hostname.slice(0, 60);
  const meta = { id, name, version: websiteSourceVersion, protocol: 1, homepage: url.origin, description: "從網站讀取影片，使用 HGhub 播放。" };
  const code = "export const meta = " + JSON.stringify(meta) + ";\nconst entryUrl = " + JSON.stringify(url.href) + ";\n" + template;
  return { id, code, host: url.host };
}
