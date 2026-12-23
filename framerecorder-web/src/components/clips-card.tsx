"use client";

import { Gauge, Pause, Play, Scissors, Trash2, Undo2 } from "lucide-react";
import { useBeats } from "@/lib/use-beats";
import { Frame, Wave } from "./footage";
import { Card, CardText } from "./section";

// Play, cut, move along, cut, pick the slow part, speed it up, play it back, undo
const BEATS = [1300, 600, 650, 650, 900, 1900, 2400, 1000] as const;
const HEAD = [150, 150, 350, 350, 350, 200, 420, 20];
const SECOND = 20; // px

/** A clip cut in two places, and its slow middle sped up. */
export function ClipsCard() {
  const [ref, beat] = useBeats<HTMLDivElement>(BEATS, 5);
  const cuts = beat === 0 || beat === 7 ? 0 : beat < 3 ? 1 : 2;
  const picked = beat >= 4 && beat <= 6;
  const fast = beat === 5 || beat === 6;
  const plays = beat === 0 || beat === 6;
  const slow = fast ? 50 : 200;
  return (
    <Card className="flex flex-col justify-between gap-8 pt-6 sm:pt-8">
      <CardText title="Cut the slow parts" className="px-6 sm:px-8">
        Split, trim, reorder and repeat clips. Speed them up to 16×, and the
        voice keeps its pitch.
      </CardText>
      <div ref={ref} aria-hidden className="ml-6 h-[300px] overflow-hidden rounded-tl-[18px] bg-[#fbfbfc] text-xs shadow-[0_0_0_1px_rgb(0_0_0/0.07),0_10px_30px_-12px_rgb(20_30_90/0.25)] select-none sm:ml-8 sm:h-[330px]">
        <div className="flex h-12 items-center gap-1 border-b border-black/[0.07] bg-white px-3">
          <Tool on={beat === 7}><Undo2 size={15} /></Tool>
          <Tool on={beat === 1 || beat === 3}><Scissors size={15} /></Tool>
          <Tool on={false}><Trash2 size={15} /></Tool>
          <span className={`ml-1 flex h-8 items-center gap-1.5 rounded-lg px-2.5 font-medium tabular-nums transition-colors duration-200 ${picked ? "bg-[#e8effd] text-[#1d4fb8]" : "text-[#9a9aa3]"}`}>
            <Gauge size={15} /> {fast ? "4×" : "1×"}
          </span>
          <span className="ml-auto flex items-center gap-2.5 pr-2 text-muted tabular-nums sm:pr-3">
            <span className="grid size-7 place-items-center rounded-full bg-[#17181b] text-white">
              {plays ? <Pause size={12} fill="currentColor" strokeWidth={0} /> : <Play size={12} fill="currentColor" className="ml-px" />}
            </span>
            {fast ? "0:23" : "0:30"}
          </span>
        </div>
        <div className="relative h-full bg-[#f3f3f6] pl-4">
          <div className="relative h-7">
            {Array.from({ length: 32 }, (_, i) => (
              <span key={i} className={`absolute bottom-0 w-px ${i % 5 ? "h-1 bg-[#d3d3db]" : "h-2 bg-[#b9b9c3]"}`} style={{ left: i * SECOND }}>
                {i % 5 === 0 && <span className="absolute bottom-1.5 left-1 text-[10.5px] leading-3 text-[#7a7a84] tabular-nums">0:{String(i).padStart(2, "0")}</span>}
              </span>
            ))}
          </div>
          <div className="mt-1.5 flex w-[640px]">
            <Part width={150} from={0} cutEnd={cuts > 0} />
            <Part width={slow} from={1} cutStart={cuts > 0} cutEnd={cuts > 1} picked={picked} badge={fast ? "4×" : undefined} />
            <Part width={260} from={2} cutStart={cuts > 1} zoom />
          </div>
          <span
            className="absolute top-2 bottom-0 left-4 z-10 w-[1.5px] bg-[#ef4545] before:absolute before:top-0 before:-left-[5px] before:h-[15px] before:w-[11.5px] before:bg-[#ef4545] before:[clip-path:polygon(0_0,100%_0,100%_60%,50%_100%,0_60%)]"
            style={{ transform: `translateX(${HEAD[beat]}px)`, transition: `transform ${plays ? BEATS[beat] : 450}ms ${plays ? "linear" : "cubic-bezier(0.45,0,0.15,1)"}` }}
          />
        </div>
      </div>
    </Card>
  );
}

