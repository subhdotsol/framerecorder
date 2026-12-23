"use client";

import Image from "next/image";
import { useEffect, useRef, useState } from "react";

const WORDS = ["demos", "tutorials", "lessons", "bug reports", "updates"];
const HOLD_MS = 2200;

/** One word of the heading, swapped every couple of seconds with a small object beside it. */
export function HeadingCycler() {
  const [{ now, before }, setTurn] = useState({ now: 0, before: -1 });
  const held = useRef(false);

  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const timer = setInterval(() => {
      if (!held.current) setTurn(({ now }) => ({ now: (now + 1) % WORDS.length, before: now }));
    }, HOLD_MS);
    return () => clearInterval(timer);
  }, []);

  const state = (i: number) => (i === now ? "in" : i === before ? "out" : "idle");
  return (
    <span className="whitespace-nowrap" onPointerEnter={() => (held.current = true)} onPointerLeave={() => (held.current = false)}>
      <span className="cycler mr-[0.16em] ml-[0.04em] h-[1em] w-[1.12em] align-[-0.17em]">
        {WORDS.map((word, i) => (
          <span key={word} data-state={state(i)} className="cycler-art">
            <Image src={`/art/heading/${word.replace(" ", "-")}.webp`} alt="" width={256} height={256} sizes="80px" loading="eager" className="size-full object-contain" />
          </span>
        ))}
      </span>
      <span className="cycler">
        {WORDS.map((word, i) => (
          <span key={word} data-state={state(i)} className="cycler-word">{word}</span>
        ))}
      </span>
    </span>
  );
}
