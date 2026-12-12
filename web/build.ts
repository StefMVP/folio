// Builds the Web/PWA frontend into web/dist/ (embedded by rust-embed in src/server.rs).
import { rm, mkdir, cp, readdir } from "node:fs/promises";
import { existsSync } from "node:fs";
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

const files = await readdir(dist, { recursive: true });
console.log(`built ${files.length} files into ${dist}: ${rel(js.path)} ${(js.size / 1024).toFixed(1)} KB, ${rel(css.path)} ${(css.size / 1024).toFixed(1)} KB`);
