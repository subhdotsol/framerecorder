"use client";

import Image from "next/image";
import { AppWindow, Camera, Check, Mic, Monitor, MousePointer2, SquareDashed, Volume2 } from "lucide-react";
import { useBeats } from "@/lib/use-beats";
import { MacPointer } from "@/stageshow/kit/cursors";

const PANEL = "rounded-[20px] bg-white p-4 text-sm shadow-[0_1px_1.1px_rgb(0_0_0/0.05),0_0_0_1px_rgb(0_0_0/0.02),0_4px_10px_-4px_rgb(0_0_0/0.12)]";

// Rest, pick Window, turn the microphone on, press Record, then count four seconds
const RECORD = [1100, 1100, 1100, 900, 1000, 1000, 1000, 1000] as const;
const POINTER = [["72%", 200], ["52%", 56], ["87%", 116], ["58%", 254]] as const;

export function RecordPanel() {
  const [ref, beat] = useBeats<HTMLDivElement>(RECORD, 2);
  const recording = beat >= 4;
  const source = beat === 0 ? 0 : 1;
  const [left, top] = POINTER[Math.min(beat, 3)];
  const inputs = [[Mic, "Microphone", beat >= 2], [Volume2, "System audio", true], [Camera, "Camera", false]] as const;
  return (
    <div ref={ref} aria-hidden className={`${PANEL} relative`}>
      <div className="relative grid grid-cols-3 gap-1 rounded-xl bg-surface p-1 text-center text-xs font-medium text-muted">
        <span
          className="chip absolute inset-y-1 left-1 w-[calc((100%-16px)/3)] rounded-[9px] bg-white! transition-transform delay-300 duration-300 ease-[cubic-bezier(0.25,0.8,0.25,1)]"
          style={{ transform: `translateX(calc(${source * 100}% + ${source * 4}px))` }}
        />
        {([[Monitor, "Display"], [AppWindow, "Window"], [SquareDashed, "Area"]] as const).map(([Glyph, name], i) => (
          <span key={name} className={`relative flex flex-col items-center gap-1.5 py-2.5 transition-colors delay-300 duration-200 ${i === source ? "text-foreground" : ""}`}>
            <Glyph size={18} strokeWidth={1.75} />
            {name}
          </span>
        ))}
      </div>
      <div className="mt-2 divide-y divide-line">
        {inputs.map(([Glyph, name, on]) => (
          <div key={name} className="flex h-11 items-center gap-2.5">
            <Glyph size={16} strokeWidth={1.75} className="text-muted" />
            {name}
            <span className={`ml-auto h-5 w-[34px] rounded-full p-0.5 transition-colors delay-300 duration-200 ${on ? "bg-ink-blue" : "bg-[#d5d5de]"}`}>
              <span className={`block size-4 rounded-full bg-white shadow-sm transition-transform delay-300 duration-200 ${on ? "translate-x-3.5" : ""}`} />
            </span>
          </div>
        ))}
      </div>
      <div
        className={`mt-2 flex h-10 items-center justify-center gap-2 rounded-xl font-medium text-white tabular-nums transition-[background-color,scale] duration-200 ${recording ? "bg-primary" : "bg-[#1a1a1c]"} ${beat === 3 ? "scale-[0.97] delay-500" : ""}`}
      >
        <span className={`size-2.5 transition-[border-radius,background-color] duration-200 ${recording ? "rounded-[2px] bg-white" : "rounded-full bg-[#ef4545]"}`} />
        {recording ? `Recording 0:0${beat - 4}` : "Record"}
      </div>
      <span
        className="absolute transition-[left,top,opacity] duration-[450ms,450ms,200ms] ease-[cubic-bezier(0.45,0,0.15,1)]"
        style={{ left, top, opacity: recording ? 0 : 1 }}
      >
        <MacPointer />
      </span>
    </div>
  );
}

// Empty, a zoom under each click, then it plays through them
const STOP = [900, 700, 900, 500, 1500, 700, 1800, 900] as const;
const HEAD = [0, 0, 0, 9, 39, 53, 89, 100];
const ZOOMS = [{ amount: "1.8×", left: 9, width: 30 }, { amount: "2.0×", left: 53, width: 36 }];