function Tool({ on, children }: { on: boolean; children: React.ReactNode }) {
  return (
    <span className={`grid size-8 place-items-center rounded-lg transition-[background-color,color,scale] duration-150 ${on ? "scale-95 bg-[#17181b] text-white" : "text-[#5d5d66]"}`}>
      {children}
    </span>
  );
}

/** A stretch of the recording: its picture, its voice, and a zoom that travels with it. */
function Part({ width, from, cutStart, cutEnd, picked, badge, zoom }: { width: number; from: number; cutStart?: boolean; cutEnd?: boolean; picked?: boolean; badge?: string; zoom?: boolean }) {
  const shape = {
    marginLeft: cutStart ? 1.5 : 0,
    marginRight: cutEnd ? 1.5 : 0,
    borderRadius: `${cutStart || !from ? 7 : 0}px ${cutEnd || from === 2 ? 7 : 0}px ${cutEnd || from === 2 ? 7 : 0}px ${cutStart || !from ? 7 : 0}px`,
  };
  const ease = "transition-[margin,border-radius,box-shadow] duration-200";
  return (
    <span className="block flex-none transition-[width] duration-500 ease-[cubic-bezier(0.45,0,0.1,1)]" style={{ width }}>
      <span className={`relative block h-[72px] sm:h-[84px] ${ease} ${picked ? "z-[1] shadow-[0_0_0_2px_#fff,0_0_0_4px_#3b82f6]" : ""}`} style={shape}>
        <span className="flex h-full overflow-hidden rounded-[inherit]">
          {Array.from({ length: 5 }, (_, i) => <Frame key={i} near={zoom && i > 0 && i < 3 ? 1.9 : 1} sent={zoom && i > 1} />)}
        </span>
        <span className={`absolute top-1/2 left-1/2 -translate-1/2 rounded-md bg-[#3b82f6] px-1.5 py-0.5 text-[11px] font-semibold text-white transition-[opacity,scale] duration-200 ${badge ? "" : "scale-75 opacity-0"}`}>4×</span>
      </span>
      <span className={`mt-1.5 block h-11 sm:h-[52px] overflow-hidden bg-[#dcefe6] text-[#3f9c78] ${ease}`} style={shape}>
        <Wave seed={from} points={120} />
      </span>
      <span className="relative mt-1.5 block h-7">
        {zoom && (
          <span className="absolute inset-y-0 left-10 flex w-[130px] items-center rounded-md bg-[#3b82f6] px-3 text-[11.5px] font-medium text-white before:absolute before:inset-y-2 before:left-1 before:w-0.5 before:rounded-full before:bg-white/75 after:absolute after:inset-y-2 after:right-1 after:w-0.5 after:rounded-full after:bg-white/75">
            1.9×
          </span>
        )}
      </span>
      <span className="relative mt-1.5 block h-7">
        {from !== 1 && (
          <span className={`absolute inset-y-0 flex items-center overflow-hidden rounded-md bg-[#d9669a] px-3 text-[11.5px] font-medium whitespace-nowrap text-white before:absolute before:inset-y-2 before:left-1 before:w-0.5 before:rounded-full before:bg-white/75 after:absolute after:inset-y-2 after:right-1 after:w-0.5 after:rounded-full after:bg-white/75 ${from ? "left-6 w-[170px]" : "left-3 w-[118px]"}`}>
            {from ? "then press send" : "Pick a client"}
          </span>
        )}
      </span>
    </span>
  );
}
