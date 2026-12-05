// Named helpers from the pinned hls.js light distribution use the same implementation as the full engine.
declare module "hls.js/light" {
  export function isSupported(): boolean;
  export function getMediaSource(): typeof MediaSource | undefined;
}
