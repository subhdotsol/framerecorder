"use client";

import { useEffect } from "react";

const PRESSABLE = "a[href], button:not(:disabled), summary";
const VOLUME = 0.22;

/** A small mechanical click: a sharp tick over a short, low knock. */
function makeClick(audio: AudioContext, pitch: number, level: number) {
  const buffer = audio.createBuffer(1, audio.sampleRate * 0.04, audio.sampleRate);
  const data = buffer.getChannelData(0);
  let last = 0;
  for (let i = 0; i < data.length; i++) {
    const t = i / audio.sampleRate;
    const noise = Math.random() * 2 - 1;
    const tick = (noise - last) * 0.5 * Math.exp(-t / 0.0014);
    last = noise;
    const ring = Math.sin(2 * Math.PI * 2300 * pitch * t) * 0.35 * Math.exp(-t / 0.003);
    const knock = Math.sin(2 * Math.PI * 210 * pitch * t) * 0.6 * Math.exp(-t / 0.008);
    // Half a millisecond to rise, so it clicks without popping
    data[i] = (tick + ring + knock) * level * Math.min(1, t / 0.0005);
  }
  return buffer;
}

/** Plays a click whenever someone presses a button or link anywhere on the page. */
export function ClickSound() {
  useEffect(() => {
    let audio: AudioContext | undefined;
    let press: AudioBuffer, release: AudioBuffer;
    let held = false;

    const play = (which: "press" | "release") => {
      // Browsers only allow sound once someone has clicked, so it starts here
      if (!audio) {
        audio = new AudioContext({ latencyHint: "interactive" });
        press = makeClick(audio, 1, 1);
        release = makeClick(audio, 1.35, 0.5);
      }
      if (audio.state !== "running") void audio.resume().catch(() => {});
      const source = audio.createBufferSource();
      source.buffer = which === "press" ? press : release;
      const gain = audio.createGain();
      gain.gain.value = VOLUME;
      source.connect(gain).connect(audio.destination);
      source.start();
    };
    const hits = (e: Event) => e.target instanceof Element && e.target.closest(PRESSABLE);

    // A mouse sounds going down and coming up. Touch and keys wait for the click, so scrolling stays silent.
    const down = (e: PointerEvent) => {
      held = e.pointerType === "mouse" && e.button === 0 && !!hits(e);
      if (held) play("press");
    };
    const click = (e: MouseEvent) => {
      if (hits(e)) play(held ? "release" : "press");
      held = false;
    };
    document.addEventListener("pointerdown", down, true);
    document.addEventListener("click", click, true);
    return () => {
      document.removeEventListener("pointerdown", down, true);
      document.removeEventListener("click", click, true);
      void audio?.close();
    };
  }, []);
  return null;
}
