"use client";

import { Gauge } from "lucide-react";
import { useState } from "react";
import { ParticleRing } from "./particle-ring";
import { Card, Section, SectionHeader } from "./section";

// Measured on an M2 Pro; the numbers are the README's.
const FACTS = [
  { name: "Download", value: "2.3", unit: "MB", low: 0.23, high: 0.23, whole: "The whole ring is 10\u00a0MB" },
  { name: "Start", value: "0.3–0.6", unit: "seconds", low: 0.3, high: 0.6, whole: "The whole ring is one second" },
  { name: "Memory", value: "27–35", unit: "MB", low: 0.27, high: 0.35, whole: "The whole ring is 100\u00a0MB, with the library open" },
];

export function Speed() {
  const [picked, setPicked] = useState(1);
  const fact = FACTS[picked];
  return (
    <Section id="speed">
      <SectionHeader centered label="Speed" Glyph={Gauge} title="Small enough to forget it’s there.">
        Written in Rust, and it talks to macOS directly. There is no browser
        hiding inside.
      </SectionHeader>
      <Card className="mt-10 flex flex-col items-center gap-6 px-4 pt-6 pb-8 sm:mt-12 sm:pt-8">
        <div role="group" aria-label="Measurement" className="flex flex-wrap justify-center gap-2 sm:gap-3">
          {FACTS.map((f, i) => (
            <button
              key={f.name}
              type="button"
              aria-pressed={i === picked}
              onClick={() => setPicked(i)}
              className={`flex h-11 cursor-pointer items-center gap-2 rounded-xl pr-3 pl-2.5 sm:gap-2.5 sm:pr-4 sm:pl-3.5 text-[15px] font-medium transition-[color,scale] duration-150 active:scale-[.97] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-primary ${i === picked ? "badge text-ink-blue" : "chip hover:text-ink-blue"}`}
            >
              <Dial part={f.high} />
              {f.name}
            </button>
          ))}
        </div>
      <div className="relative mx-auto aspect-square w-full max-w-[500px]">
        <ParticleRing low={fact.low} high={fact.high} />
        <div aria-live="polite" className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center">
          <span className="text-[2.25rem] leading-none tracking-[-0.04em] tabular-nums sm:text-[3.5rem]">{fact.value}</span>
          <span className="mt-2 text-base text-muted">{fact.unit}</span>
          <span className="mt-3 max-w-[150px] text-xs leading-4 text-balance text-muted">{fact.whole}</span>
        </div>
      </div>
        <p className="text-sm text-muted">Measured on an M2 Pro with 16 GB of memory.</p>
      </Card>
    </Section>
  );
}

function Dial({ part }: { part: number }) {
  const turn = 2 * Math.PI * 3;
  return (
    <svg viewBox="0 0 16 16" width={18} height={18} aria-hidden>
      <circle cx="8" cy="8" r="7" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <circle cx="8" cy="8" r="3" fill="none" stroke="currentColor" strokeWidth="4" strokeDasharray={`${part * turn} ${turn}`} transform="rotate(-90 8 8)" />
    </svg>
  );
}
