/** The recording being edited: what happens in it, and when, in seconds. */

export const LENGTH = 14;

export type Part = "zoom" | "pointer" | "camera" | "blur" | "captions";
export type Block = readonly [start: number, end: number];

export const ZOOMS: Block[] = [[1.5, 4.6], [6.3, 10.6]];
export const CLICKS = [2.4, 7.2];
export const CAMERA: Block = [0.6, 9.2];
export const BLUR: Block = [4.0, 12.6];
export const LINES = [
  { at: [0.7, 3.4] as Block, words: ["Pick", "a", "client"] },
  { at: [5.2, 8.0] as Block, words: ["then", "press", "send"] },
  { at: [9.0, 12.4] as Block, words: ["and", "it’s", "on", "its", "way"] },
];

/** What the editor has changed about it. */
export type Look = { zooms: number[]; pointer: number; camera: number; round: boolean; blur: number; caption: string };
export const LOOK: Look = { zooms: [1.6, 2], pointer: 1.2, camera: 1, round: false, blur: 7, caption: "dark" };

const within = (t: number, [start, end]: Block) => t >= start && t < end;

/** Everything on screen at one moment. */
export function sceneAt(t: number) {
  const line = LINES.findIndex(({ at }) => within(t, at));
  const said = line < 0 ? -1 : Math.floor(((t - LINES[line].at[0]) / (LINES[line].at[1] - LINES[line].at[0] - 0.7)) * LINES[line].words.length);
  return {
    zoom: ZOOMS.findIndex((block) => within(t, block)),
    camera: within(t, CAMERA),
    blur: within(t, BLUR),
    line,
    word: said,
    spot: t < 1.4 ? 0 : t < 5.9 ? 1 : 2,
    picked: t >= CLICKS[0],
    sent: t >= CLICKS[1] + 0.1,
    clicks: CLICKS.filter((at) => t >= at).length,
  };
}
export type Scene = ReturnType<typeof sceneAt>;

/** The part being shown off at each moment, until someone takes over. */
export function tourAt(t: number): Part {
  return t < 1.4 ? "captions" : t < 4 ? "zoom" : t < 6 ? "blur" : t < 8.6 ? "pointer" : t < 9.2 ? "zoom" : t < 11 ? "captions" : "blur";
}
