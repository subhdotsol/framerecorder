"use client";

import Image from "next/image";
import { useEffect, useRef, useState } from "react";
import { Card, CardText } from "./section";

const LINES = [
  ["So", "this", "is", "the", "new", "invoice", "page"],
  ["Pick", "a", "client", "and", "press", "send"],
];

export function CaptionsCard() {
  const box = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ line: 0, word: 5 });

  useEffect(() => {
    if (!box.current || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    let timer: ReturnType<typeof setInterval> | undefined;
    const watch = new IntersectionObserver(([entry]) => {
      clearInterval(timer);
      if (!entry.isIntersecting) return;
      timer = setInterval(() => {
        // Two beats of quiet after the last word, then the next line
        setAt(({ line, word }) =>
          word < LINES[line].length + 1 ? { line, word: word + 1 } : { line: (line + 1) % LINES.length, word: 0 },
        );
      }, 340);
    });
    watch.observe(box.current);
    return () => {
      clearInterval(timer);
      watch.disconnect();
    };
  }, []);

  return (
    <Card className="flex flex-col justify-between gap-6 p-6 pb-2 sm:p-8 sm:pb-3">
      <CardText title="Captions from what you say">
        Ten styles, or an SRT file. macOS does the listening on your Mac, so
        your voice isn’t sent anywhere.
      </CardText>
      <div ref={box} className="relative">
        <Image src="/art/wave.webp" alt="" width={1600} height={1100} sizes="(min-width: 768px) 500px, 100vw" className="w-full" />
        <p
          aria-hidden
          className="absolute bottom-[21%] left-1/2 flex -translate-x-1/2 gap-[0.28em] rounded-xl bg-[#16181d]/90 px-4 py-2.5 text-[15px] font-semibold whitespace-nowrap text-white lg:text-lg"
        >
          {LINES[at.line].map((word, i) => (
            <span
              key={`${at.line}-${i}`}
              className="transition-[color,opacity] duration-150"
              style={{ opacity: i <= at.word ? 1 : 0.45, color: i === at.word ? "#ff9d6e" : undefined }}
            >
              {word}
            </span>
          ))}
        </p>
      </div>
    </Card>
  );
}
