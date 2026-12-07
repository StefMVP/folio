// Builds the Web/PWA frontend into web/dist/ (embedded by rust-embed in src/server.rs).
import { rm, mkdir, cp, readdir } from "node:fs/promises";
import { existsSync } from "node:fs";
import { deflateSync } from "node:zlib";
import { join } from "node:path";

const root = import.meta.dir;
const dist = join(root, "dist");
const FONT = process.env.FOLIO_INTER_WOFF2 ?? join(root, "public", "Inter.woff2");

// Check before dist is removed, so a failed check keeps the last good build.
// A script after a stylesheet waits for the CSS, so the early API fetch must come first (web/test/perf.mjs checks the effect).
{
  const src = await Bun.file(join(root, "src", "index.html")).text();
  if (!(src.indexOf("window.__pre") >= 0 && src.indexOf("window.__pre") < src.indexOf('rel="stylesheet"')))
    throw new Error("index.html: keep the early fetch <script> (window.__pre) above the stylesheet <link>");
}
await rm(dist, { recursive: true, force: true });
await mkdir(join(dist, "assets"), { recursive: true });

const out = await Bun.build({
  entrypoints: [join(root, "src", "main.ts")],
  outdir: join(dist, "assets"),
  naming: { entry: "[name]-[hash].[ext]", asset: "[name]-[hash].[ext]", chunk: "[name]-[hash].[ext]" },
  target: "browser",
  minify: true,
  sourcemap: "none",
});
if (!out.success) {
  for (const log of out.logs) console.error(log);
  process.exit(1);
}
const rel = (p: string) => "/assets/" + p.split("/").pop();
const js = out.outputs.find((o) => o.path.endsWith(".js"));
const css = out.outputs.find((o) => o.path.endsWith(".css"));
if (!js || !css) throw new Error("build did not emit both JS and CSS");

const html = (await Bun.file(join(root, "src", "index.html")).text()).replace("%JS%", rel(js.path)).replace("%CSS%", rel(css.path));
await Bun.write(join(dist, "index.html"), html);

for (const f of await readdir(join(root, "public"))) await cp(join(root, "public", f), join(dist, f));
if (!existsSync(join(dist, "Inter.woff2"))) {
  if (!existsSync(FONT)) throw new Error(`missing Inter.woff2 (set FOLIO_INTER_WOFF2 or add web/public/Inter.woff2)`);
  await cp(FONT, join(dist, "Inter.woff2"));
}

/* PNG app icons, rasterised from the same shapes as public/icon.svg (512 units). */
function inRound(x: number, y: number) {
  const r = 112, cx = Math.min(Math.max(x, r), 512 - r), cy = Math.min(Math.max(y, r), 512 - r);
  return (x - cx) ** 2 + (y - cy) ** 2 <= r * r;
}
const inPage = (x: number, y: number) => x >= 168 && x <= 360 && y >= 120 && y <= 392 && !(x > 288 && y < 192 && x - 288 > y - 120);
const inFold = (x: number, y: number) => x >= 288 && x <= 360 && y >= 120 && y <= 192 && x - 288 >= y - 120 - 0.5 && x - 288 <= 72;
const capsule = (x: number, y: number, x1: number, x2: number, cy: number) => {
  const px = Math.min(Math.max(x, x1), x2);
  return (x - px) ** 2 + (y - cy) ** 2 <= 100;
};
function color(x: number, y: number): [number, number, number, number] {
  if (!inRound(x, y)) return [0, 0, 0, 0];
  if (capsule(x, y, 208, 320, 268) || capsule(x, y, 208, 288, 316)) return [17, 19, 24, 255];
  if (inFold(x, y)) return [217, 220, 225, 255];
  if (inPage(x, y)) return [255, 255, 255, 255];
  return [17, 19, 24, 255];
}
const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
const crc32 = (b: Uint8Array) => { let c = 0xffffffff; for (const x of b) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
function chunk(type: string, data: Uint8Array) {
  const out = new Uint8Array(12 + data.length);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, data.length);
  out.set(new TextEncoder().encode(type), 4);
  out.set(data, 8);
  dv.setUint32(8 + data.length, crc32(out.subarray(4, 8 + data.length)));
  return out;
}
function png(size: number, opaque: boolean) {
  const raw = new Uint8Array(size * (size * 4 + 1));
  const s = 512 / size, N = 4;
  for (let y = 0; y < size; y++) {
    raw[y * (size * 4 + 1)] = 0;
    for (let x = 0; x < size; x++) {
      let r = 0, g = 0, b = 0, a = 0;
      for (let j = 0; j < N; j++) for (let i = 0; i < N; i++) {
        const c = opaque && !inRound((x + (i + 0.5) / N) * s, (y + (j + 0.5) / N) * s) ? ([17, 19, 24, 255] as const) : color((x + (i + 0.5) / N) * s, (y + (j + 0.5) / N) * s);
        r += c[0] * c[3]; g += c[1] * c[3]; b += c[2] * c[3]; a += c[3];
      }
      const o = y * (size * 4 + 1) + 1 + x * 4;
      raw[o] = a ? Math.round(r / a) : 0; raw[o + 1] = a ? Math.round(g / a) : 0; raw[o + 2] = a ? Math.round(b / a) : 0; raw[o + 3] = Math.round(a / (N * N));
    }
  }
  const ihdr = new Uint8Array(13);
  const dv = new DataView(ihdr.buffer);
  dv.setUint32(0, size); dv.setUint32(4, size);
  ihdr.set([8, 6, 0, 0, 0], 8);
  const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", new Uint8Array())];
  return Buffer.concat(parts);
}
await Bun.write(join(dist, "icon-180.png"), png(180, true)); // iOS draws its own mask, so fill the corners
await Bun.write(join(dist, "icon-192.png"), png(192, false));
await Bun.write(join(dist, "icon-512.png"), png(512, true));

const files = await readdir(dist, { recursive: true });
console.log(`built ${files.length} files into ${dist}: ${rel(js.path)} ${(js.size / 1024).toFixed(1)} KB, ${rel(css.path)} ${(css.size / 1024).toFixed(1)} KB`);
