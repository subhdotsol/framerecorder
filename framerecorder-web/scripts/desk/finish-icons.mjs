// Trims the heading's little pictures. node scripts/desk/finish-icons.mjs <folder of renders>
import { mkdirSync, readdirSync } from "node:fs";
import sharp from "sharp";

const from = process.argv[2], to = "public/art/heading";
mkdirSync(to, { recursive: true });
for (const name of readdirSync(from).filter((n) => n.endsWith(".png"))) {
  await sharp(`${from}/${name}`)
    .trim({ threshold: 8 })
    .resize(256, 256, { fit: "contain", background: { r: 0, g: 0, b: 0, alpha: 0 } })
    .webp({ quality: 90 })
    .toFile(`${to}/${name.replace(".png", ".webp")}`);
}
