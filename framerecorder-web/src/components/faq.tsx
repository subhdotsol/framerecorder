import { Plus } from "lucide-react";
import { Section } from "./section";

const QUESTIONS = [
  ["Is it really free?", "Yes. It is open source under the MIT license, and there is no paid plan."],
  ["How do I install it?", "For now you build it yourself, with Rust and Apple’s command line tools. The steps are on GitHub. A signed app you can just download is not ready yet."],
  ["Which Macs does it run on?", "Macs with Apple silicon, on macOS 15 or later. There are no plans for Windows or Linux, because the app is built on Apple’s own frameworks."],
  ["Can I turn the zooms off?", "Yes. Move, stretch, add or remove any of them. Nothing you do in the editor touches the original recording."],
  ["Where do my recordings go?", "Into Movies/Frame Recorder, or any folder you pick. They stay on your Mac."],
  ["Do captions need the internet?", "No. macOS turns your speech into text on your Mac. You can keep the captions in the video or save them as an SRT file."],
];

export function Faq() {
  return (
    <Section id="questions" className="grid gap-8 lg:grid-cols-[1fr_1.6fr] lg:gap-16">
      <h2 className="text-xl leading-[1.375rem] font-medium tracking-[-0.02em] sm:text-[2rem] sm:leading-[2.1875rem]">
        Questions
      </h2>
      <div className="border-t border-line">
        {QUESTIONS.map(([question, answer]) => (
          <details key={question} name="faq" className="group border-b border-line">
            <summary className="flex cursor-pointer list-none items-center justify-between gap-6 py-5 text-base font-medium sm:text-xl sm:leading-[1.4375rem] [&::-webkit-details-marker]:hidden">
              {question}
              <Plus size={20} strokeWidth={1.75} aria-hidden className="flex-none text-muted transition-transform duration-200 group-open:rotate-45" />
            </summary>
            <p className="max-w-[560px] pb-6 text-base leading-6 text-pretty text-muted">{answer}</p>
          </details>
        ))}
      </div>
    </Section>
  );
}
