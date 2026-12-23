// Draws the site's artwork: blue shapes made of grain and vertical streaks,
// with a hot core. `node scripts/make-art.mjs [name]` writes public/art/*.webp.
import sharp from "sharp";

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const smooth = (a, b, v) => { const t = clamp((v - a) / (b - a)); return t * t * (3 - 2 * t); };
const mix = (a, b, t) => a + (b - a) * t;
const mix3 = (a, b, t) => [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)];
const hash = (x, y = 0) => { let h = Math.imul(x | 0, 374761393) + Math.imul(y | 0, 668265263); h = Math.imul(h ^ (h >>> 13), 1274126177); return ((h ^ (h >>> 16)) >>> 0) / 4294967296; };
const noise1 = (x) => { const i = Math.floor(x), f = x - i; return mix(hash(i, 7), hash(i + 1, 7), f * f * (3 - 2 * f)); };
const noise2 = (x, y) => { const i = Math.floor(x), j = Math.floor(y), f = x - i, g = y - j, u = f * f * (3 - 2 * f), v = g * g * (3 - 2 * g); return mix(mix(hash(i, j), hash(i + 1, j), u), mix(hash(i, j + 1), hash(i + 1, j + 1), u), v); };

// Distances to shapes: negative inside.
const box = (x, y, cx, cy, w, h, r) => { const qx = Math.abs(x - cx) - w + r, qy = Math.abs(y - cy) - h + r; return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r; };
const arch = (x, y, cx, top, half, foot) => { const cy = top + half; return y < cy ? Math.hypot(x - cx, y - cy) - half : Math.max(Math.abs(x - cx) - half, y - foot); };
const polygon = (x, y, pts) => {
  let d = Infinity, s = 1;
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const [ax, ay] = pts[i], [bx, by] = pts[j], ex = bx - ax, ey = by - ay, wx = x - ax, wy = y - ay;
    const t = clamp((wx * ex + wy * ey) / (ex * ex + ey * ey));
    d = Math.min(d, Math.hypot(wx - ex * t, wy - ey * t));
    if ((ay > y) !== (by > y) && x < ((bx - ax) * (y - ay)) / (by - ay) + ax) s = -s;
  }
  return s * d;
};

const BLUE = [58, 88, 222], DEEP = [26, 48, 160], PALE = [186, 200, 255], DARK = [20, 30, 34];
const HOT = [238, 88, 58], WARM = [255, 160, 104], GLOW = [255, 232, 198];

// Each piece says, at a point (x across, y down, in units of its height):
// body: distance to the shape. cut: distance to what is open right through.
// wells: recesses, each darker than the last. core: the dark opening, with
// heat rising in it from 0 (cold) to 1. lines: distance to fine drawn lines.
const POINTER = [[0, 0], [0, 0.30], [0.069, 0.236], [0.118, 0.347], [0.166, 0.326], [0.118, 0.219], [0.212, 0.219]];

