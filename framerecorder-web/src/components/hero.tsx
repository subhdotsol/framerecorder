import Image from "next/image";
import { ChevronRight } from "lucide-react";
import { GithubLink } from "./github-link";
import { HeadingCycler } from "./heading-cycler";
import { HeroDemo } from "./hero-demo/hero-demo";
import { Roses } from "./roses";

export function Hero() {
  return (
    <section id="top" className="relative isolate overflow-hidden bg-[linear-gradient(to_bottom_in_oklab,#0061c9_0%,#0a74d9_50%,#45b0f5_72%,#b9e9ff_100%)] text-white">
      <Climber />
      <div className="mx-auto w-full max-w-[1168px] px-4 pt-14 sm:px-6 sm:pt-20">
        <a
          href="#more"
          className="arrive arrive-pill group relative inline-flex h-7 items-center rounded-full bg-white/20 pr-2 pl-[3px] text-xs font-medium shadow-[inset_0_0_0_1px_rgb(255_255_255/0.3)] backdrop-blur-md transition-colors duration-150 after:absolute after:-inset-2 hover:bg-white/30 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white"
        >
          <span className="flex h-[22px] items-center rounded-full bg-white px-2 text-foreground">New in 0.2.0</span>
          <span className="ml-2">Arrows, pictures and blur</span>
          <ChevronRight size={13} strokeWidth={2.4} aria-hidden className="ml-0.5 transition-[translate] duration-150 group-hover:translate-x-0.5" />
        </a>
        <h1 className="arrive arrive-title mt-5 text-display-sm sm:mt-6 sm:text-display">
          <span className="sr-only">Record demos, tutorials, lessons, bug reports and updates that zoom in where you click.</span>
          <span aria-hidden>
            Record <HeadingCycler />
            <br />
            that zoom in <br className="min-[1440px]:hidden" />
            where you click.
          </span>
        </h1>
        <p className="arrive arrive-text mt-4 max-w-[430px] text-base leading-6 text-pretty text-white sm:text-lg sm:leading-7">
          Record your Mac, and get a polished video back. Free, open source, and
          nothing leaves your computer.
        </p>
        <div className="arrive arrive-actions mt-7 flex flex-wrap items-center gap-3 [--btn-focus:white]">
          <GithubLink>View on GitHub</GithubLink>
          <a
            href="#how"
            className="btn btn-secondary h-12 px-6 text-base"
          >
            How it works
          </a>
        </div>
        <p className="arrive arrive-actions mt-4 text-sm text-white">For Macs with Apple silicon, macOS 15 or later</p>
        <div className="relative mt-12 sm:mt-16">
          {/* On a phone the roses only look over the top of the window */}
          <Roses sizes="200px" className="absolute -top-[62px] -right-5 -z-10 w-[190px] md:hidden" />
          <HeroDemo />
        </div>
      </div>
    </section>
  );
}

/** A sunlit wall at the right edge, with roses growing off it. */
function Climber() {
  return (
    <div aria-hidden className="absolute inset-y-0 right-0 -z-10 hidden w-[250px] md:block lg:w-[460px] xl:w-[600px] min-[1600px]:w-[660px]">
      <div className="absolute inset-y-0 right-0 hidden w-[max(0px,calc((100vw-1120px)/2-28px))] overflow-hidden bg-[linear-gradient(to_bottom,#f6e6dc,#f3dfcf_60%,#ecd6c4)] shadow-[-1px_0_0_rgb(255_255_255/0.5)] xl:block arrive arrive-roses">
        <Image src="/art/climbing-rose.webp" alt="" width={1320} height={1726} loading="eager" sizes="(min-width: 1600px) 660px, 600px" className="rose-shadow absolute top-24 -right-14 w-[600px] min-[1600px]:w-[660px] max-w-none opacity-20 blur-[5px] brightness-0" />
      </div>
      <Roses sizes="(min-width: 1600px) 660px, (min-width: 1280px) 600px, (min-width: 1024px) 460px, 250px" className="absolute top-6 right-0 w-full lg:top-2" />
    </div>
  );
}
