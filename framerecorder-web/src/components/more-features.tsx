import {
  ArrowUpRight, Crop, FolderSearch, Gauge, Image as Picture, Keyboard, Languages, LifeBuoy, Moon,
  Music, Package, Pause, Scissors, Smartphone, Timer, Type, Undo2, Volume2, Film,
} from "lucide-react";
import { Section, SectionHeader } from "./section";

const FEATURES = [
  [Pause, "Pause and resume"],
  [Timer, "Countdown"],
  [Keyboard, "Shortcuts you can change"],
  [LifeBuoy, "Keeps your recording if it crashes"],
  [Scissors, "Split, trim and reorder"],
  [Gauge, "Speed up to 16×"],
  [Volume2, "Voice and Mac sound saved separately"],
  [Type, "Text"],
  [ArrowUpRight, "Arrows"],
  [Picture, "Wallpapers, or your own"],
  [Music, "Music"],
  [Crop, "Crop"],
  [Smartphone, "16:9, 9:16 and 1:1"],
  [Film, "GIF export"],
  [Undo2, "Undo everything"],
  [FolderSearch, "Searchable library"],
  [Moon, "Light and dark"],
  [Languages, "13 languages"],
] as const;

export function MoreFeatures() {
  return (
    <Section id="more">
      <SectionHeader centered label="And the rest" Glyph={Package} title="Also in the 2.3 MB." />
      <ul className="mx-auto mt-8 flex max-w-[960px] flex-wrap justify-center gap-3 sm:mt-10">
        {FEATURES.map(([Glyph, name]) => (
          <li key={name} className="chip flex h-11 items-center gap-2.5 rounded-xl pr-4 pl-3.5 text-[15px] font-medium">
            <Glyph size={17} strokeWidth={1.9} aria-hidden className="text-ink-blue" />
            {name}
          </li>
        ))}
      </ul>
    </Section>
  );
}
