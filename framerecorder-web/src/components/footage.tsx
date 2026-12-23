/** Small pictures of a clip: its frames and its sound, for the timelines. */

const WALL = 'url("/art/wall.webp") center / cover';

/** One frame of the recording. `near` is how far the video had zoomed in. */
export function Frame({ near = 1, sent }: { near?: number; sent?: boolean }) {
  return (
    <span className="relative block h-full w-[68px] flex-none overflow-hidden border-r border-black/25" style={{ background: WALL }}>
      <span
        className="absolute inset-x-[9px] inset-y-[6px] overflow-hidden rounded-[2.5px] bg-white shadow-[0_1px_3px_rgb(0_0_0/0.35)]"
        style={{ transform: `scale(${near})`, transformOrigin: "82% 38%" }}
      >
        <span className="absolute inset-y-0 left-0 w-[20%] bg-[#ededf0]" />
        {[18, 38, 58, 78].map((top, i) => (
          <span key={top} className="absolute left-[26%] h-[7%] rounded-full bg-[#d6d7de]" style={{ top: `${top}%`, width: `${[26, 20, 24, 17][i]}%` }} />
        ))}
        <span className="absolute top-[18%] left-[62%] h-[11%] w-[26%] rounded-[1px] bg-[#2a2c33]" />
        <span className="absolute top-[42%] left-[62%] h-[14%] w-[20%] rounded-[1.5px]" style={{ background: sent ? "#2f9e6e" : "#2a2c33" }} />
      </span>
    </span>
  );
}

/** Speech: bursts of words with breaths between. Stretches to whatever holds it. */
export function Wave({ seed = 0, points = 160 }: { seed?: number; points?: number }) {
  const heights = Array.from({ length: points }, (_, i) => {
    const n = i + seed * 37;
    const word = Math.max(0, Math.sin(n * 0.21) + 0.55 * Math.sin(n * 0.083 + 1.3));
    const grain = 0.45 + 0.55 * Math.abs(Math.sin(n * 12.9898) * Math.cos(n * 4.137));
    return Math.min(0.94, 0.05 + 0.62 * word * grain);
  });
  const edge = (sign: number) => heights.map((h, i) => `${i} ${(50 + sign * h * 50).toFixed(1)}`);
  return (
    <svg viewBox={`0 0 ${points - 1} 100`} preserveAspectRatio="none" className="block size-full" aria-hidden>
      <path d={`M${edge(-1).join("L")}L${edge(1).reverse().join("L")}Z`} fill="currentColor" />
    </svg>
  );
}
