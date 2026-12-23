"use client";

import { Stage } from "@/stageshow/kit";
import { MacPointer } from "@/stageshow/kit/cursors";
import { InvoicesApp } from "../hero-demo/invoices-app";
import { LINES, type Look, type Scene } from "./recording";

type Point = readonly [number, number];

/** Where the pointer goes, and what each zoom holds on to, in the app's own pixels. */
const PLACES = {
  wide: { spots: [[420, 300], [268, 128], [562, 168]], hold: [[190, 105], [700, 110]] },
  compact: { spots: [[210, 230], [176, 112], [62, 344]], hold: [[60, 90], [0, 300]] },
} satisfies Record<string, { spots: Point[]; hold: Point[] }>;

/** The video at one moment, with every change made to it. */
export function EditingPreview({ scene, look }: { scene: Scene; look: Look }) {
  return (
    <Stage
      width={1120}
      height={560}
      compact={{ below: 560, width: 358, height: 300 }}
      initial={{}}
      className="fr ed-stage"
      tokens={{ "--ss-font": "system-ui, -apple-system, sans-serif" }}
    >
      {(_s, _rect, layout) => {
        const small = layout === "compact";
        const { spots, hold } = small ? PLACES.compact : PLACES.wide;
        const near = scene.zoom < 0 ? 1 : look.zooms[scene.zoom];
        const [hx, hy] = hold[Math.max(0, scene.zoom)];
        const [px, py] = spots[scene.spot];
        // A phone shows part of the app, so it follows the pointer down
        const down = small && scene.spot === 2 ? -210 : 0;
        const line = LINES[scene.line];
        return (
          <div className="ed-view">
            <div
              className="ed-shot"
              style={{ transform: `translate(${-hx * (near - 1)}px, ${-hy * (near - 1) + down}px) scale(${near})` }}
            >
              <InvoicesApp layout={layout} picked={scene.picked} sent={scene.sent} />
              {["b", "c", "d"].map((spot) => (
                <span key={spot} className="ed-cover" data-spot={spot} style={{ opacity: scene.blur ? 1 : 0, backdropFilter: `blur(${look.blur}px)` }} />
              ))}
              <span className="ed-pointer" style={{ translate: `${px}px ${py}px` }}>
                <span key={scene.clicks} className={scene.clicks ? "ed-click" : ""} />
                <span className="ed-arrow" style={{ scale: `${(look.pointer * 1.4) / Math.sqrt(near)}` }}>
                  <MacPointer />
                </span>
              </span>
            </div>
            <span className="ed-camera" data-on={scene.camera} data-round={look.round} style={{ scale: scene.camera ? `${look.camera}` : "0.6" }}>
              <Presenter />
            </span>
            <span className="ed-caption" data-on={!!line} data-style={look.caption}>
              {(line ?? LINES[0]).words.map((word, i) => (
                <span key={i} data-said={i <= scene.word}>{word} </span>
              ))}
            </span>
          </div>
        );
      }}
    </Stage>
  );
}

export function Presenter() {
  return (
    <svg viewBox="0 0 120 120" width="100%" height="100%" aria-hidden>
      <defs>
        <linearGradient id="ed-room" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#ffd9b8" />
          <stop offset="1" stopColor="#f07a50" />
        </linearGradient>
        <linearGradient id="ed-person" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#4a66e0" />
          <stop offset="1" stopColor="#1c2f94" />
        </linearGradient>
      </defs>
      <rect width="120" height="120" fill="url(#ed-room)" />
      <circle cx="60" cy="50" r="21" fill="url(#ed-person)" />
      <path d="M18 124c0-28 18-44 42-44s42 16 42 44Z" fill="url(#ed-person)" />
    </svg>
  );
}
