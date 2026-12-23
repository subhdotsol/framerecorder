"use client";

import Image from "next/image";
import { useEffect, useRef } from "react";

const START_AFTER = 700; // once the heading is in
const GIVE_UP_AFTER = 4000;

/**
 * A climbing rose that grows once, then rests as a sharp still. The film has a
 * clear background, which Safari only reads from HEVC and the others from WebM.
 * If it can't play, or less motion is asked for, the still is all there is.
 */
export function Roses({ sizes, className = "" }: { sizes: string; className?: string }) {
  const box = useRef<HTMLDivElement>(null);
  const film = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    const el = box.current, video = film.current;
    if (!el || !video || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    // The phone's roses and the desktop's are both on the page; only the ones on show should load
    if (!el.getClientRects().length) return;

    const timers: ReturnType<typeof setTimeout>[] = [];
    const rest = (stage: "done" | "still") => {
      if (el.dataset.stage === "done" || el.dataset.stage === "still") return;
      el.dataset.stage = stage;
      // The still fades in over the last frame, then the film can go
      timers.push(setTimeout(() => {
        video.removeAttribute("src");
        video.load();
      }, 700));
    };
    const giveUp = setTimeout(() => rest("still"), GIVE_UP_AFTER);
    const onPlaying = () => {
      clearTimeout(giveUp);
      if (!el.dataset.stage) el.dataset.stage = "grow";
    };
    const onEnded = () => rest("done");
    const onError = () => rest("still");
    video.addEventListener("playing", onPlaying);
    video.addEventListener("ended", onEnded);
    video.addEventListener("error", onError);
    const safari = navigator.vendor.startsWith("Apple");
    const small = el.clientWidth < 300;
    video.src = `/art/rose-grow${small ? "-small" : ""}.${safari ? "mp4" : "webm"}`;
    timers.push(giveUp, setTimeout(() => video.play().catch(onError), START_AFTER));
    return () => {
      timers.forEach(clearTimeout);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("error", onError);
      delete el.dataset.stage;
    };
  }, []);

  return (
    <div ref={box} aria-hidden className={`roses pointer-events-none ${className}`}>
      <video ref={film} muted playsInline preload="auto" tabIndex={-1} className="absolute inset-0 size-full" />
      <Image src="/art/climbing-rose.webp" alt="" width={1320} height={1726} loading="eager" sizes={sizes} className="relative w-full max-w-none" />
    </div>
  );
}
