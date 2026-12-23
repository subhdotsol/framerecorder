"use client";

import { useEffect, useRef, useState } from "react";

const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Whether an element is on screen. Always false for people who asked for less motion. */
export function useSeen<T extends Element>(threshold = 0.4) {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    if (!ref.current || still()) return;
    const watch = new IntersectionObserver(([entry]) => setSeen(entry.isIntersecting), { threshold });
    watch.observe(ref.current);
    return () => watch.disconnect();
  }, [threshold]);
  return [ref, seen] as const;
}

/**
 * Steps through a short loop while on screen: beat 0 for lengths[0] ms, then 1, and so on.
 * `rest` is what a still page shows, so make it the beat that tells the story.
 */
export function useBeats<T extends Element>(lengths: readonly number[], rest: number) {
  const [ref, seen] = useSeen<T>();
  const [beat, setBeat] = useState(rest);
  useEffect(() => {
    if (!seen) return;
    const timer = setTimeout(() => setBeat((beat + 1) % lengths.length), lengths[beat]);
    return () => clearTimeout(timer);
  }, [seen, beat, lengths]);
  return [ref, beat] as const;
}
