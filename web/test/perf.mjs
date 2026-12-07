// Load-time measurement for the folio web UI against a running server.
// Usage: node web/test/perf.mjs [base-url] [--json out.json]
// Needs playwright-core (PLAYWRIGHT_CORE=/path/to/playwright-core) and Chromium (CHROMIUM=/usr/bin/chromium).
// Reports per profile: first paint, content visible, requests, bytes, and a waterfall;
// warm reload bytes; refresh bytes after a vault change; and whether the UI shows content while one API call hangs.
import { createRequire } from "node:module";
import { readFileSync, writeFileSync } from "node:fs";

const require = createRequire(import.meta.url);
const chromium = () => require(process.env.PLAYWRIGHT_CORE ?? "playwright-core").chromium;
const base = (process.argv[2] && !process.argv[2].startsWith("--") ? process.argv[2] : "http://127.0.0.1:7795").replace(/\/$/, "");
const jsonOut = process.argv.includes("--json") ? process.argv[process.argv.indexOf("--json") + 1] : null;

const PROFILES = {
  desktop: null,
  slow4g: { down: 1.6e6 / 8, up: 750e3 / 8, lat: 150, cpu: 4 },
  slow3g: { down: 400e3 / 8, up: 400e3 / 8, lat: 400, cpu: 4 },
};
const contentVisible = () => { const v = document.querySelector("#view"); return !!v && v.textContent.trim().length > 20 && !v.querySelector(".izero b"); };

async function session(browser, prof, { cache = false } = {}) {
  const P = PROFILES[prof];
  const ctx = await browser.newContext(P ? { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } : { viewport: { width: 1440, height: 900 } });
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: !cache });
  if (P) {
    await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: P.lat, downloadThroughput: P.down, uploadThroughput: P.up });
    await cdp.send("Emulation.setCPUThrottlingRate", { rate: P.cpu });
  }
  const reqs = new Map();
  cdp.on("Network.requestWillBeSent", (e) => reqs.set(e.requestId, { url: e.request.url.replace(base, ""), t0: e.timestamp }));
  cdp.on("Network.responseReceived", (e) => { const r = reqs.get(e.requestId); if (r) { r.status = e.response.status; r.enc = e.response.headers["content-encoding"] ?? e.response.headers["Content-Encoding"] ?? ""; } });
  cdp.on("Network.loadingFinished", (e) => { const r = reqs.get(e.requestId); if (r) { r.t1 = e.timestamp; r.bytes = e.encodedDataLength; } });
  cdp.on("Network.loadingFailed", (e) => { const r = reqs.get(e.requestId); if (r) { r.t1 = e.timestamp; r.bytes = 0; r.failed = true; } });
  return { ctx, page, cdp, reqs };
}
const kb = (n) => Math.round(n / 102.4) / 10;
const total = (reqs) => [...reqs.values()].reduce((a, r) => a + (r.bytes ?? 0), 0);

async function cold(browser, prof, path) {
  const s = await session(browser, prof);
  const t0 = Date.now();
  await s.page.goto(base + path, { waitUntil: "commit", timeout: 120000 });
  await s.page.waitForFunction(contentVisible, null, { timeout: 180000, polling: 50 });
  const visible = Date.now() - t0;
  const paint = await s.page.evaluate(() => Object.fromEntries(performance.getEntriesByType("paint").map((p) => [p.name, Math.round(p.startTime)])));
  await s.page.waitForTimeout(1500);
  const list = [...s.reqs.values()].filter((r) => r.t1 && !r.url.startsWith("/api/ws"));
  const start = Math.min(...list.map((r) => r.t0));
  const waterfall = list.sort((a, b) => a.t0 - b.t0).map((r) => ({ url: r.url.slice(0, 50), start_ms: Math.round((r.t0 - start) * 1000), end_ms: Math.round((r.t1 - start) * 1000), KB: kb(r.bytes), enc: r.enc || "-" }));
  await s.ctx.close();
  return { prof, path, first_paint_ms: paint["first-contentful-paint"] ?? paint["first-paint"], content_visible_ms: visible, requests: list.length, KB: kb(total(s.reqs)), waterfall };
}

async function warmAndRefresh(browser, prof, path) {
  const s = await session(browser, prof, { cache: true });
  await s.page.goto(base + path, { timeout: 120000 });
  await s.page.waitForFunction(contentVisible, null, { timeout: 180000, polling: 50 });
  await s.page.waitForTimeout(1500);
  s.reqs.clear();
  const t0 = Date.now();
  await s.page.reload({ waitUntil: "commit" });
  await s.page.waitForFunction(contentVisible, null, { timeout: 180000, polling: 50 });
  const warmVisible = Date.now() - t0;
  await s.page.waitForTimeout(1500);
  const warmKB = kb(total(s.reqs));
  s.reqs.clear();
  // Same work as an app resume or a vault_changed event: the visibility handler schedules a full refresh.
  await s.page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await s.page.waitForTimeout(3000);
  const refresh = [...s.reqs.values()].filter((r) => !r.url.startsWith("/api/ws"));
  await s.ctx.close();
  return { prof, warm_visible_ms: warmVisible, warm_KB: warmKB, refresh_requests: refresh.length, refresh_KB: kb(total(s.reqs)) };
}