/** The picture zooms whenever the playhead is over one of the zooms. */
export function StopScene() {
  const [ref, beat] = useBeats<HTMLDivElement>(STOP, 2);
  const near = beat === 4 ? 1.12 : beat === 6 ? 1.2 : 1;
  return (
    <div ref={ref} aria-hidden className="absolute inset-0">
      <Image
        src="/art/press.webp"
        alt=""
        fill
        sizes="(min-width: 1024px) 370px, 100vw"
        className="origin-[42%_30%] object-cover object-bottom transition-transform duration-700 ease-[cubic-bezier(0.45,0,0.1,1)]"
        style={{ transform: `scale(${near})` }}
      />
      <div className={`${PANEL} absolute inset-x-6 bottom-6 p-2.5!`}>
        <div className="relative h-[46px]">
          <span className="absolute inset-x-0 bottom-0 h-6 rounded-lg bg-surface" />
          {ZOOMS.map(({ amount, left, width }, i) => (
            <span key={amount} className="absolute inset-y-0 flex flex-col justify-between" style={{ left: `${left}%`, width: `${width}%` }}>
              <MousePointer2
                size={14}
                strokeWidth={1.5}
                className={`ml-1.5 fill-foreground text-white transition-[opacity,scale] duration-200 ${beat > i ? "" : "scale-50 opacity-0"}`}
              />
              <span
                className={`flex h-6 items-center rounded-lg bg-[#3b82f6] px-2 text-xs font-medium text-white tabular-nums transition-[clip-path,opacity] duration-300 ease-out ${beat > i ? "opacity-100 delay-150 [clip-path:inset(0_0_0_0_round_8px)]" : "opacity-0 [clip-path:inset(0_100%_0_0_round_8px)]"}`}
              >
                {amount}
              </span>
            </span>
          ))}
          <span className="absolute inset-0" style={{ transform: `translateX(${HEAD[beat]}%)`, transition: `transform ${beat > 2 ? STOP[beat] : 350}ms ${beat > 2 ? "linear" : "ease-out"}` }}>
            <span className="absolute inset-y-0 left-0 w-0.5 rounded-full bg-[#ef4545] before:absolute before:top-0 before:-left-[3px] before:size-2 before:rounded-[3px] before:bg-[#ef4545]" />
          </span>
        </div>
      </div>
    </div>
  );
}

const EXPORT = [2600, 4200] as const;

export function ExportPanel() {
  const [ref, beat] = useBeats<HTMLDivElement>(EXPORT, 1);
  const done = beat === 1;
  return (
    <div ref={ref} aria-hidden className={PANEL}>
      <div className="flex flex-col items-center pt-3 pb-4 text-center">
        <span className="relative grid size-11 place-items-center">
          <svg viewBox="0 0 44 44" className="absolute inset-0 -rotate-90" fill="none" strokeWidth="4">
            <circle cx="22" cy="22" r="20" stroke="#e6e6ec" />
            {!done && <circle cx="22" cy="22" r="20" stroke="#2f9e6e" strokeLinecap="round" pathLength="100" strokeDasharray="100" className="export-ring" />}
          </svg>
          <span className={`absolute inset-0 grid place-items-center rounded-full bg-[#2f9e6e] text-white transition-[scale,opacity] duration-300 ease-[cubic-bezier(0.25,0.8,0.25,1)] ${done ? "" : "scale-50 opacity-0"}`}>
            <Check size={22} strokeWidth={2.5} />
          </span>
        </span>
        <p className="mt-3 text-base font-medium">{done ? "Saved to your Mac" : "Exporting…"}</p>
        <p className="mt-0.5 text-muted">Invoice walkthrough.mp4</p>
      </div>
      <dl className="divide-y divide-line border-t border-line">
        {[["Format", "MP4, H.264"], ["Size", "3840 × 2160"], ["Frame rate", "60 per second"]].map(([name, value]) => (
          <div key={name} className="flex h-11 items-center justify-between">
            <dt className="text-muted">{name}</dt>
            <dd className="font-medium tabular-nums">{value}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
