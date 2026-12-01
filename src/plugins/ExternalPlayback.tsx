import { platform } from '../environment';
import { useStore } from '../store';
import { youtubeVideoId } from '../youtube';
import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { pluginError, type ExternalMedia } from './client';

export default function ExternalPlayback({ target }: { target: ExternalMedia }) {
  const { push } = useStore();
  const videoId = platform === "windows" ? youtubeVideoId(target.url) : undefined;
  const [busy, setBusy] = useState(false), [message, setMessage] = useState('');
  const [dismissed, setDismissed] = useState(false);
  const open = async () => {
    if (target.expiresAt && target.expiresAt <= Date.now()) {
      setMessage('地址已過期，請刷新播放後再打開。'); return;
    }
    if (videoId) { push({kind:'youtube',videoId,pluginId:target.pluginId}); return; }
    setBusy(true); setMessage('');
    try { await invoke('open_external_media', { url: target.url, pluginId: target.pluginId }); setMessage('已交給系統打開。'); }
    catch (error) { setMessage(pluginError(error)); }
    finally { setBusy(false); }
  };
  if (dismissed) return null;
  return <section className="hpp-notice max-h-[50vh] overflow-y-auto" aria-label="外部播放確認">
    <p>{videoId ? "在 HGhub 內播放 YouTube" : `在外部應用打開${target.app ? " · " + target.app : ""}`}</p>
    <p style={{ overflowWrap: 'anywhere' }}>{target.url}</p>
    <button disabled={busy} onClick={() => void open()}>{busy ? '正在打開…' : videoId ? '播放 YouTube' : '確認打開'}</button>
    <button disabled={busy} onClick={() => setDismissed(true)}>取消</button>
    {message && <p role="status">{message}</p>}
  </section>;
}