async function stall(browser, pattern) {
  const s = await session(browser, "slow4g");
  await s.page.route(pattern, () => { /* never answer */ });
  const t0 = Date.now();
  await s.page.goto(base + "/inbox", { waitUntil: "commit" });
  // Content, or the error screen with its retry: never a blank page.
  const shown = await s.page.waitForFunction(() => { const v = document.querySelector("#view"); return v && v.textContent.trim().length > 20 ? (v.querySelector(".izero b") ? "error screen" : "content") : null; }, null, { timeout: 20000, polling: 100 })
    .then((h) => h.jsonValue(), () => null);
  const ms = Date.now() - t0;
  await s.ctx.close();
  return { stalled: pattern, shown, ms: shown ? ms : null };
}

// --check FILE: apply the budgets to a recorded run, without a browser.
const checkFile = process.argv.includes("--check") ? process.argv[process.argv.indexOf("--check") + 1] : null;
const out = checkFile ? JSON.parse(readFileSync(checkFile, "utf8")) : await measure();
async function measure() {
const browser = await chromium().launch({ executablePath: process.env.CHROMIUM ?? "/usr/bin/chromium" });
const idx = await (await fetch(base + "/api/index?full=1")).json();
const largest = idx.notes.filter((n) => !n.is_base && !n.is_board).sort((a, b) => b.size - a.size)[0];
const bigPath = "/note/" + largest.path.split("/").map(encodeURIComponent).join("/");
const out = { base, at: new Date().toISOString(), largest_note_KB: kb(largest.size), cold: [], warm: [], stall: [] };
for (const prof of ["desktop", "slow4g", "slow3g"]) out.cold.push(await cold(browser, prof, "/inbox"));
for (const prof of ["desktop", "slow4g"]) out.cold.push(await cold(browser, prof, bigPath));
for (const prof of ["desktop", "slow4g"]) out.warm.push(await warmAndRefresh(browser, prof, "/inbox"));
for (const p of ["**/api/lints", "**/api/board", "**/api/index*", "**/api/base/**"]) out.stall.push(await stall(browser, p));
await browser.close();

for (const c of out.cold) {
  console.log(`\n## cold ${c.prof} ${c.path.slice(0, 40)}: first paint ${c.first_paint_ms} ms, content ${c.content_visible_ms} ms, ${c.requests} req, ${c.KB} KB`);
  for (const w of c.waterfall) console.log(`  ${String(w.start_ms).padStart(6)} → ${String(w.end_ms).padStart(6)} ms ${String(w.KB).padStart(7)} KB ${w.enc.padEnd(4)} ${w.url}`);
}
console.log("\n## warm reload and refresh");
for (const w of out.warm) console.log(`  ${w.prof}: warm content ${w.warm_visible_ms} ms, ${w.warm_KB} KB; refresh ${w.refresh_requests} req, ${w.refresh_KB} KB`);
console.log("\n## one API call hangs (slow4g)");
for (const s of out.stall) console.log(`  ${s.stalled}: ${s.shown ? `${s.shown} in ${s.ms} ms` : "BLANK after 20 s"}`);
return out;
}
if (jsonOut) writeFileSync(jsonOut, JSON.stringify(out, null, 2));

/* ---------- budgets: exit 1 on a regression. Exact checks first; the one time limit is ~2x the measured 1.1 s. ---------- */
const fails = [];
const budget = (ok, what) => { if (!ok) fails.push(what); };
for (const c of out.cold) {
  const tag = `${c.prof} ${c.path.slice(0, 30)}`;
  const urls = c.waterfall.filter((w) => w.url.startsWith("/api/")).map((w) => w.url);
  const dup = urls.filter((u, i) => urls.indexOf(u) !== i);
  budget(!dup.length, `${tag}: the same API GET ran more than once (${[...new Set(dup)].join(", ")}); concurrent GETs must share one request in api()`);
  const raw = c.waterfall.filter((w) => w.enc === "-" && w.KB > 1 && !/\.(woff2|png|jpe?g|gif|webp|avif|mp4|webm|mov)(\?|$)/i.test(w.url) && !w.url.startsWith("/api/attachments"));
  budget(!raw.length, `${tag}: uncompressed text responses (${raw.map((w) => w.url).join(", ")}); keep the server CompressionLayer`);
  const idx = c.waterfall.find((w) => w.url.startsWith("/api/index")), js = c.waterfall.find((w) => /^\/assets\/.*\.js/.test(w.url));
  // Throttled only: on localhost the bundle loads before any fetch can start.
  budget(c.prof === "desktop" || (idx && js && idx.start_ms < js.end_ms), `${tag}: /api/index starts after the bundle loads; keep the early fetch script in index.html above the stylesheet`);
}
const s4 = out.cold.find((c) => c.prof === "slow4g" && c.path === "/inbox");
budget(s4.KB <= 300, `slow4g /inbox cold load is ${s4.KB} KB (budget 300 KB)`);
budget(s4.content_visible_ms <= 2500, `slow4g /inbox content at ${s4.content_visible_ms} ms (budget 2500 ms)`);
for (const w of out.warm) {
  budget(w.warm_KB <= 30, `${w.prof} warm reload is ${w.warm_KB} KB (budget 30 KB): check Cache-Control and ETag`);
  budget(w.refresh_KB <= 10, `${w.prof} refresh is ${w.refresh_KB} KB (budget 10 KB): unchanged API data must return 304`);
}
for (const st of out.stall) budget(st.shown && (st.shown === "content" || st.stalled.includes("/api/index")), `${st.stalled} hangs: page shows ${st.shown ?? "nothing"}; only config and the list may block first paint`);
console.log(fails.length ? `\n${fails.length} budget(s) failed:\n- ${fails.join("\n- ")}` : "\nAll budgets pass.");
process.exit(fails.length ? 1 : 0);
