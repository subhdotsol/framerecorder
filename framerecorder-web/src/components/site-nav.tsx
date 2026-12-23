"use client";

import Image from "next/image";
import { useSyncExternalStore } from "react";
import { GithubLink } from "./github-link";

const LINKS = [
  ["Editing", "#editing"],
  ["Speed", "#speed"],
  ["Privacy", "#privacy"],
  ["Questions", "#questions"],
];

const SHRINK_AFTER = 65;

function onScroll(notify: () => void) {
  window.addEventListener("scroll", notify, { passive: true });
  return () => window.removeEventListener("scroll", notify);
}

const MOTION = "duration-300 ease-[cubic-bezier(0.32,0.72,0,1)] motion-reduce:transition-none";

export function SiteNav() {
  const small = useSyncExternalStore(onScroll, () => window.scrollY > SHRINK_AFTER, () => false);
  return (
    <header data-small={small || undefined} className="arrive arrive-nav group sticky top-0 z-50">
      {/* Only this backing changes size, so nothing on the page is laid out again */}
      <div
        aria-hidden
        className={`absolute inset-x-0 top-0 bottom-0 -z-10 bg-white transition-[left,right,top,border-radius,background-color,box-shadow] ${MOTION} group-data-small:inset-x-[max(6px,calc((100%-72rem)/2))] group-data-small:top-2 group-data-small:rounded-[20px] group-data-small:bg-white/85 group-data-small:shadow-[0_0_0_1px_rgb(0_0_0/0.06),0_8px_24px_-10px_rgb(20_30_60/0.22)] group-data-small:backdrop-blur-lg sm:group-data-small:inset-x-[max(12px,calc((100%-72rem)/2))]`}
      />
      <div className={`mx-auto grid h-16 transition-[translate] ${MOTION} group-data-small:translate-y-1 w-full max-w-[1168px] grid-cols-[auto_1fr] items-center px-4 sm:px-6 lg:grid-cols-[1fr_auto_1fr]`}>
        <nav aria-label="Sections" className="hidden gap-7 text-sm font-medium text-muted lg:flex">
          {LINKS.map(([name, href]) => (
            <a key={href} href={href} className="transition-colors duration-150 hover:text-foreground">
              {name}
            </a>
          ))}
        </nav>
        <a href="#top" className="flex items-center gap-2.5 rounded-lg text-base font-medium">
          <Image src="/logo.svg" alt="" width={28} height={28} loading="eager" />
          Frame Recorder
        </a>
        <div className="justify-self-end">
          <GithubLink variant="secondary">GitHub</GithubLink>
        </div>
      </div>
    </header>
  );
}
