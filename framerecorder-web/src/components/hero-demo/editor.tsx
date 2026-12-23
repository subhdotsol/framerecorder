import type { CSSProperties } from "react";
import {
  Bookmark, Captions, Image as Picture, MousePointer2, Pause, Play, Plus, Redo2, Scissors,
  SkipBack, SkipForward, Undo2, Video, ZoomIn,
} from "lucide-react";
import { States, Window, type Layout, type Point } from "@/stageshow/kit";
import { MacPointer } from "@/stageshow/kit/cursors";
import { InvoicesApp } from "./invoices-app";

const GLYPH = { size: 16, strokeWidth: 1.75, "aria-hidden": true } as const;

export type Shot = "whole" | "row" | "send";

/** How long the clip is, in the timeline and on screen. */
export const CLIP_MS = 6000;

/** When each zoom starts and ends, as parts of the clip. */
export const ZOOMS = [
  { from: 0.14, to: 0.42, level: 1.8 },
  { from: 0.46, to: 0.84, level: 2 },
];

// The preview's size, how small the recorded app is in it, and where in that
// app the pointer starts and clicks.
const PREVIEW = {
  wide: {
    width: 600, height: 338, scale: 0.5, left: 80, top: 14,
    start: { x: 640, y: 430 }, row: { x: 391, y: 136 }, send: { x: 586, y: 182 },
  },
  compact: {
    width: 298, height: 252, scale: 0.46, left: 74, top: 11,
    start: { x: 250, y: 420 }, row: { x: 225, y: 136 }, send: { x: 88, y: 363 },
  },
} satisfies Record<Layout, { width: number; height: number; scale: number; left: number; top: number } & Record<"start" | "row" | "send", Point>>;

function framing(layout: Layout, shot: Shot) {
  if (shot === "whole") return "none";
  const p = PREVIEW[layout];
  const level = ZOOMS[shot === "row" ? 0 : 1].level;
  const axis = (size: number, at: number) =>
    Math.min(0, Math.max(size - size * level, size / 2 - at * level));
  const x = axis(p.width, p.left + p[shot].x * p.scale);
  const y = axis(p.height, p.top + p[shot].y * p.scale);
  return `translate(${x}px, ${y}px) scale(${level})`;
}

export function Editor({
  layout, show, zooms, playing, head, seconds, shot, pointer, pressed, picked, sent,
}: {
  layout: Layout;
  show: boolean;
  zooms: boolean;
  playing: boolean;
  head: number;
  seconds: number;
  shot: Shot;
  pointer: "start" | "row" | "send";
  pressed: boolean;
  picked: boolean;
  sent: boolean;
}) {
  const p = PREVIEW[layout];
  const at = p[pointer];
  const wide = layout === "wide";
  return (
    <Window
      title="Invoice walkthrough"
      className="fr-editor"
      data-show={show || undefined}
      toolbar={
        <>
          {wide && <Undo2 {...GLYPH} className="fr-glyph" />}
          {wide && <Redo2 {...GLYPH} className="fr-glyph" />}
          <span className="fr-export">Export</span>
        </>
      }
    >
      <span className="fr-close" data-target="close" />
      <div className="fr-work">
        {wide && <Scene />}
        <div className="fr-main">
          <div className="fr-preview" data-crop style={{ width: p.width, height: p.height }}>
            <div className="fr-shot" style={{ transform: framing(layout, shot) }}>
              <div className="fr-recorded" style={{ left: p.left, top: p.top, transform: `scale(${p.scale})` }}>
                <InvoicesApp layout={layout} picked={picked} sent={sent} />
                <div className="fr-pointer" style={{ transform: `translate(${at.x}px, ${at.y}px)` }}>
                  <span className="fr-pointer__ring" data-on={pressed || undefined} />
                  <span className="fr-pointer__arrow" data-on={pressed || undefined}>
                    <MacPointer />
                  </span>
                </div>
              </div>
            </div>
          </div>
          <div className="fr-player">
            <div className="fr-player__side">
              <span className="fr-add"><Plus {...GLYPH} />Add</span>
              <ZoomIn {...GLYPH} className="fr-glyph" />
              <Scissors {...GLYPH} className="fr-glyph" />
            </div>
            <span className="fr-time">0:0{Math.min(seconds, 6)}</span>
            <SkipBack {...GLYPH} size={14} className="fr-glyph fr-glyph--solid" />
            <span className="fr-play" data-target="play">
              <States
                value={playing ? "pause" : "play"}
                states={{
                  play: <Play size={14} fill="currentColor" aria-hidden className="fr-play__glyph" />,
                  pause: <Pause size={14} fill="currentColor" aria-hidden />,
                }}
              />
            </span>
            <SkipForward {...GLYPH} size={14} className="fr-glyph fr-glyph--solid" />
            <span className="fr-time fr-time--faint">0:06</span>
            <div className="fr-player__side" />
          </div>
        </div>
      </div>
      <Timeline zooms={zooms} playing={playing} head={head} shot={shot} ticks={wide ? 7 : 4} />
    </Window>
  );
}

