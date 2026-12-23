import Image from "next/image";
import { GithubLink, REPO_URL } from "./github-link";

const LINK = "rounded-sm underline-offset-4 hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-primary";

export function SiteFooter() {
  return (
    <footer className="relative isolate mt-4 overflow-hidden bg-[linear-gradient(to_bottom,#ffffff,#f3f7fc_120px)] sm:mt-8">
      <div className="mx-auto flex max-w-[1168px] flex-col items-center px-4 pt-6 pb-[190px] text-center sm:px-6 lg:pb-[max(180px,13vw)]">
        <StickyNote />
        <h2 className="mt-7 max-w-[560px] text-display-sm text-balance sm:text-display">
          Press record. We’ll frame it.
        </h2>
        <div className="mt-7">
          <GithubLink>View on GitHub</GithubLink>
        </div>
        <p className="mt-5 flex flex-wrap items-center justify-center gap-x-4 gap-y-2 text-sm text-muted">
          <span className="flex items-center gap-2">
            <Image src="/logo.svg" alt="" width={18} height={18} />
            Frame Recorder
          </span>
          <a href={`${REPO_URL}/blob/master/LICENSE`} target="_blank" rel="noopener noreferrer" className={LINK}>MIT license</a>
          <a href={`${REPO_URL}/issues`} target="_blank" rel="noopener noreferrer" className={LINK}>Report a bug</a>
        </p>
      </div>
      <Desk />
    </footer>
  );
}

function StickyNote() {
  return (
    <div aria-hidden className="relative h-[142px] w-[150px] -rotate-6">
      {/* One long shadow, falling away from a low light at the top left */}
      <svg viewBox="0 0 300 300" className="absolute top-0 left-0 -z-10 w-[300px] max-w-none overflow-visible">
        <defs>
          <linearGradient id="note-shade" x1="0.25" y1="0.2" x2="0.8" y2="0.95">
            <stop offset="0" stopColor="#3b4a66" stopOpacity="0.42" />
            <stop offset="1" stopColor="#3b4a66" stopOpacity="0" />
          </linearGradient>
          <filter id="note-blur" x="-20%" y="-20%" width="140%" height="140%">
            <feGaussianBlur stdDeviation="5" />
          </filter>
        </defs>
        <path d="M146 6 L262 172 L236 262 L118 262 L6 138 Z" fill="url(#note-shade)" filter="url(#note-blur)" />
      </svg>
      <div className="grid size-full place-items-center bg-[linear-gradient(to_bottom,#f3dc3f,#fbe94f_16%,#fdee62_70%,#f8e44c)] [border-radius:1px_1px_14px_2px/1px_1px_5px_2px]">
        <p className="-rotate-3 text-left font-hand text-[27px] leading-[0.95] text-[#2b2a24]">
          Record the
          <br />
          demo before
          <br />
          <span className="ml-7">4 o’clock!</span>
        </p>
      </div>
    </div>
  );
}

/**
 * A desk after a day of recording, in a half circle: partway up both sides,
 * low under the words. The footer's bottom padding is the height of the middle.
 */
function Desk() {
  return (
    <Image
      src="/art/desk-paper.webp"
      alt=""
      width={2880}
      height={840}
      sizes="(min-width: 960px) 100vw, 960px"
      className="pointer-events-none absolute bottom-0 left-1/2 -z-20 w-[960px] max-w-none -translate-x-1/2 min-[960px]:w-full"
    />
  );
}
