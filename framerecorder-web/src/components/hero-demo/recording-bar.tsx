import { CircleEllipsis, House, Mic, Pause, Timer, Trash2, Video, Volume2 } from "lucide-react";

const GLYPH = { size: 17, strokeWidth: 2, "aria-hidden": true } as const;

/** Frame Recorder's floating controls: a dark pill over any desktop. */
export function RecordingBar({
  recording,
  seconds,
  hidden,
}: {
  recording: boolean;
  seconds: number;
  hidden: boolean;
}) {
  return (
    <div className="fr-bar" data-recording={recording || undefined} data-hidden={hidden || undefined}>
      <span className="fr-record" data-on={recording || undefined} data-target="record">
        <span />
      </span>
      <span className="fr-bar__group" data-show={!recording || undefined}>
        <span className="fr-bar__source">Invoices</span>
        <span className="fr-bar__rule" />
        <Mic {...GLYPH} />
        <Volume2 {...GLYPH} />
        <Video {...GLYPH} />
        <Timer {...GLYPH} />
        <span className="fr-bar__rule" />
        <House {...GLYPH} />
        <CircleEllipsis {...GLYPH} />
      </span>
      <span className="fr-bar__group" data-show={recording || undefined}>
        <span className="fr-bar__time">0:0{Math.min(seconds, 9)}</span>
        <span className="fr-bar__rule" />
        <Pause {...GLYPH} />
        <Trash2 {...GLYPH} />
      </span>
    </div>
  );
}