function Scene() {
  return (
    <>
      <div className="fr-rail">
        {[Picture, MousePointer2, Video, Captions, Bookmark].map((Glyph, i) => (
          <span key={i} className="fr-rail__item" data-on={i === 0 || undefined}>
            <Glyph {...GLYPH} />
          </span>
        ))}
      </div>
      <div className="fr-scene">
        <div className="fr-scene__title">Scene</div>
        <div className="fr-tiles">
          {Array.from({ length: 8 }, (_, i) => (
            <span key={i} className="fr-tile" data-tile={i} data-on={i === 0 || undefined} />
          ))}
        </div>
        {[
          ["Padding", 0.24],
          ["Background blur", 0],
          ["Shadow", 0.6],
          ["Corner radius", 0.36],
        ].map(([name, value]) => (
          <div key={name} className="fr-slider">
            <span>{name}</span>
            <span className="fr-slider__track" style={{ "--at": value } as CSSProperties} />
          </div>
        ))}
      </div>
    </>
  );
}

const WAVE = Array.from({ length: 96 }, (_, i) =>
  Math.round(3 + 11 * Math.abs(Math.sin(i * 0.9) * Math.sin(i * 0.23 + 0.6))),
);

function Timeline({ zooms, playing, head, shot, ticks }: { zooms: boolean; playing: boolean; head: number; shot: Shot; ticks: number }) {
  return (
    <div className="fr-timeline">
      <div className="fr-ruler">
        {Array.from({ length: ticks }, (_, i) => (
          <span key={i} style={{ left: `${(i / (ticks - 1)) * 100}%` }}>0:0{(i * 6) / (ticks - 1)}</span>
        ))}
      </div>
      <div className="fr-clip">
        {Array.from({ length: 14 }, (_, i) => <span key={i} className="fr-clip__frame" />)}
      </div>
      <div className="fr-track">
        {ZOOMS.map((zoom, i) => (
          <span
            key={i}
            className="fr-zoom"
            data-show={zooms || undefined}
            data-on={shot === (i ? "send" : "row") || undefined}
            style={{ left: `${zoom.from * 100}%`, width: `${(zoom.to - zoom.from) * 100}%`, transitionDelay: zooms ? `${i * 140}ms` : undefined }}
          >
            {zoom.level.toFixed(1)}×
          </span>
        ))}
      </div>
      <div className="fr-track fr-sound">
        {WAVE.map((h, i) => <span key={i} style={{ height: h }} />)}
      </div>
      <div className="fr-lane">
        <span
          className="fr-head"
          style={{ left: `${head * 100}%`, transitionDuration: playing ? `${CLIP_MS}ms` : "0ms" }}
        />
      </div>
    </div>
  );
}
