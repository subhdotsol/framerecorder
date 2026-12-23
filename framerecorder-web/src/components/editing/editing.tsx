"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { AudioLines, Camera, Captions, EyeOff, MousePointer2, Pause, Play, Redo2, SkipBack, SkipForward, SlidersHorizontal, Undo2, Video, ZoomIn } from "lucide-react";
import { useSeen } from "@/lib/use-beats";
import { CaptionsCard } from "../captions";
import { ClipsCard } from "../clips-card";
import { Frame, Wave } from "../footage";
import { Section, SectionHeader } from "../section";
import { EditingPreview, Presenter } from "./editing-preview";
import { BLUR, CAMERA, CLICKS, LENGTH, LINES, LOOK, ZOOMS, sceneAt, tourAt, type Block, type Look, type Part } from "./recording";
import "./editing.css";

const PARTS: Record<Part, { name: string; text: string; Glyph: typeof ZoomIn; shows: number }> = {
  zoom: { name: "Zooms", text: "Move, stretch, add or remove any zoom.", Glyph: ZoomIn, shows: 7.9 },
  pointer: { name: "Pointer", text: "Make it bigger or smoother, restyle it, or hide it.", Glyph: MousePointer2, shows: 6.9 },
  camera: { name: "Camera", text: "Move, resize or reshape it, even after recording.", Glyph: Camera, shows: 5.4 },
  blur: { name: "Blur", text: "Cover private things. The cover stays put while the video zooms.", Glyph: EyeOff, shows: 5.2 },
  captions: { name: "Captions", text: "Made from what you say, in ten styles.", Glyph: Captions, shows: 11.4 },
};
const ORDER = Object.keys(PARTS) as Part[];

const place = ([start, end]: Block) => ({ left: `${(start / LENGTH) * 100}%`, width: `${((end - start) / LENGTH) * 100}%` });
const clock = (t: number) => `0:${String(Math.floor(t)).padStart(2, "0")}.${Math.floor((t % 1) * 10)}`;

export function Editing() {
  return (
    <Section id="editing">
      <SectionHeader label="Editing" Glyph={SlidersHorizontal} title="Change your mind after you record.">
        The pointer, camera and sound are kept apart from the picture, so you
        can still change them once the recording is done.
      </SectionHeader>
      <Editor />
      <div className="mt-4 grid gap-4 md:grid-cols-2">
        <CaptionsCard />
        <ClipsCard />
      </div>
    </Section>
  );
}

