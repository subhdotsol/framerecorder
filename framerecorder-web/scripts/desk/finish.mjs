// Softens and tints the shadows of the render, and writes the picture the page uses.
// node scripts/desk/finish.mjs <render.png>
import sharp from "sharp";

const smooth = (a, b, v) => { const t = Math.min(1, Math.max(0, (v - a) / (b - a))); return t * t * (3 - 2 * t); };
const { data, info } = await sharp(process.argv[2]).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
const TINT = [44, 58, 92];
for (let i = 0; i < data.length; i += 4) {
  const alpha = data[i + 3] / 255, shadow = 1 - smooth(0.82, 0.99, alpha);
  const dark = 1 - smooth(0, 40, Math.max(data[i], data[i + 1], data[i + 2]));
  for (let c = 0; c < 3; c++) data[i + c] += (TINT[c] - data[i + c]) * shadow * dark;
  data[i + 3] *= 1 - 0.42 * shadow * dark;
}
await sharp(data, { raw: info }).webp({ quality: 88, alphaQuality: 92 }).toFile("public/art/desk-paper.webp");
