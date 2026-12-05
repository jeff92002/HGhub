import { useRef, useState } from "react";
import type { SliderChallenge } from "./protocol";

type Point = { type: "down" | "move" | "up"; t: number; x: number; y: number };

export default function SliderField({ challenge, label, disabled, onValue }: {
  challenge: SliderChallenge; label: string; disabled: boolean; onValue: (value: string) => void;
}) {
  const [position, setPosition] = useState(0);
  const [broken, setBroken] = useState(false);
  const [loaded, setLoaded] = useState(0);
  const gesture = useRef<{ start: number; y: number; points: Point[] } | null>(null);
  const range = challenge.backgroundWidth - challenge.templateWidth;

  function begin(y: number) {
    if (gesture.current || loaded !== 3 || disabled || broken) return;
    onValue("");
    gesture.current = { start: Date.now(), y, points: [{ type: "down", t: 0, x: position, y: 0 }] };
  }
  function record(type: "move" | "up", x: number, y: number) {
    const drag = gesture.current;
    if (!drag) return;
    const now = Date.now();
    const point = { type, t: Math.max(0, now - drag.start), x, y: Math.round(y - drag.y) };
    if (type === "move" && drag.points.length >= 4999) return;
    drag.points.push(point);
    if (type === "up") {
      gesture.current = null;
      onValue(JSON.stringify({
        bgImageWidth: challenge.backgroundWidth, bgImageHeight: challenge.backgroundHeight,
        templateImageWidth: challenge.templateWidth, templateImageHeight: challenge.templateHeight,
        startTime: drag.start, stopTime: Math.max(drag.start, now), trackList: drag.points,
      }));
    }
  }
  function cancel() {
    if (!gesture.current) return;
    gesture.current = null;
    onValue("");
  }
  return <label className="hpp-guo-slider">
    <span>{label}</span>
    <span className="hpp-guo-puzzle" style={{ aspectRatio: challenge.backgroundWidth + "/" + challenge.backgroundHeight }}>
      <img src={challenge.backgroundImage} alt="拼圖背景" draggable={false} onLoad={() => setLoaded(mask => mask | 1)} onError={() => { setBroken(true); onValue(""); }} />
      <img src={challenge.templateImage} alt="移動拼圖" draggable={false} onLoad={() => setLoaded(mask => mask | 2)} onError={() => { setBroken(true); onValue(""); }} style={{
        left: (100 * position / challenge.backgroundWidth) + "%",
        width: (100 * challenge.templateWidth / challenge.backgroundWidth) + "%",
        height: (100 * challenge.templateHeight / challenge.backgroundHeight) + "%",
      }} />
    </span>
    {broken && <span role="alert">驗證圖片載入失敗，請重新開啟登入。</span>}
    <input type="range" aria-label={label} min={0} max={range} value={position} disabled={disabled || broken || loaded !== 3}
      onPointerDown={e => { begin(e.clientY); e.currentTarget.setPointerCapture(e.pointerId); }}
      onPointerMove={e => record("move", e.currentTarget.valueAsNumber, e.clientY)}
      onPointerUp={e => record("up", e.currentTarget.valueAsNumber, e.clientY)}
      onPointerCancel={cancel} onBlur={cancel}
      onKeyDown={e => { if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(e.key)) begin(0); }}
      onKeyUp={e => { if (gesture.current) record("up", e.currentTarget.valueAsNumber, 0); }}
      onChange={e => setPosition(e.currentTarget.valueAsNumber)} />
  </label>;
}