/** A small editor that works: it plays, scrubs, and changes what you pick. */
function Editor() {
  const [box, seen] = useSeen<HTMLDivElement>(0.3);
  const time = useRef(7.9);
  const readout = useRef<HTMLSpanElement>(null);
  const [scene, setScene] = useState(() => sceneAt(7.9));
  const [tour, setTour] = useState<Part>("zoom");
  const [chosen, setChosen] = useState<{ part: Part; zoom: number } | null>(null);
  const [paused, setPaused] = useState(false);
  const [asked, setAsked] = useState(false);
  const [look, setLook] = useState(LOOK);

  /** Moves the playhead without React; React only hears about it when the picture changes. */
  const seek = useCallback((to: number) => {
    const t = Math.min(LENGTH - 0.001, Math.max(0, to));
    time.current = t;
    box.current?.style.setProperty("--at", `${(t / LENGTH) * 100}%`);
    if (readout.current) readout.current.textContent = clock(t);
    const next = sceneAt(t);
    setScene((now) => (JSON.stringify(now) === JSON.stringify(next) ? now : next));
    setTour(tourAt(t));
  }, [box]);

  // Plays by itself once seen. With less motion asked for, only the play button starts it.
  const playing = !paused && (seen || asked);
  useEffect(() => {
    if (!playing) return;
    let frame = 0, last = 0;
    const tick = (now: number) => {
      const step = last ? Math.min(0.1, (now - last) / 1000) : 0;
      last = now;
      seek((time.current + step) % LENGTH);
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [playing, seek]);

  const part = chosen?.part ?? tour;
  const zoom = chosen?.zoom ?? (scene.zoom === 0 ? 0 : 1);
  // While it shows itself off, the picked part gets a visible change
  const shown: Look = chosen ? look : { ...look, pointer: part === "pointer" ? 2.2 : look.pointer, caption: part === "captions" ? "bright" : look.caption };

  const choose = (next: Part, at = PARTS[next].shows, nextZoom = 1) => {
    setChosen({ part: next, zoom: nextZoom });
    seek(at);
  };
  /** Holds still on a moment where the change can be seen. */
  const change = (next: Partial<Look>) => {
    setLook((now) => ({ ...now, ...next }));
    setChosen({ part, zoom });
    setPaused(true);
    seek(part === "zoom" && zoom === 0 ? 3.2 : PARTS[part].shows);
  };

  const { name, text, Glyph } = PARTS[part];
  return (
    <div ref={box} className="ed mt-10 sm:mt-12" style={{ "--at": `${(7.9 / LENGTH) * 100}%` } as React.CSSProperties}>
      <div className="ed-bar" aria-hidden>
        <span className="ed-lights"><i /><i /><i /></span>
        <span className="font-medium">Invoice walkthrough</span>
        <span className="ml-auto flex items-center gap-4 text-muted">
          <Undo2 size={16} /> <Redo2 size={16} />
          <span className="ed-export">Export</span>
        </span>
      </div>

      <div className="ed-top">
        <EditingPreview scene={scene} look={shown} />
        <div className="ed-side">
          <p className="flex items-center gap-2 text-[15px] font-medium">
            <Glyph size={16} strokeWidth={2} aria-hidden data-part={part} className="ed-tint" />
            {name}
          </p>
          <p className="mt-1 text-[13px] leading-[18px] text-pretty text-muted">{text}</p>
          <div className="ed-controls">
            {part === "zoom" && (
              <Slider name={`Zoom ${zoom + 1}`} value={shown.zooms[zoom]} min={1.2} max={2.8} step={0.1} show={(v) => `${v.toFixed(1)}×`} onChange={(v) => change({ zooms: look.zooms.map((z, i) => (i === zoom ? v : z)) })} />
            )}
            {part === "pointer" && <Slider name="Size" value={shown.pointer} min={0.8} max={3} step={0.1} show={(v) => `${v.toFixed(1)}×`} onChange={(pointer) => change({ pointer })} />}
            {part === "camera" && (
              <>
                <Slider name="Size" value={shown.camera} min={0.7} max={1.5} step={0.05} show={(v) => `${Math.round(v * 100)}%`} onChange={(camera) => change({ camera })} />
                <Choice name="Shape" value={shown.round ? "Circle" : "Square"} options={["Square", "Circle"]} onChange={(v) => change({ round: v === "Circle" })} />
              </>
            )}
            {part === "blur" && <Slider name="Strength" value={shown.blur} min={2} max={14} step={1} show={(v) => `${Math.round(v)}`} onChange={(blur) => change({ blur })} />}
            {part === "captions" && <Choice name="Style" value={shown.caption} options={["dark", "light", "bright"]} onChange={(caption) => change({ caption })} />}
          </div>
        </div>
      </div>

      <div className="ed-play">
        <span ref={readout} className="ed-time">{clock(7.9)}</span>
        <button type="button" aria-label="Back to the start" onClick={() => seek(0)}><SkipBack size={15} fill="currentColor" /></button>
        <button
          type="button"
          className="ed-go"
          aria-label={playing ? "Pause" : "Play"}
          onClick={() => {
            setPaused(playing);
            setAsked(true);
          }}
        >
          {playing ? <Pause size={15} fill="currentColor" strokeWidth={0} /> : <Play size={15} fill="currentColor" className="ml-0.5" />}
        </button>
        <button type="button" aria-label="To the end" onClick={() => { setPaused(true); seek(LENGTH); }}><SkipForward size={15} fill="currentColor" /></button>
        <span className="ed-time text-muted">{clock(LENGTH)}</span>
      </div>

      <div className="ed-line">
        <div className="ed-names">
          <span className="ed-name ed-name--ruler" />
          <span className="ed-name" data-row="video"><Video size={15} aria-hidden /><b>Screen</b></span>
          <span className="ed-name" data-row="sound"><AudioLines size={15} aria-hidden /><b>Voice</b></span>
          {ORDER.map((id) => {
            const Icon = PARTS[id].Glyph;
            return (
              <button key={id} type="button" className="ed-name" aria-pressed={part === id} aria-label={PARTS[id].name} onClick={() => choose(id)}>
                <Icon size={15} aria-hidden />
                <b>{PARTS[id].name}</b>
              </button>
            );
          })}
        </div>

        <div className="ed-tracks">
          <Ruler time={time} seek={seek} onGrab={() => setPaused(true)} />
          <div aria-hidden>
            <div className="ed-track" data-row="video">
              <span className="ed-clip flex">
                {Array.from({ length: 15 }, (_, i) => {
                  const at = sceneAt(((i + 0.5) * LENGTH) / 13);
                  return <Frame key={i} near={at.zoom < 0 ? 1 : LOOK.zooms[at.zoom]} sent={at.sent} />;
                })}
              </span>
            </div>
            <div className="ed-track" data-row="sound">
              <span className="ed-clip bg-[#dcefe6] text-[#3f9c78]"><Wave points={420} /></span>
            </div>
            <div className="ed-track" data-on={part === "zoom"}>
              {ZOOMS.map((block, i) => (
                <Piece key={i} part="zoom" at={block} on={part === "zoom" && zoom === i} onClick={() => choose("zoom", block[0] + 1.6, i)}>
                  {shown.zooms[i].toFixed(1)}×
                </Piece>
              ))}
            </div>
            <div className="ed-track" data-on={part === "pointer"}>
              <Piece part="pointer" at={[0, LENGTH]} on={part === "pointer"} onClick={() => choose("pointer")}>
                {CLICKS.map((at) => <i key={at} className="ed-key" style={{ left: `${(at / LENGTH) * 100}%` }} />)}
              </Piece>
            </div>
            <div className="ed-track" data-on={part === "camera"}>
              <Piece part="camera" at={CAMERA} on={part === "camera"} onClick={() => choose("camera")}>
                <span className="absolute inset-y-0 right-2.5 left-2.5 flex gap-px overflow-hidden opacity-90">
                  {Array.from({ length: 26 }, (_, i) => <span key={i} className="aspect-square h-full flex-none"><Presenter /></span>)}
                </span>
              </Piece>
            </div>
            <div className="ed-track" data-on={part === "blur"}>
              <Piece part="blur" at={BLUR} on={part === "blur"} onClick={() => choose("blur")}>3 covers</Piece>
            </div>
            <div className="ed-track" data-on={part === "captions"}>
              {LINES.map(({ at, words }) => (
                <Piece key={at[0]} part="captions" at={at} on={part === "captions" && scene.line >= 0 && LINES[scene.line].at === at} onClick={() => choose("captions", at[0] + 1.2)}>
                  {words.join(" ")}
                </Piece>
              ))}
            </div>
          </div>
          <span className="ed-head" aria-hidden />
        </div>
      </div>
    </div>
  );
}

/** One block on a track, with the grips you'd pull to stretch it. */
function Piece({ part, at, on, onClick, children }: { part: Part; at: Block; on: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button type="button" tabIndex={-1} className="ed-piece" data-part={part} data-on={on} style={place(at)} onClick={onClick}>
      <span className="ed-piece__in">{children}</span>
    </button>
  );
}

function Ruler({ time, seek, onGrab }: { time: React.RefObject<number>; seek: (t: number) => void; onGrab: () => void }) {
  const scrub = (e: React.PointerEvent<HTMLDivElement>) => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    seek(((e.clientX - left) / width) * LENGTH);
  };
  return (
    <div
      role="slider"
      tabIndex={0}
      aria-label="Playhead"
      aria-valuemin={0}
      aria-valuemax={LENGTH}
      aria-valuenow={8}
      className="ed-ruler"
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        onGrab();
        scrub(e);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && scrub(e)}
      onKeyDown={(e) => {
        const by = { ArrowLeft: -0.5, ArrowRight: 0.5 }[e.key];
        if (!by) return;
        e.preventDefault();
        onGrab();
        seek(time.current + by);
        e.currentTarget.setAttribute("aria-valuenow", time.current.toFixed(1));
      }}
    >
      {Array.from({ length: LENGTH / 2 }, (_, i) => (
        <span key={i} style={{ left: `${((i * 2) / LENGTH) * 100}%` }}>0:{String(i * 2).padStart(2, "0")}</span>
      ))}
    </div>
  );
}

function Slider({ name, value, min, max, step, show, onChange }: { name: string; value: number; min: number; max: number; step: number; show: (v: number) => string; onChange: (v: number) => void }) {
  return (
    <label className="ed-slider" style={{ "--v": `${((value - min) / (max - min)) * 100}%` } as React.CSSProperties}>
      <span className="flex justify-between"><span className="text-muted">{name}</span><span className="tabular-nums">{show(value)}</span></span>
      <span className="ed-slider__track">
        <input type="range" aria-label={name} aria-valuetext={show(value)} min={min} max={max} step={step} value={value} onChange={(e) => onChange(+e.target.value)} />
      </span>
    </label>
  );
}

function Choice({ name, value, options, onChange }: { name: string; value: string; options: string[]; onChange: (v: string) => void }) {
  return (
    <div role="group" aria-label={name}>
      <span className="text-muted">{name}</span>
      <div className="ed-choice">
        {options.map((option) => (
          <button key={option} type="button" aria-pressed={option === value} onClick={() => onChange(option)}>
            {option[0].toUpperCase() + option.slice(1)}
          </button>
        ))}
      </div>
    </div>
  );
}