const PIECES = {
  // A voice: streaks under a wandering line
  wave: {
    w: 1600, h: 1100, foot: [0.7, 1], contrast: 1,
    at(x, y) {
      const t = x / 1.4545;
      const top = 0.3 - 0.15 * Math.sin(t * 6.1 + 0.5) - 0.035 * Math.sin(t * 17 + 2);
      const side = Math.max(0.09 - x, x - 1.365);
      const line = Math.abs(y - top - 0.17 - 0.03 * noise1(x * 9) - 0.008 * noise1(x * 40));
      return { body: Math.max(top - y, side), wells: [], core: Math.max(top + 0.24 - y, side + 0.16), cut: 1, heat: smooth(top + 0.2, 0.9, y) * smooth(0.36, 0.72, noise1(x * 44)) * 1.15, line, noRim: true };
    },
  },
  lock: {
    w: 1100, h: 1200, foot: [0.8, 0.99],
    at(x, y) {
      const cx = 0.4583, ring = (r) => (y < 0.31 ? Math.hypot(x - cx, y - 0.31) - r : Math.max(Math.abs(x - cx) - r, y - 0.52));
      const shackle = Math.max(ring(0.215), -ring(0.128));
      const plate = box(x, y, cx, 0.715, 0.335, 0.265, 0.07);
      const key = Math.min(Math.hypot(x - cx, y - 0.655) - 0.058, polygon(x, y, [[cx - 0.026, 0.68], [cx + 0.026, 0.68], [cx + 0.052, 0.86], [cx - 0.052, 0.86]]));
      return { body: Math.min(shackle, plate), wells: [box(x, y, cx, 0.725, 0.265, 0.2, 0.05)], core: box(x, y, cx, 0.735, 0.185, 0.165, 0.09), cut: key, heat: smooth(0.2, 0.0, key) * smooth(0.5, 0.78, y), grid: y > 0.45 };
    },
  },
  // Two tiers of arches, each one a frame with a light on inside
  arcade: {
    w: 2400, h: 1000, foot: [0.7, 0.99],
    at(x, y) {
      const W = 2.4, side = Math.max(0.09 - x, x - (W - 0.09));
      const rim = 0.1 + 0.05 * ((x - W / 2) / (W / 2)) ** 2;
      const low = (n) => { const p = (W - 0.18) / n, i = Math.floor((x - 0.09) / p); return [0.09 + (i + 0.5) * p, p]; };
      const [ax, ap] = low(7), [bx, bp] = low(14);
      const big = arch(x, y, ax, 0.47, ap * 0.34, 2), small = arch(x, y, bx, rim + 0.09, bp * 0.29, 0.355);
      const sill = Math.min(Math.abs(y - 0.4), Math.abs(y - 0.425), Math.abs(y - rim - 0.045));
      const near = 1 - Math.abs(x - W / 2) / (W / 2);
      return { body: Math.max(rim - y, side), wells: [big - 0.03, small - 0.014], core: Math.min(big, small), cut: 1, heat: y > 0.43 ? smooth(0.42, 0.86, y) * (0.55 + 0.45 * near) : 0.42 * smooth(rim + 0.12, 0.37, y) * near, line: sill, blocks: true };
    },
  },
};

// The desktop's wallpaper: the same light, edge to edge
PIECES.wall = {
  w: 1400, h: 800, foot: [2, 3], contrast: 1, ground: [239, 239, 248],
  at(x, y) {
    const top = -0.1 - 0.1 * Math.sin(x * 2.6 + 0.4);
    return { body: (top - y) * 0.6, wells: [], core: top + 0.55 - y, cut: 1, heat: smooth(top + 0.58, 1.04, y) * (0.55 + 0.6 * noise1(x * 30)), noRim: true };
  },
};

// A tall card: the click, framed
PIECES.press = {
  w: 1000, h: 1300, foot: [2, 3], contrast: 0.3, ground: [250, 250, 253],
  at(x, y) {
    const cx = 0.3846, frame = (w, h, r) => box(x, y, cx, 0.62, w, h, r);
    const pointer = polygon(x - 0.31, y - 0.47, POINTER.map(([a, b]) => [a * 0.92, b * 0.92])) - 0.01;
    return { body: -0.5, wells: [frame(0.32, 0.31, 0.05), frame(0.262, 0.252, 0.042)], core: frame(0.205, 0.195, 0.034), cut: pointer, heat: 0.85 * smooth(0.28, 0, pointer) * smooth(0.42, 0.62, y), grid: y > 0.3 };
  },
};

