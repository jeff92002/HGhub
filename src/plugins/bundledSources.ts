import type { InstalledPlugin } from "./client";
import type { usePluginRequests } from "./usePluginRequests";
export interface BundledSource { id: string; name: string; location: string }
export async function activateBundled(request: ReturnType<typeof usePluginRequests>, source: BundledSource) {
  const preview = await request<{token: string; items: {id: string; key: string}[]}>("distribution.preview", {locations: [source.location]});
  const item = preview.items.find(entry => entry.id === source.id);
  if (!item) {
    await request("distribution.discard", {token: preview.token});
    throw new Error("內置片源資料不符，請重新安裝 HGhub");
  }
  const result = await request<{items: {error?: unknown; plugin?: InstalledPlugin}[]}>("distribution.apply", {
    token: preview.token, selected: [item.key], installOnly: false,
  });
  const failure = result.items[0]?.error || result.items[0]?.plugin?.error;
  if (failure) throw failure;
}
