import { platform } from '../environment';
import { useStore } from '../store';
import { youtubeVideoId } from '../youtube';
import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { pluginError, type ExternalMedia } from './client';

export default function ExternalPlayback({ target }: { target: ExternalMedia }) {
  const { push } = useStore();
  // The native host canonicalizes the URL before returning the selection.
  const destination = target.url;
  const videoId = platform === "windows" ? youtubeVideoId(destination) : undefined;
  const [busy, setBusy] = useState(false), [message, setMessage] = useState('');
  const [dismissed, setDismissed] = useState(false);
  const open = async () => {
    if (target.expiresAt && target.expiresAt <= Date.now()) {
      setMessage('地址已過期，請刷新播放後再打開。'); return;
    }
    if (videoId) { push({kind:'youtube',videoId,pluginId:target.pluginId}); return; }
    setBusy(true); setMessage('');
    try { await invoke('open_external_media', { url: destination, pluginId: target.pluginId }); setMessage('已交給系統打開。'); }
    catch (error) { setMessage(pluginError(error)); }
    finally { setBusy(false); }
  };
  if (dismissed) return null;
  return <section className="hpp-notice max-h-[50vh] overflow-y-auto" aria-label="外部播放確認">
    <p>{videoId ? "在 HGhub 內播放 YouTube" : "使用系統預設應用程式打開"}</p>
    <p>來源插件　<bdi>{target.pluginName?.replace(/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, '')}</bdi>（<bdi dir="ltr">{target.pluginId}</bdi>）</p>
    <p>連結類型　<bdi dir="ltr">{target.scheme}</bdi></p>
    {target.host && <p>目標主機　<bdi dir="ltr">{target.host}</bdi></p>}
    <p dir="ltr" style={{ overflowWrap: 'anywhere' }}>{destination || "地址無效"}</p>
    <button disabled={busy || !destination} onClick={() => void open()}>{busy ? '正在打開…' : videoId ? '播放 YouTube' : '確認打開'}</button>
    <button disabled={busy} onClick={() => setDismissed(true)}>取消</button>
    {message && <p role="status">{message}</p>}
  </section>;
}
