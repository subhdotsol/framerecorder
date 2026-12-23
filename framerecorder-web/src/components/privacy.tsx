import Image from "next/image";
import { CodeXml, FolderClosed, ShieldCheck, UserRoundX } from "lucide-react";
import { Card, CardText, Section, SectionHeader } from "./section";

const FACTS = [
  [UserRoundX, "No account", "Open the app and record. There is nothing to sign up for."],
  [CodeXml, "Open source", "MIT licensed. Read every line, or change it."],
] as const;

const FILES = [
  ["Invoice walkthrough.mp4", "Today"],
  ["Onboarding.mp4", "Yesterday"],
  ["Bug on checkout.mp4", "Monday"],
];

export function Privacy() {
  return (
    <Section id="privacy">
      <SectionHeader label="Privacy" Glyph={ShieldCheck} title="Your screen is your business.">
        Recording, editing, captions and export all happen on your Mac.
      </SectionHeader>
      <div className="mt-10 grid gap-4 sm:mt-12 md:grid-cols-2 lg:grid-cols-[1fr_1.15fr_1fr]">
        <div className="grid gap-4">
          {FACTS.map(([Glyph, name, text]) => (
            <Card key={name} className="flex min-h-[200px] flex-col justify-between gap-8 p-6">
              <span className="chip grid size-11 place-items-center rounded-xl bg-white! text-ink-blue">
                <Glyph size={20} strokeWidth={1.8} aria-hidden />
              </span>
              <CardText title={name}>{text}</CardText>
            </Card>
          ))}
        </div>
        <Card className="grid place-items-center px-8 py-10 max-md:order-first md:max-lg:order-last md:max-lg:col-span-2">
          <Image src="/art/lock.webp" alt="" width={1100} height={1200} sizes="360px" className="w-full max-w-[340px]" />
        </Card>
        <Card className="flex flex-col justify-between gap-8 p-6 pb-0">
          <CardText title="No upload">Recordings are ordinary files in your Movies folder.</CardText>
          <div aria-hidden className="rounded-t-[20px] bg-white p-4 pb-6 text-sm shadow-[0_0_0_1px_rgb(0_0_0/0.03),0_10px_30px_-12px_rgb(20_30_90/0.25)]">
            <p className="flex items-center gap-2 pb-3 font-medium">
              <FolderClosed size={16} strokeWidth={1.8} className="text-ink-blue" />
              Frame Recorder
            </p>
            {FILES.map(([name, when]) => (
              <div key={name} className="flex h-14 items-center gap-3 border-t border-line">
                <span className="h-8 w-12 flex-none rounded-md" style={{ background: 'url("/art/wall.webp") center / cover' }} />
                <span className="min-w-0">
                  <span className="block truncate font-medium">{name}</span>
                  <span className="block text-xs text-muted">{when}</span>
                </span>
              </div>
            ))}
          </div>
        </Card>
      </div>
    </Section>
  );
}