async function draw(name) {
  const { w, h, at, foot, contrast = 0.45, ground } = PIECES[name];
  const out = Buffer.alloc(w * h * 4);
  for (let px = 0; px < w; px++) {
    const x = px / h;
    // One set of streaks for the whole height, so they read as light falling
    const fine = noise1(x * 190), wide = noise1(x * 46 + 40), broad = noise1(x * 13 + 9);
    const streak = clamp(0.5 * fine + 0.38 * wide + 0.24 * broad - 0.06);
    const bright = contrast * smooth(0.5, 0.86, streak), dim = contrast * smooth(0.45, 0.15, streak);
    const reach = 0.09 * (noise1(x * 120 + 90) + 0.6 * noise1(x * 34 + 5) - 0.8);
    for (let py = 0; py < h; py++) {
      const y = py / h, p = at(x, y), g = hash(px, py), g2 = hash(px + 911, py + 77);
      const soft = mix(0.075, 0.012, smooth(0.1, 0.55, y));
      // Grain: the edge breaks into dots before it goes
      const dense = smooth(-0.055, soft, -p.body) ** 1.7;
      let alpha = clamp(dense + (g < dense ? 0.75 : -0.35) * (1 - dense));
      if (alpha <= 0 && !ground) continue;
      let c = mix3(BLUE, DEEP, 0.55 * smooth(0.0, 0.3, -p.body) * (0.6 + 0.4 * broad));
      c = mix3(c, PALE, 0.5 * (1 - smooth(0, soft * 2.2, -p.body)) + 0.8 * bright * (1 - 0.5 * smooth(0.3, 0.8, y)));
      c = mix3(c, DEEP, 0.6 * dim);
      if (p.grid) {
        const gx = Math.abs(((x * 30) % 1) - 0.5), gy = Math.abs(((y * 26) % 1) - 0.5);
        c = mix3(c, PALE, 0.34 * Math.max(smooth(0.46, 0.5, gx), smooth(0.46, 0.5, gy)));
      }
      if (p.blocks) {
        const row = Math.floor(y * 34), bx = Math.abs(((x * 17 + (row % 2) * 0.5) % 1) - 0.5), by = Math.abs(((y * 34) % 1) - 0.5);
        c = mix3(c, PALE, 0.24 * Math.max(smooth(0.47, 0.5, bx), smooth(0.44, 0.5, by)));
      }
      for (const well of p.wells) {
        c = mix3(c, DEEP, 0.72 * smooth(0.0, -0.012, well) * smooth(-0.16, 0, well));
        c = mix3(c, PALE, 0.62 * smooth(0.006, 0, Math.abs(well)));
      }
      const inside = smooth(0.004, -0.028, p.core);
      if (inside > 0) {
        const heat = clamp(p.heat * (0.72 + 0.5 * streak));
        let k = mix3(mix3(DEEP, DARK, smooth(0, -0.07, p.core)), HOT, smooth(0.08, 0.55, heat));
        k = mix3(k, WARM, smooth(0.5, 0.82, heat));
        k = mix3(k, GLOW, smooth(0.8, 1, heat));
        c = mix3(c, k, inside);
        if (!p.noRim) c = mix3(c, mix3(PALE, WARM, smooth(0.05, 0.4, p.heat)), 0.55 * smooth(0.007, 0, Math.abs(p.core)));
      }
      if (p.line !== undefined) c = mix3(c, PALE, 0.7 * smooth(0.0035, 0.0005, p.line));
      alpha *= smooth(-0.002, 0.004, p.cut);
      alpha *= 1 - smooth(foot[0] - 0.08, foot[1] - 0.09, y + reach);
      const n = (g - 0.5) * 26 + (noise2(x * 260, y * 260) - 0.5) * 16 + (g2 > 0.996 ? 60 : 0);
      if (ground) { c = mix3(ground, c, clamp(alpha)); alpha = 1; }
      const o = (py * w + px) * 4;
      for (let i = 0; i < 3; i++) out[o + i] = clamp(c[i] + n, 0, 255);
      out[o + 3] = clamp(alpha) * 255;
    }
  }
  await sharp(out, { raw: { width: w, height: h, channels: 4 } }).webp({ quality: 80, alphaQuality: 80 }).toFile(`public/art/${name}.webp`);
}

const only = process.argv[2];
for (const name of Object.keys(PIECES)) if (!only || only === name) await draw(name);
