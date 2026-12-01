const RELEASE_API = "https://api.github.com/repos/jeff92002/HGhub/releases/latest";
const RELEASE_PREFIX = "https://github.com/jeff92002/HGhub/releases/tag/";

export type AppRelease = { tag: string; url: string; available: boolean; windowsInstaller: boolean };

function compareNumeric(left: string, right: string): number {
  if (left.length !== right.length) return left.length > right.length ? 1 : -1;
  return left === right ? 0 : left > right ? 1 : -1;
}

function versionParts(value: string) {
  const match = /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([\da-zA-Z-]+(?:\.[\da-zA-Z-]+)*))?(?:\+[\da-zA-Z-]+(?:\.[\da-zA-Z-]+)*)?$/.exec(value);
  const prerelease = match?.[4]?.split(".") ?? [];
  if (!match || prerelease.some(part => /^0\d+$/.test(part))) throw new Error("無法識別版本號，請稍後重試");
  return { core: match.slice(1, 4), prerelease };
}

// SemVer precedence: numeric components, then prerelease identifiers; ignore build metadata.
export function compareVersions(left: string, right: string): number {
  const a = versionParts(left), b = versionParts(right);
  for (let i = 0; i < 3; i++) {
    const diff = compareNumeric(a.core[i], b.core[i]);
    if (diff !== 0) return diff;
  }
  if (!a.prerelease.length || !b.prerelease.length) return Number(!a.prerelease.length) - Number(!b.prerelease.length);
  for (let i = 0; i < Math.max(a.prerelease.length, b.prerelease.length); i++) {
    const x = a.prerelease[i], y = b.prerelease[i];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    if (x === y) continue;
    const nx = /^\d+$/.test(x), ny = /^\d+$/.test(y);
    if (nx && ny) return compareNumeric(x, y);
    if (nx !== ny) return nx ? -1 : 1;
    return x > y ? 1 : -1;
  }
  return 0;
}

export async function checkAppUpdate(currentVersion: string, signal: AbortSignal): Promise<AppRelease | null> {
  let response: Response;
  try {
    response = await fetch(RELEASE_API, {
      headers: { Accept: "application/vnd.github+json" },
      credentials: "omit", cache: "no-store", signal,
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw new Error("無法連接 GitHub，請檢查網絡後重試");
  }
  if (response.status === 404) return null;
  if (response.status === 429 || response.status === 403 && response.headers.get("x-ratelimit-remaining") === "0") {
    throw new Error("GitHub 請求次數已達上限，請稍後重試");
  }
  if (!response.ok) throw new Error(`檢查更新失敗（HTTP ${response.status}），請稍後重試`);
  let data;
  try { data = await response.json(); }
  catch { throw new Error("GitHub 返回的發佈資訊無效，請稍後重試"); }
  if (!data || typeof data.tag_name !== "string" || typeof data.html_url !== "string" || data.draft !== false || data.prerelease !== false) {
    throw new Error("GitHub 返回的發佈資訊無效，請稍後重試");
  }
  const available = compareVersions(data.tag_name, currentVersion) > 0;
  // Only offer the release page belonging to this repository and this exact tag.
  if (data.html_url !== RELEASE_PREFIX + data.tag_name && data.html_url !== RELEASE_PREFIX + encodeURIComponent(data.tag_name)) {
    throw new Error("GitHub 返回的發佈連結無效，請稍後重試");
  }
  const name = `HGhub_${data.tag_name.replace(/^v/, "")}_x64-setup.exe`;
  const windowsInstaller = Array.isArray(data.assets) && data.assets.some((asset: { name?: string; state?: string; digest?: string } | null) =>
    asset?.name === name && asset.state === "uploaded" && /^sha256:[a-f0-9]{64}$/i.test(asset.digest ?? ""));
  return { tag: data.tag_name, url: data.html_url, available, windowsInstaller };
}
