"use client";

import { Stage, type Act } from "@/stageshow/kit";
import { CLIP_MS, Editor, ZOOMS, type Shot } from "./editor";
import { InvoicesApp } from "./invoices-app";
import { RecordingBar } from "./recording-bar";
import "./hero-demo.css";

// Record an app, stop, and watch the result: the editor has already added a
// zoom for each click, and plays them back.

type Scene = {
  recording: boolean;
  seconds: number;
  picked: boolean;
  sent: boolean;
  editor: boolean;
  zooms: boolean;
  playing: boolean;
  /** Where the playhead is, or is going, from 0 to 1. */
  head: number;
  clock: number;
  shot: Shot;
  pointer: "start" | "row" | "send";
  pressed: boolean;
  videoPicked: boolean;
  videoSent: boolean;
};

const INITIAL: Scene = {
  recording: false,
  seconds: 0,
  picked: false,
  sent: false,
  editor: false,
  zooms: false,
  playing: false,
  head: 0,
  clock: 0,
  shot: "whole",
  pointer: "start",
  pressed: false,
  videoPicked: false,
  videoSent: false,
};

// The result: the editor open, zoomed in on the second click.
const POSTER: Scene = {
  ...INITIAL,
  editor: true,
  zooms: true,
  clock: 4,
  head: 0.7,
  shot: "send",
  pointer: "send",
  videoPicked: true,
  videoSent: true,
};

const REST = { wide: { x: 800, y: 420 }, compact: { x: 290, y: 370 } };

/** Counts seconds into the scene until stopped. */
function count(a: Act<Scene>, key: "seconds" | "clock") {
  let live = true;
  const run = async () => {
    for (let n = 1; live; n++) {
      await a.wait(1000);
      if (live) a.put({ [key]: n });
    }
  };
  // The stage rejects a pending wait when it stops the script.
  run().catch(() => {});
  return () => {
    live = false;
  };
}

async function script(a: Act<Scene>) {
  // Record
  await a.wait(500);
  await a.click({ at: "record", x: 0.72, y: 0.8 });
  await a.set({ recording: true });
  const stopRecording = count(a, "seconds");
  await a.wait(450);
  await a.click({ at: "row-1", x: 0.7, y: 0.55 });
  await a.set({ picked: true });
  await a.wait(600);
  await a.click({ at: "send", x: 0.6, y: 0.94 });
  await a.set({ sent: true });
  await a.wait(900);
  await a.click({ at: "record", x: 0.72, y: 0.8 });
  stopRecording();

  // The editor opens, with a zoom for each click
  await a.set({ editor: true });
  a.mark("editor");
  await a.wait(650);
  await a.set({ zooms: true });
  await a.wait(700);
  await a.click({ at: "play", x: 0.8, y: 0.85 });
  a.mark("play");

  // Play it back
  await a.set({ playing: true, head: 1 });
  const stopClock = count(a, "clock");
  const [first, second] = ZOOMS;
  let now = 0;
  const until = async (part: number) => {
    await a.wait(part * CLIP_MS - now);
    now = part * CLIP_MS;
  };
  // Out of the way of the player, and of the picture
  a.move({ at: "play", x: 3.4, y: 0.9 }).catch(() => {});
  await until(first.from - 0.03);
  await a.set({ shot: "row", pointer: "row" });
  await until(first.from + 0.13);
  await a.set({ pressed: true, videoPicked: true });
  await until(first.from + 0.17);
  await a.set({ pressed: false });
  await until(second.from - 0.03);
  await a.set({ shot: "send", pointer: "send" });
  await until(second.from + 0.13);
  await a.set({ pressed: true, videoSent: true });
  a.mark("sent");
  await until(second.from + 0.17);
  await a.set({ pressed: false });
  await until(second.to);
  await a.set({ shot: "whole" });
  await until(1);
  stopClock();
  await a.set({ playing: false, clock: 6 });
  await a.wait(900);

  // Closing the editor uncovers a desktop that is ready to go again
  a.snap({ recording: false, seconds: 0, picked: false, sent: false });
  await a.click("close");
  await a.set({ editor: false });
  await a.wait(500);
  a.snap({ ...INITIAL });
  await a.move("rest");
}

export function HeroDemo() {
  return (
    <Stage
      width={1120}
      height={640}
      compact={{ below: 680, width: 358, height: 484 }}
      initial={INITIAL}
      poster={POSTER}
      script={script}
      cursor={{ at: REST }}
      className="fr fr-hero"
      tokens={{ "--ss-font": "system-ui, -apple-system, sans-serif" }}
    >
      {(s, _rect, layout) => (
        <>
          <div className="fr-desktop">
            <InvoicesApp layout={layout} picked={s.picked} sent={s.sent} live />
          </div>
          <RecordingBar recording={s.recording} seconds={s.seconds} hidden={s.editor} />
          <Editor
            layout={layout}
            show={s.editor}
            zooms={s.zooms}
            playing={s.playing}
            head={s.head}
            seconds={s.clock}
            shot={s.shot}
            pointer={s.pointer}
            pressed={s.pressed}
            picked={s.videoPicked}
            sent={s.videoSent}
          />
          <span
            data-target="rest"
            style={{ position: "absolute", left: REST[layout].x, top: REST[layout].y }}
          />
        </>
      )}
    </Stage>
  );
}
