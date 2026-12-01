// Only a video ID crosses into the native player. Discard tracking and share parameters.
export function youtubeVideoId(raw: string): string | undefined {
  let url: URL;
  try { url = new URL(raw.trim()); } catch { return; }
  if (url.protocol !== "https:" || url.username || url.password || url.port) return;
  const path = url.pathname.split("/");
  let id;
  if (url.hostname === "youtu.be" && path.length === 2) id = path[1];
  else if (["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com"].includes(url.hostname)) {
    if (url.pathname === "/watch") id = url.searchParams.get("v");
    else if (path.length === 3 && ["shorts", "live", "embed"].includes(path[1])) id = path[2];
  }
  return id && /^[A-Za-z0-9_-]{11}$/.test(id) ? id : undefined;
}
