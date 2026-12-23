import { MousePointerClick } from "lucide-react";
import { Card, CardText, Section, SectionHeader } from "./section";
import { ExportPanel, RecordPanel, StopScene } from "./step-panels";

export function HowItWorks() {
  return (
    <Section id="how">
      <SectionHeader centered label="How it works" Glyph={MousePointerClick} title="You click. It zooms.">
        No keyframes to place. Use your Mac the way you always do, and the video
        keeps up.
      </SectionHeader>
      <div className="mt-10 grid gap-4 sm:mt-12 md:grid-cols-2 lg:grid-cols-3">
        <Card className="flex flex-col justify-between gap-8 p-6">
          <CardText title="Record">A display, a window, or an area you drag.</CardText>
          <RecordPanel />
        </Card>
        <Card className="min-h-[440px] bg-ink-blue text-white">
          <StopScene />
          <div className="relative p-6">
            <h3 className="text-xl leading-[1.4375rem] tracking-[-0.01em]">Stop</h3>
            <p className="mt-2 max-w-[280px] text-base leading-6 text-pretty text-white/90">
              The editor opens, with zooms already placed where you clicked.
            </p>
          </div>
        </Card>
        <Card className="flex flex-col justify-between gap-8 p-6 md:max-lg:col-span-2">
          <CardText title="Export">Up to 4K at 60 frames per second, or a GIF.</CardText>
          <ExportPanel />
        </Card>
      </div>
    </Section>
  );
}
