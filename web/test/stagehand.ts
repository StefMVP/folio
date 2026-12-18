// End-to-end check of the embedded Web/PWA frontend against the real Rust server.
// Spawns `cargo run -- serve` on a generic fixture vault, then drives desktop (1440x900)
// and mobile (393x852) Chrome through Stagehand. Fails on console errors, horizontal
// overflow, or any broken flow. Screenshots go to web/test/shots/ for review.
// Set STAGEHAND_MODULE to an explicit dist/index.mjs path if Bun cannot resolve the package directly.
const { Stagehand, localBrowser } = await import(
  process.env.STAGEHAND_MODULE ?? "@browserbasehq/stagehand"
);
import { mkdirSync, mkdtempSync, writeFileSync, copyFileSync, existsSync, readFileSync, rmSync, utimesSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";

const here = import.meta.dir;
const repo = join(here, "..", "..");
const shots = join(here, "shots");
mkdirSync(shots, { recursive: true });
if (!existsSync(join(repo, "web", "dist", "index.html"))) throw new Error("web/dist is missing: run `bun run build` first");

/* ---------- fixture vault ---------- */
const tmp = mkdtempSync(join(tmpdir(), "folio-e2e-"));
const vault = join(tmp, "vault");
const day = 86400;
const now = Math.floor(Date.now() / 1000);
const startOfToday = Math.floor(new Date(new Date().setHours(0, 0, 0, 0)).getTime() / 1000);
function put(rel: string, body: string, mtime?: number) {
  const p = join(vault, rel);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, body);
  if (mtime) utimesSync(p, mtime, mtime);
}
const fm = (tags: string[], extra = "") => `---\n${tags.length ? "tags:\n" + tags.map((t) => `  - ${t}\n`).join("") : ""}${extra}---\n\n`;
put("Inbox/Weekly planning.md", fm(["planning"], "source_url: https://example.com/planning\n") + "# Weekly planning\n\nReview the open tasks and pick **three outcomes** for the week. See [[Alpha]].\n\n- Check the board\n- Archive old notes\n", now - 60);
put("Inbox/Ring buffer notes.md", fm(["reading"]) + "# Ring buffer notes\n\nThe zephyrine benchmark shows lower overhead than a perf buffer.\n", now - 600);
put("Inbox/Chart capture.md", fm(["media"]) + "# Chart capture\n\nA chart from the last run.\n\n![[chart.jpg]]\n", now - 1200);
put("Inbox/Demo clip.md", fm(["media"]) + "# Demo clip\n\nShort screen recording.\n\n![[clip.webm]]\n", Math.max(startOfToday - 3600, now - day));
put("Inbox/Loose thought.md", "# Loose thought\n\nSomething to connect with [[Missing page]] later.\n", now - 3 * day);
put("Projects/Alpha.md", fm(["planning"]) + "# Alpha\n\nFirst project.\n", now - 5 * day);
put("Projects/Beta.md", fm(["media"]) + "# Beta\n\nSecond project.\n", now - 5 * day);
put("Reference/Glossary.md", fm(["reference"]) + "# Glossary\n\n## Terms\n\n| Term | Meaning |\n| --- | --- |\n| Vault | A folder of notes |\n\n```sh\nfolio serve\n```\n\n- [ ] Add more terms\n- [x] Create the page\n", now - 6 * day);
put("Ideas/Faster search.md", fm([], "status: active\ndescription: Trigram index for search\nupdated: 2026-11-01\n") + "# Faster search\n", now - 7 * day);
put("Ideas/Offline maps.md", fm([], "status: unreviewed\ndescription: Cache map tiles offline\nupdated: 2026-11-02\n") + "# Offline maps\n", now - 7 * day);
put("IDEAS.base", `filters:\n  and:\n    - file.inFolder("Ideas")\nproperties:\n  description:\n    displayName: Description\nviews:\n  - type: table\n    name: Ideas\n    order: [file.name, status, description, updated]\n  - type: table\n    name: Unreviewed\n    filters:\n      and:\n        - status == "unreviewed"\n    order: [file.name, status, description]\n`);
put("TODO.md", "---\nkanban-plugin: board\n---\n\n## Backlog\n\n- [ ] [[Projects/Alpha|Alpha kickoff]]\n- [ ] Draft the release notes #writing\n\n## TODO\n\n- [ ] Fix the sync edge case #dev 📅 2030-01-15\n- [ ] Review pull requests #dev\n\n## Done\n\n- [x] Ship the first build\n\n## File to note\n\n");
put("PROMPTS.md", "# PROMPTS\n\nReusable prompt snippets.\n", now - 8 * day);
put("SCRATCH.md", "# SCRATCH\n\nQuick scratchpad.\n", now - 9 * day);
const longPinPath = "Reference/Long pinned architecture decision note title that wraps beyond two lines in the sidebar.md";
const longPinTitle = "Long pinned architecture decision note title that wraps beyond two lines in the sidebar";
put(longPinPath, fm(["reference"]) + `# ${longPinTitle}\n\nLong pinned note.\n`, now - 9 * day);
put("Loose root memo.md", fm(["planning"]) + "# Loose root memo\n\nUnorganized root note.\n", now - 9 * day);
put("reports/status.html", "<!doctype html><html><head><title>Status report</title></head><body style=\"font:14px sans-serif;padding:24px\"><h1>Status</h1><p>All checks pass.</p></body></html>", now - 60);
put("reports/baseline.html", "<!doctype html><html><head><title>Baseline report</title></head><body style=\"font:14px sans-serif;padding:24px\"><h1>Baseline</h1><p>Earlier snapshot.</p></body></html>", now - 3600);
mkdirSync(join(vault, "attachments"), { recursive: true });
copyFileSync(join(here, "fixture", "chart.jpg"), join(vault, "attachments", "chart.jpg"));
copyFileSync(join(here, "fixture", "clip.webm"), join(vault, "attachments", "clip.webm"));
const cfgPath = join(tmp, "config.toml");
writeFileSync(cfgPath, `vault = ${JSON.stringify(vault)}\npinned_paths = ["PROMPTS.md", "SCRATCH.md", ${JSON.stringify(longPinPath)}]\n\n[[actions]]\nid = "stamp"\nlabel = "Sync"\nplacement = ["sidebar-footer", "kanban-mobile-header"]\ncommand = ["sh", "-c", "date >> mod-runs.log"]\ntimeout_secs = 10\n\n[[views]]\nid = "reports"\nlabel = "Reports"\nkind = "html-reports"\n`);

/* ---------- server ---------- */
const port = await (async () => { const s = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } }); const p = s.port; s.stop(true); return p; })();
const base = `http://127.0.0.1:${port}`;
const server = Bun.spawn(["cargo", "run", "--quiet", "--", "--config", cfgPath, "serve", "--vault", vault, "--port", String(port)], {
  cwd: repo, env: { ...process.env, RUST_LOG: "warn", FOLIO_CONFIG: cfgPath }, stdout: "inherit", stderr: "inherit",
});
const deadline = Date.now() + 300_000;
for (;;) {
  try { if ((await fetch(base + "/api/health")).ok) break; } catch { /* not up yet */ }
  if (server.exitCode != null) throw new Error(`server exited with ${server.exitCode}`);
  if (Date.now() > deadline) throw new Error("server did not start in 300 s");
  await Bun.sleep(250);
}
const get = async (p: string) => (await fetch(base + p)).json() as Promise<any>;
const lintCount = (await get("/api/lints")).items.length;
const inboxCount = 5;

/* ---------- harness ---------- */
const problems: string[] = [];
const passed: string[] = [];
const check = (ok: boolean, what: string) => (ok ? passed : problems).push(what);
let current = "";
async function waitFor(page: any, fn: string, ms = 5000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (await page.evaluate(fn)) return true; await page.waitForTimeout(80); }
  return false;
}
async function until(fn: () => Promise<boolean>, ms = 5000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (await fn().catch(() => false)) return true; await Bun.sleep(100); }
  return false;
}
async function open(page: any, path: string, ready: string) {
  current = path;
  await page.goto("about:blank");
  await page.goto(base + path);
  await page.waitForSelector(ready, { timeout: 10000 });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await page.waitForTimeout(350);
}
const center = (page: any, sel: string) => page.evaluate((s: string) => {
  const el = document.querySelector(s); if (!el) return null;
  el.scrollIntoView({ block: "center" });
  const r = el.getBoundingClientRect(); return { x: r.left + Math.min(r.width / 2, 40), y: r.top + r.height / 2 };
}, sel);
async function clickSel(page: any, sel: string, wait = 250) {
  const p = await center(page, sel);
  if (!p) throw new Error(`${current}: no element for ${sel}`);
  await page.click(p.x, p.y);
  await page.waitForTimeout(wait);
}
async function clear(page: any, n: number) { for (let i = 0; i < n; i++) await page.keyPress("Backspace"); await page.waitForTimeout(150); }
async function audit(page: any, name: string) {
  const m = await page.evaluate(() => ({
    sw: document.documentElement.scrollWidth, bw: document.body.scrollWidth,
    vw: document.querySelector("#view")?.scrollWidth ?? 0, iw: window.innerWidth,
    inner: [...document.querySelectorAll("#app *")].filter((e) => {
      const r = e.getBoundingClientRect(); if (!r.width || r.right <= innerWidth + 0.5 || e.closest(".sb")) return false;
      for (let a = e.parentElement; a && a.id !== "app"; a = a.parentElement) if (getComputedStyle(a).overflowX !== "visible" && a.getBoundingClientRect().right <= innerWidth + 0.5) return false;
      return true;
    }).map((e) => e.tagName + "." + e.className + " " + Math.round(e.getBoundingClientRect().right)).slice(0, 5).join(", "),
    inter: document.fonts.check('600 16px "Inter"'),
  }));
  check(m.sw <= m.iw && m.bw <= m.iw && (m.iw > 768 || m.vw <= m.iw) && !m.inner, `${name}: 0 horizontal overflow${m.inner ? ` (past the edge: ${m.inner})` : m.iw <= 768 && m.vw > m.iw ? ` (#view ${m.vw}px > ${m.iw}px)` : ""}`);
  check(m.inter, `${name}: Inter loaded`);
  writeFileSync(join(shots, `${name}.png`), await page.screenshot({ fullPage: false } as any));
}
async function launch(viewport: { width: number; height: number }, dsf: number, hasTouch = false) {
  const browser = await localBrowser.launch({ headless: true, viewport, deviceScaleFactor: dsf, hasTouch } as any);
  const sh = await Stagehand.create({ browser } as any);
  const page: any = (await browser.context.activePage()) ?? (await browser.context.newPage());
  await page.setViewportSize(viewport.width, viewport.height, { deviceScaleFactor: dsf });
  await page.onConsole((m: any) => {
    const type = typeof m.type === "function" ? m.type() : m.type;
    if (type === "error") problems.push(`${current}: console error: ${String(typeof m.text === "function" ? m.text() : m.text)}`);
  });
  return { page, close: () => Promise.race([sh.close(), Bun.sleep(3000)]) };
}
const enc = (p: string) => p.split("/").map(encodeURIComponent).join("/");

/* ---------- desktop ---------- */
async function desktop() {
  const { page, close } = await launch({ width: 1440, height: 900 }, 2);
  try {
    await open(page, "/inbox", "#ilist .r5");
    const c = await page.evaluate(() => ({
      word: !!document.querySelector(".sb .word"),
      searchTop: document.querySelector(".sb .search")!.getBoundingClientRect().top,
      collapseNext: !!document.querySelector(".sbtop .search + .sb-act .iconbtn[data-act=collapse]"),
      mod: (document.querySelector(".foot [data-mod=stamp]") as HTMLElement | null)?.innerText.trim(),
      badge: document.querySelector(".foot .lbadge")?.textContent,
      dots: document.querySelectorAll("#ilist .dot, .pane .dot").length,
      rows: document.querySelectorAll("#ilist .r5").length,
      filterFirst: !!document.querySelector(".list5 > .lhead #iq"),
      placeholder: (document.querySelector("#iq") as HTMLInputElement).placeholder,
    }));
    check(!c.word && c.searchTop <= 12 && c.collapseNext, `sidebar starts with search + collapse (top ${c.searchTop}px, no wordmark)`);
    check(c.mod === "Sync", `sidebar footer renders the mod from GET /api/mods (${JSON.stringify(c.mod)})`);
    check(c.badge === String(lintCount), `lint badge shows GET /api/lints count (${c.badge} = ${lintCount})`);
    check(c.dots === 0 && c.filterFirst && c.placeholder === "Filter inbox…" && c.rows === inboxCount, `Inbox: Filter inbox… on top, ${c.rows} rows, 0 dots`);
    const pins = await page.evaluate((lp: string) => {
      const nav = [...document.querySelectorAll("#nav [data-nav-pin]")].map((a) => (a as HTMLElement).innerText.trim());
      const treeRoot = [...document.querySelectorAll("#tree > a.file")].map((a) => (a as HTMLElement).innerText.trim());
      const unorgBtn = document.querySelector('#tree [data-fold="__unorganized__"]') as HTMLElement | null;
      const scratch = document.querySelector('#nav [data-nav-pin="SCRATCH.md"]') as HTMLElement | null;
      const longEl = document.querySelector(`#nav [data-nav-pin="${lp}"]`) as HTMLElement | null;
      const hr = document.querySelector(".sb .hr") as HTMLElement | null;
      const lbl = longEl?.querySelector(".lbl") as HTMLElement | null;
      let textTop = 0, textBottom = 0;
      const clipped = !!(lbl && getComputedStyle(lbl).overflowY === "hidden");
      if (clipped && lbl) {
        const tr = lbl.getBoundingClientRect();
        textTop = tr.top; textBottom = tr.bottom;
      } else if (longEl) {
        const range = document.createRange();
        if (lbl) range.selectNodeContents(lbl);
        else {
          const tn = [...longEl.childNodes].find((n) => n.nodeType === Node.TEXT_NODE && n.textContent?.trim());
          if (tn) range.selectNodeContents(tn);
        }
        const tr = range.getBoundingClientRect();
        textTop = tr.top; textBottom = tr.bottom;
      }
      const sRect = scratch?.getBoundingClientRect();
      const lRect = longEl?.getBoundingClientRect();
      const hRect = hr?.getBoundingClientRect();
      const lblRect = lbl?.getBoundingClientRect();
      const lh = lbl ? parseFloat(getComputedStyle(lbl).lineHeight) : 0;
      return {
        nav, treeRoot,
        unorgLabel: unorgBtn?.querySelector(".lbl")?.textContent?.trim() ?? unorgBtn?.textContent?.trim() ?? "",
        unorgCount: unorgBtn?.querySelector(".n")?.textContent?.trim() ?? "",
        unorgClosed: unorgBtn?.classList.contains("closed") ?? false,
        hasLbl: !!lbl,
        longTitle: longEl?.getAttribute("title") ?? "",
        noOverlapAbove: !!(sRect && lRect && lRect.top >= sRect.bottom - 0.5 && textTop >= sRect.bottom - 0.5),
        noOverlapBelow: !!(hRect && lRect && hRect.top >= lRect.bottom - 0.5 && textBottom <= hRect.top + 0.5),
        insideBox: !!(lRect && lblRect && lblRect.top >= lRect.top - 0.5 && lblRect.bottom <= lRect.bottom + 0.5),
        clampedTwoLines: !!(lbl && lblRect && lh > 0 && lblRect.height <= lh * 2 + 2 && lbl.scrollHeight > lbl.clientHeight + 1),
      };
    }, longPinPath);
    check(pins.nav.length === 3 && pins.nav[0] === "Prompts" && pins.nav[1] === "Scratch" && pins.treeRoot.length === 0, `pinned notes appear in #nav below Reports and no bare root files appear in #tree (nav=${pins.nav.length}, treeRoot=${pins.treeRoot.length})`);
    check(pins.unorgLabel === "Unorganized" && pins.unorgCount === "1" && pins.unorgClosed, `unorganized root note grouped under collapsed Unorganized fold (${JSON.stringify(pins.unorgLabel)}, count=${pins.unorgCount})`);
    check(pins.hasLbl && pins.longTitle === longPinTitle && pins.noOverlapAbove && pins.noOverlapBelow && pins.insideBox && pins.clampedTwoLines, `long pinned title wraps cleanly capped at 2 lines with 0 overlap (above=${pins.noOverlapAbove}, below=${pins.noOverlapBelow}, inside=${pins.insideBox}, clamped=${pins.clampedTwoLines})`);
    await clickSel(page, '#tree [data-fold="__unorganized__"]', 250);
    const unorgExpanded = await page.evaluate(() => [...document.querySelectorAll('#tree [data-fold="__unorganized__"] + .files:not(.closed) a.file')].map((a) => (a as HTMLElement).innerText.trim()));
    check(unorgExpanded.join() === "Loose root memo", `clicking Unorganized reveals root notes (${unorgExpanded.join(", ")})`);
    await clickSel(page, '#tree [data-fold="__unorganized__"] + .files a.file', 300);
    const rootOpened = await waitFor(page, `location.pathname === "/note/Loose%20root%20memo.md" && !document.querySelector('#tree [data-fold="__unorganized__"]')?.classList.contains("closed")`);
    check(rootOpened, "clicking an unorganized root note opens it and keeps Unorganized expanded");
    await open(page, "/inbox", "#ilist .r5");
    await clickSel(page, '#tree [data-fold="__unorganized__"]', 200);
    await audit(page, "01-desktop-inbox");

    // Filter
    const rows = () => page.evaluate(() => document.querySelectorAll("#ilist .r5").length);
    await clickSel(page, "#iq");
    await page.type("zephyrine"); await page.waitForTimeout(150);
    const r1 = await rows();
    const r1t = await page.evaluate(() => (document.querySelector("#ilist .r5 .it") as HTMLElement)?.innerText);
    await clear(page, 9);
    await page.type("qqzzxx"); await page.waitForTimeout(150);
    const none = await page.evaluate(() => document.querySelector("#ilist .sw-empty")?.textContent);
    await clear(page, 6);
    const r2 = await rows();
    check(r1 === 1 && r1t === "Ring buffer notes" && none === "No items match" && r2 === inboxCount, `Filter inbox… filters live (${inboxCount} → ${r1} → 0 → ${r2})`);
    await page.evaluate(() => (document.activeElement as HTMLElement).blur());

    // Click-to-edit whole document in the preview pane: Esc & blur save through PUT, 12h time shown
    const note = "Inbox/Weekly planning.md";
    await clickSel(page, `[data-pick="${note}"]`);
    await waitFor(page, `!!document.querySelector('.pane .md[data-doc="${note}"] .blk[data-b="1"] p')`);
    const metaTime = await page.evaluate(() => document.querySelector(".pane .meta")?.textContent ?? "");
    check(/\d+:\d{2}\s*(AM|PM)/.test(metaTime) || /Yesterday/.test(metaTime), `12-hour time format shown by default (${metaTime.trim()})`);
    await clickSel(page, '.pane .blk[data-b="1"] p');
    const e1 = await page.evaluate(() => ({ n: document.querySelectorAll(".pane .md.editing textarea").length, v: (document.querySelector(".pane .md.editing textarea") as HTMLTextAreaElement)?.value, f: document.activeElement?.tagName }));
    await page.keyPress("Escape"); await page.waitForTimeout(200);
    const e2 = await page.evaluate(() => document.querySelectorAll(".pane .md.editing").length);
    check(e1.n === 1 && e1.f === "TEXTAREA" && !!e1.v?.includes("**three outcomes**") && !!e1.v?.includes("- Archive old notes") && e2 === 0, "click opens whole document as Markdown, Esc returns to reading");
    await clickSel(page, '.pane .blk[data-b="1"] p');
    await page.type(" Edited by test.");
    await page.keyPress("Escape");
    const saved = await until(async () => (await get("/api/notes/" + enc(note))).content.includes("week. See [[Alpha]]. Edited by test."));
    await waitFor(page, `!!document.querySelector('.pane .blk[data-b="1"]')`);
    const shown = await page.evaluate(() => document.querySelector('.pane .blk[data-b="1"]')!.textContent);
    check(saved && !!shown?.includes("Edited by test."), "Esc saves whole-document edit to disk (PUT /api/notes with X-Folio)");
    await waitFor(page, `!!document.querySelector('.pane .blk[data-b="2"] li')`);
    await clickSel(page, '.pane .blk[data-b="2"] li');
    await page.type(" (blur)");
    await clickSel(page, ".pane .abar");
    const saved2 = await until(async () => (await get("/api/notes/" + enc(note))).content.includes("- Archive old notes (blur)"));
    const ed2 = await page.evaluate(() => document.querySelectorAll(".md.editing").length);
    check(saved2 && ed2 === 0, "blur returns to reading mode and saves");

    // Click targets around the document: blank space, meta line, clicks while editing, text selection
    const editState = () => page.evaluate(() => {
      const ta = document.querySelector(".pane .md.editing textarea") as HTMLTextAreaElement | null;
      return { on: !!ta, focus: document.activeElement === ta, caret: ta?.selectionStart ?? -1, len: ta?.value.length ?? -1 };
    });
    const blankBelow = async () => page.evaluate(() => {
      const r = document.querySelector(".pane .doc")!.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: Math.min(r.bottom, innerHeight) - 30 };
    });
    await waitFor(page, `!!document.querySelector('.pane .md:not(.editing)')`);
    let pt = await blankBelow();
    await page.click(pt.x, pt.y); await page.waitForTimeout(250);
    const k1 = await editState();
    check(k1.on && k1.focus && k1.caret === k1.len, `click on blank space below the text starts edit mode, caret at end (${JSON.stringify(k1)})`);
    pt = await blankBelow();
    await page.click(pt.x, pt.y); await page.waitForTimeout(250);
    const k2 = await editState();
    check(k2.on && k2.focus, `click on blank space while editing keeps edit mode (${JSON.stringify(k2)})`);
    await page.keyPress("Escape"); await page.waitForTimeout(250);
    await clickSel(page, ".pane .meta");
    const k4 = await editState();
    check(k4.on && k4.focus, `click on the meta line starts edit mode (${JSON.stringify(k4)})`);
    await page.keyPress("Escape"); await page.waitForTimeout(250);
    await waitFor(page, `!!document.querySelector('.pane .md:not(.editing) .blk[data-b="1"] p')`);
    const para = await page.evaluate(() => { const r = document.querySelector('.pane .blk[data-b="1"] p')!.getBoundingClientRect(); return { x0: r.left + 4, x1: r.left + Math.min(200, r.width - 4), y: r.top + 12 }; });
    await page.dragAndDrop(para.x0, para.y, para.x1, para.y, { steps: 8, delay: 10 }); await page.waitForTimeout(250);
    const k5 = await page.evaluate(() => ({ on: !!document.querySelector(".pane .md.editing"), sel: String(getSelection()) }));
    check(!k5.on && k5.sel.length > 0, `drag to select text stays in reading mode (${JSON.stringify(k5)})`);
    await page.evaluate(() => getSelection()?.removeAllRanges());
    await audit(page, "02-desktop-inbox-edited");

    // Lightbox
    await open(page, "/note/" + enc("Inbox/Chart capture.md"), ".doc .fig .art img");
    await page.evaluate(() => { const i = document.querySelector(".fig img") as HTMLImageElement; return i.complete ? 1 : new Promise((r) => i.addEventListener("load", r, { once: true })); });
    await audit(page, "03-desktop-editor-image");
    await clickSel(page, ".fig .art", 400);
    const lb = await page.evaluate(() => document.querySelector("#lbx")!.classList.contains("on") && !!document.querySelector("#lbxi img"));
    await page.keyPress("Escape"); await page.waitForTimeout(350);
    const lb2 = await page.evaluate(() => document.querySelector("#lbx")!.classList.contains("on"));
    check(lb && !lb2, "image click opens the lightbox, Esc closes it");

    // Video with speed selector
    await open(page, "/note/" + enc("Inbox/Demo clip.md"), ".doc video");
    const v = await page.evaluate(async () => {
      const v = document.querySelector(".doc video") as HTMLVideoElement;
      if (v.readyState < 1) await new Promise((r) => v.addEventListener("loadedmetadata", r, { once: true }));
      v.muted = true; await v.play(); await new Promise((r) => setTimeout(r, 600)); v.pause();
      return { controls: v.controls, t: v.currentTime, dur: v.duration };
    });
    check(v.controls && v.t > 0.1, `<video controls> plays (t=${v.t.toFixed(2)} s of ${v.dur.toFixed(1)} s)`);
    for (const r of [0.5, 1.5, 2, 1]) {
      await clickSel(page, `[data-rate="${r}"]`);
      const got = await page.evaluate(() => ({ rate: (document.querySelector(".doc video") as HTMLVideoElement).playbackRate, on: document.querySelector("[data-rate].on")?.textContent }));
      check(got.rate === r && got.on === `${r}×`, `${r}× sets playbackRate=${got.rate}`);
    }
    await audit(page, "04-desktop-editor-video");

    // Kanban: inline add, drag and drop, card menu move
    await open(page, "/todo", ".board .card");
    const k = await page.evaluate(() => ({ cols: document.querySelectorAll(".board .col").length, chk: document.querySelectorAll(".board .chk, .board input[type=checkbox]").length, more: document.querySelectorAll(".board .cmore").length, cards: document.querySelectorAll(".board .card").length }));
    check(k.cols === 4 && k.chk === 0 && k.more === k.cards, `Kanban: ${k.cols} lanes, 0 checkboxes, ••• on all ${k.cards} cards`);
    await audit(page, "05-desktop-kanban");
    await clickSel(page, '[data-act=addtask][data-lane="1"]');
    const inp = await page.evaluate(() => ({ id: document.activeElement?.id, ph: document.getElementById("newtask")?.getAttribute("placeholder") }));
    await page.type("Write e2e tests");
    await page.keyPress("Enter");
    const added = await until(async () => (await get("/api/board")).lanes[1].cards.some((c: any) => c.title === "Write e2e tests"));
    const opened = await waitFor(page, `location.pathname.endsWith("/Inbox/Write%20e2e%20tests.md") && !!document.querySelector(".doc .md.editing textarea")`);
    const edFocus = await page.evaluate(() => {
      const ta = document.querySelector<HTMLTextAreaElement>(".doc .md.editing textarea");
      return {
        focused: !!ta && document.activeElement === ta,
        val: ta?.value ?? "",
        caret: ta?.selectionStart ?? -1,
        end: ta?.selectionEnd ?? -1,
      };
    });
    check(
      inp.id === "newtask" && !inp.ph && added && opened && edFocus.focused && edFocus.val === "# Write e2e tests\n\n" && edFocus.caret === edFocus.val.length && edFocus.end === edFocus.val.length,
      `inline + adds card, opens note focused on a blank body line (${JSON.stringify(edFocus)})`,
    );
    // Start typing immediately without clicking into the note; Escape saves cleanly without altering the H1.
    await page.type("Typed immediately.");
    await page.keyPress("Escape");
    const typedSaved = await until(async () => (await get("/api/notes/" + enc("Inbox/Write e2e tests.md"))).content.includes("# Write e2e tests\n\nTyped immediately."));
    await waitFor(page, `document.querySelector(".doc .md h1")?.textContent === "Write e2e tests" && !document.querySelector(".doc .md.editing")`);
    const bodyBlks = await page.evaluate(() => document.querySelectorAll(".doc .md .blk").length);
    check(typedSaved && bodyBlks === 2, `typing right after Enter saves body without clicking in and without duplicating title (blocks=${bodyBlks})`);
    await clickSel(page, ".doc .md .blk");
    await waitFor(page, `!!document.querySelector(".doc .md.editing textarea")`);
    await page.evaluate(() => {
      const ta = document.querySelector<HTMLTextAreaElement>(".doc .md.editing textarea")!;
      ta.value = "# Write full e2e tests\n\nCover title sync.";
      ta.dispatchEvent(new Event("input", { bubbles: true }));
      ta.blur();
    });
    const renamedUrl = await waitFor(page, `location.pathname.endsWith("/Inbox/Write%20full%20e2e%20tests.md")`);
    const renamedBoard = await until(async () => (await get("/api/board")).lanes[1].cards.some((c: any) => c.title === "Write full e2e tests" && c.target === "Inbox/Write full e2e tests" && c.title_source?.state === "note_synced"));
    check(renamedUrl && renamedBoard, "editing a note H1 renames the note URL and syncs the Kanban card title");
    await open(page, "/todo", ".board .card");
    // URL task creation + H1 edit without a blank line before body: never chops to "videos" and never duplicates <h1>.
    await clickSel(page, '[data-act=addtask][data-lane="0"]');
    await page.type("watch more https://www.youtube.com/@lofi.cinema/videos");
    await page.keyPress("Enter");
    const urlOpened = await waitFor(page, `location.pathname.startsWith("/note/Inbox/") && !!document.querySelector(".doc .md.editing textarea")`);
    const urlEd = await page.evaluate(() => {
      const ta = document.querySelector<HTMLTextAreaElement>(".doc .md.editing textarea");
      return {
        focused: !!ta && document.activeElement === ta,
        endsWithUrlBlank: !!ta?.value.endsWith("https://www.youtube.com/@lofi.cinema/videos\n\n"),
        caretAtEnd: !!ta && ta.selectionStart === ta.value.length,
      };
    });
    const urlBoardBefore = await get("/api/board");
    const urlCardBefore = urlBoardBefore.lanes[0].cards[0];
    check(urlOpened && urlEd.focused && urlEd.endsWithUrlBlank && urlEd.caretAtEnd && urlCardBefore.title !== "videos" && urlCardBefore.title_source?.state === "note_synced", `URL TODO card focuses below URL and never truncates to "videos" (got ${JSON.stringify(urlCardBefore?.title)}, ed=${JSON.stringify(urlEd)})`);
    await page.evaluate(() => {
      const ta = document.querySelector<HTMLTextAreaElement>(".doc .md.editing textarea")!;
      ta.value = "# watch more youtube loficinemavideos\nhttps://www.youtube.com/@lofi.cinema/videos";
      ta.dispatchEvent(new Event("input", { bubbles: true }));
      ta.blur();
    });
    const urlRenamed = await waitFor(page, `location.pathname.endsWith("/Inbox/watch%20more%20youtube%20loficinemavideos.md")`);
    const h1Count = await page.evaluate(() => document.querySelectorAll(".doc h1").length);
    const urlBoardAfter = await until(async () => (await get("/api/board")).lanes[0].cards.some((c: any) => c.title === "watch more youtube loficinemavideos" && c.title_source?.state === "note_synced"));
    check(urlRenamed && h1Count === 1 && urlBoardAfter, `editing URL note H1 without blank line renders 1 <h1> (got ${h1Count}) and syncs Kanban card`);
    await open(page, "/todo", ".board .card");
    const urlCardDom = await page.evaluate(() => [...document.querySelectorAll('.col[data-col="0"] .card .tt')].map((e) => e.textContent?.trim()));
    check(urlCardDom.includes("watch more youtube loficinemavideos") && !urlCardDom.includes("videos"), `Kanban DOM shows synced note title (${JSON.stringify(urlCardDom)})`);
    const cardTarget = await page.evaluate(() => {
      const c = [...document.querySelectorAll('.col[data-col="1"] .card')].find((e) => e.textContent?.includes("Write full e2e tests"));
      return c?.getAttribute("data-open") ?? null;
    });
    await clickSel(page, '.col[data-col="1"] .card[data-open]');
    const clickedOpen = await waitFor(page, `location.pathname.startsWith("/note/")`);
    check(!!cardTarget && clickedOpen, "clicking a card opens its note directly");
    await open(page, "/todo", ".board .card");
    const from = await page.evaluate(() => { const c = [...document.querySelectorAll('.col[data-col="0"] .card')].find(e => e.textContent!.includes("Draft the release notes"))!; const r = c.getBoundingClientRect(); return { x: r.left + 30, y: r.top + 14 }; });
    const to = await page.evaluate(() => { const r = document.querySelector('.col[data-col="2"] .card')!.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height * 0.65 }; });
    await page.dragAndDrop(from.x, from.y, to.x, to.y, { steps: 12, delay: 10 });
    const dragged = await until(async () => { const b = await get("/api/board"); return b.lanes[2].cards[0]?.raw.startsWith("Draft the release notes") && !b.lanes[0].cards.some((c: any) => c.raw.startsWith("Draft the release notes")); });
    const draggedDom = await waitFor(page, `[...document.querySelectorAll('.col[data-col="2"] .card')].some(e => e.textContent.includes("Draft the release notes"))`);
    check(dragged && draggedDom, "dropping just below the midpoint places the card first in the destination lane (POST /api/board/move)");
    await clickSel(page, '.col[data-col="1"] .card .cmore');
    const menu = await page.evaluate(() => [...document.querySelectorAll("#cmenu.on button")].map((b) => b.textContent));
    const moveBtn = await page.evaluate(() => { const b = [...document.querySelectorAll("#cmenu.on button")].find((x) => x.textContent === "Move to File to note")!; const r = b.getBoundingClientRect(); return { x: r.left + 20, y: r.top + r.height / 2 }; });
    await page.click(moveBtn.x, moveBtn.y);
    const menuMoved = await until(async () => (await get("/api/board")).lanes[3].cards.length === 1);
    check(!menu.includes("Open note") && menu.includes("Move to File to note") && menu.includes("Delete") && menuMoved, `••• menu omits Open note and moves a card (${menu.join(", ")})`);

    // Base table
    await open(page, "/base/IDEAS.base", "table tbody tr");
    const b1 = await page.evaluate(() => ({ rows: document.querySelectorAll("tbody tr").length, tabs: [...document.querySelectorAll("#itabs button")].map((b) => b.textContent), pill: document.querySelectorAll(".st").length }));
    await audit(page, "06-desktop-base");
    await clickSel(page, '[data-itab="Unreviewed"]');
    const b2 = await page.evaluate(() => document.querySelectorAll("tbody tr").length);
    check(b1.rows === 2 && b1.tabs.join() === "Ideas,Unreviewed" && b1.pill === 2 && b2 === 1, `IDEAS.base: tabs ${b1.tabs.join("/")}, rows ${b1.rows} → ${b2}`);

    // Reports
    await open(page, "/reports", ".rframe");
    const rep = await page.evaluate(() => ({
      src: document.querySelector(".rframe")!.getAttribute("src"),
      sandbox: document.querySelector(".rframe")!.getAttribute("sandbox"),
      items: document.querySelectorAll(".ritem").length,
      order: [...document.querySelectorAll(".ritem .rt-t")].map((e) => (e as HTMLElement).innerText.trim()),
      pills: [...document.querySelectorAll(".rpills button")].map((b) => (b as HTMLElement).innerText.trim()),
      iconOnlyText: [...document.querySelectorAll(".rbar .ract")].map((b) => (b as HTMLElement).innerText.trim()).filter(Boolean),
      iconAria: [...document.querySelectorAll(".rbar .ract")].every((b) => !!b.getAttribute("aria-label") && !!b.getAttribute("title")),
    }));
    await page.waitForTimeout(400);
    check(rep.items === 2 && !!rep.src?.startsWith("/api/reports/") && rep.sandbox === "allow-scripts allow-popups allow-downloads", "Reports: sandboxed iframe preview of discovered reports");
    check(rep.pills.join() === "All,Pinned,Saved,24h" && rep.iconOnlyText.length === 0 && rep.iconAria, `Reports toolbar: icon-only actions with aria-label/title, pills ${rep.pills.join("/")}`);
    check(rep.order[0] === "Status report" && rep.order[1] === "Baseline report", `Reports initial order: ${rep.order.join(" → ")}`);
    // Select the older report, Save it (stays below newer report), then Pin it (moves to top)
    await clickSel(page, '.ritem:nth-child(2)', 350);
    await clickSel(page, '.rbar [data-act="savereport"]', 350);
    const afterSave = await page.evaluate(() => ({
      pressed: document.querySelector('.rbar [data-act="savereport"]')?.getAttribute("aria-pressed"),
      order: [...document.querySelectorAll(".ritem .rt-t")].map((e) => (e as HTMLElement).innerText.trim()),
    }));
    check(afterSave.pressed === "true" && afterSave.order[0] === "Status report" && afterSave.order[1] === "Baseline report", "Saving a report marks it saved without pinning it to the top");
    await clickSel(page, '[data-rpill="Saved"]', 250);
    const savedList = await page.evaluate(() => [...document.querySelectorAll(".ritem .rt-t")].map((e) => (e as HTMLElement).innerText.trim()));
    check(savedList.join() === "Baseline report", `Saved pill filters saved reports (${savedList.join(", ")})`);
    await clickSel(page, '[data-rpill="All"]', 250);
    await clickSel(page, '.rbar [data-act="pin"]', 350);
    const afterPin = await page.evaluate(() => ({
      pressed: document.querySelector('.rbar [data-act="pin"]')?.getAttribute("aria-pressed"),
      order: [...document.querySelectorAll(".ritem .rt-t")].map((e) => (e as HTMLElement).innerText.trim()),
    }));
    check(afterPin.pressed === "true" && afterPin.order[0] === "Baseline report", `Pinning holds report to top (${afterPin.order.join(" → ")})`);
    await audit(page, "07-desktop-reports");

    // Quick switcher
    await open(page, "/inbox", "#ilist .r5");
    await clickSel(page, ".sbtop .search", 200);
    await page.type("glossary"); await page.waitForTimeout(150);
    const top1 = await page.evaluate(() => (document.querySelector(".sw-item.on .nm") as HTMLElement)?.innerText);
    await audit(page, "08-desktop-switcher");
    await page.keyPress("Enter");
    const sw = await waitFor(page, `location.pathname === "/note/Reference/Glossary.md" && !!document.querySelector(".doc table") && !!document.querySelector(".doc pre")`);
    check(top1 === "Glossary" && sw, "Quick Switcher finds and opens a note");

    // Quick capture
    await clickSel(page, ".foot [data-act=capture]", 300);
    const capUi = await page.evaluate(() => ({
      seg: [...document.querySelectorAll("#capseg button")].map((b) => (b as HTMLElement).innerText.trim()),
      url: !!document.querySelector("#capu"),
      tags: !!document.querySelector("#captags"),
    }));
    check(capUi.seg.join() === "Backlog,TODO,Done,Note" && !capUi.url && !capUi.tags, `Quick Capture shows ${capUi.seg.join("/")}, no source URL field, no tag chips`);
    await page.type("Captured from test");
    await audit(page, "09-desktop-capture");
    await clickSel(page, '#capture [data-act="save"]');
    const cap = await until(async () => (await get("/api/index")).notes.some((n: any) => n.path === "Inbox/Captured from test.md"));
    check(cap, "Quick Capture writes a note to Inbox (POST /api/capture)");

    // Lints popover
    await open(page, "/inbox", "#ilist .r5");
    await clickSel(page, "#lintb", 300);
    const lints = await page.evaluate(() => ({ on: document.querySelector("#lints")!.classList.contains("on"), n: document.querySelectorAll("#lints .lint").length, head: (document.querySelector("#lints .pop-h") as HTMLElement).innerText }));
    const lintsNow = (await get("/api/lints")).items.length;
    check(lints.on && lints.n === lintsNow && lints.head.startsWith("Lints"), `Lints popover lists ${lints.n} items from the API`);
    await audit(page, "10-desktop-lints");
    await page.keyPress("Escape");

    // Mod action
    await clickSel(page, ".foot [data-mod=stamp]");
    const ran = await until(async () => existsSync(join(vault, "mod-runs.log")));
    const t = await waitFor(page, `document.querySelector("#toast.on")?.textContent?.includes("Sync · done")`);
    check(ran && t, "mod button runs POST /api/mods/stamp/run");

    // Live reload over /api/ws
    put("Inbox/Live note.md", fm(["live"]) + "# Live note\n\nArrived from disk.\n");
    const live = await waitFor(page, `[...document.querySelectorAll("#ilist .r5 .it")].some(e => e.textContent === "Live note")`, 6000);
    check(live, "live reload: a new file on disk appears without a page reload (/api/ws)");
  } finally {
    await close();
  }
}

/* ---------- mobile ---------- */
async function mobile() {
  const { page, close } = await launch({ width: 393, height: 852 }, 3, true);
  try {
    await open(page, "/inbox", "#mcards .c5");
    const m = await page.evaluate(() => ({
      sbVis: getComputedStyle(document.querySelector(".sb")!).visibility, tabs: [...document.querySelectorAll(".tabbar a")].map((a) => (a as HTMLElement).innerText.trim()),
      cards: document.querySelectorAll("#mcards .c5").length, dots: document.querySelectorAll("#mcards .dot").length,
      acts: document.querySelectorAll("#mcards .acts5").length, badge: !!document.querySelector(".top .lbadge"),
      mnav: !!document.querySelector(".top [data-act=mnav]"),
      iqFs: parseFloat(getComputedStyle(document.querySelector("#iq")!).fontSize),
    }));
    check(m.sbVis === "hidden" && m.mnav && m.tabs.join() === "Inbox,TODO,Reports,Search" && m.badge, `mobile: drawer hidden by default with menu button, 4-tab bar (${m.tabs.join(", ")}), lint badge`);
    check(m.dots === 0 && m.cards >= inboxCount && m.acts === 0, `mobile Inbox: ${m.cards} cards, 0 dots, 0 inline action bars`);
    check(m.iqFs >= 16, `mobile filter input font-size ${m.iqFs}px (>= 16px prevents iOS zoom)`);
    await audit(page, "11-mobile-inbox");

    // Mobile drawer opens and reaches pinned notes
    await clickSel(page, ".top [data-act=mnav]", 300);
    const dr = await page.evaluate((lp: string) => {
      const scratch = document.querySelector('#nav [data-nav-pin="SCRATCH.md"]') as HTMLElement | null;
      const longEl = document.querySelector(`#nav [data-nav-pin="${lp}"]`) as HTMLElement | null;
      const hr = document.querySelector(".sb .hr") as HTMLElement | null;
      const lbl = longEl?.querySelector(".lbl") as HTMLElement | null;
      const sRect = scratch?.getBoundingClientRect();
      const lRect = longEl?.getBoundingClientRect();
      const hRect = hr?.getBoundingClientRect();
      const lblRect = lbl?.getBoundingClientRect();
      const lh = lbl ? parseFloat(getComputedStyle(lbl).lineHeight) : 0;
      return {
        open: document.querySelector("#app")!.classList.contains("m-sb"),
        pins: [...document.querySelectorAll("#nav [data-nav-pin]")].map((a) => (a as HTMLElement).innerText.trim()),
        noOverlap: !!(sRect && lRect && hRect && lblRect && lRect.top >= sRect.bottom - 0.5 && hRect.top >= lRect.bottom - 0.5 && lblRect.bottom <= lRect.bottom + 0.5),
        clampedTwoLines: !!(lbl && lblRect && lh > 0 && lblRect.height <= lh * 2 + 2 && lbl.scrollHeight > lbl.clientHeight + 1),
      };
    }, longPinPath);
    check(dr.open && dr.pins.length === 3 && dr.pins[0] === "Prompts" && dr.pins[1] === "Scratch" && dr.noOverlap && dr.clampedTwoLines, `mobile drawer opens with pinned notes wrapped cleanly at 2 lines (pins=${dr.pins.length}, noOverlap=${dr.noOverlap}, clamped=${dr.clampedTwoLines})`);
    await audit(page, "11a-mobile-drawer");
    await clickSel(page, '#nav [data-nav-pin="PROMPTS.md"]', 350);
    const pinOpen = await waitFor(page, `location.pathname === "/note/PROMPTS.md" && !document.querySelector("#app")?.classList.contains("m-sb")`);
    const tabOn = await page.evaluate(() => [...document.querySelectorAll(".tabbar a.on")].map((a) => (a as HTMLElement).innerText.trim()));
    check(pinOpen && tabOn.length === 0, "mobile drawer opens pinned note, closes drawer, and does not falsely highlight Inbox");
    await clickSel(page, ".top [data-act=more]", 350);
    const pinSheetTodo = await page.evaluate(() => !!document.querySelector('#sheet [data-sheet="todo"]'));
    check(!pinSheetTodo, "pinned note mobile action sheet hides Add to TODO");
    await clickSel(page, "#sheet .cancel", 250);
    await open(page, "/inbox", "#mcards .c5");

    // Tap an inbox card: immediately opens the full-width note view with top-bar triage buttons
    await clickSel(page, '#mcards .c5[data-pick="Inbox/Weekly planning.md"]', 350);
    const opened = await waitFor(page, `location.pathname.startsWith("/note/Inbox/") && !!document.querySelector(".doc .md")`);
    const topTri = await page.evaluate(() => ({
      todo: !!document.querySelector(".top [data-tri=todo]"),
      file: !!document.querySelector(".top [data-tri=file]"),
      fab: getComputedStyle(document.querySelector(".fab")!).display,
      vw: document.querySelector("#view")!.scrollWidth,
      iw: window.innerWidth,
    }));
    check(opened && topTri.todo && topTri.file && topTri.fab === "none" && topTri.vw <= topTri.iw, `mobile Inbox tap immediately opens note with top-bar TODO/File, no FAB, full-width (${topTri.vw}/${topTri.iw}px)`);
    await audit(page, "11b-mobile-inbox-note");

    // Top-bar File opens mobile folder sheet
    await clickSel(page, ".top [data-tri=file]", 400);
    const fsheet = await page.evaluate(() => ({ on: document.querySelector("#sheet")!.classList.contains("on"), folders: document.querySelectorAll("#sheet [data-sfolder]").length }));
    check(fsheet.on && fsheet.folders >= 2, `mobile File opens folder sheet with ${fsheet.folders} folders`);
    await clickSel(page, "#sheet .cancel", 300);

    // Tap note body to edit: 16px textarea + top-bar Done button
    await clickSel(page, '.doc .md .blk[data-b="1"] p', 300);
    const med = await page.evaluate(() => ({
      editing: !!document.querySelector(".doc .md.editing textarea"),
      fs: parseFloat(getComputedStyle(document.querySelector(".doc .md.editing textarea")!).fontSize),
      doneVisible: getComputedStyle(document.querySelector(".top [data-act=doneedit]")!).display !== "none",
    }));
    check(med.editing && med.fs >= 16 && med.doneVisible, `mobile edit: textarea ${med.fs}px (>=16px) and top-bar Done visible`);
    await clickSel(page, ".top [data-act=doneedit]", 300);
    const closedEd = await page.evaluate(() => !document.querySelector(".doc .md.editing"));
    check(closedEd, "mobile Done commits and exits edit mode");

    await open(page, "/inbox", "#mcards .c5");
    await clickSel(page, "#iq");
    await page.type("zephyrine"); await page.waitForTimeout(150);
    const n1 = await page.evaluate(() => document.querySelectorAll("#mcards .c5").length);
    check(n1 === 1, `mobile filter: ${m.cards} → ${n1}`);

    await open(page, "/base/IDEAS.base", "table tbody tr");
    const mbase = await page.evaluate(() => ({ vw: document.querySelector("#view")!.scrollWidth, iw: window.innerWidth, bqFs: parseFloat(getComputedStyle(document.querySelector("#bq")!).fontSize) }));
    check(mbase.vw <= mbase.iw && mbase.bqFs >= 16, `mobile Base: full-width (${mbase.vw}/${mbase.iw}px), filter ${mbase.bqFs}px`);
    await audit(page, "11c-mobile-base");

    await open(page, "/todo", ".mcards .card");
    const k = await page.evaluate(() => ({ lanes: document.querySelectorAll(".lanes button").length, mod: (document.querySelector(".top [data-mod=stamp]") as HTMLElement)?.innerText.trim(), chk: document.querySelectorAll(".mcards .chk").length }));
    check(k.lanes === 4 && k.mod === "Sync" && k.chk === 0, `mobile TODO: ${k.lanes} lane pills, header mod "${k.mod}", 0 checkboxes`);
    await audit(page, "12-mobile-kanban");
    const before = readFileSync(join(vault, "mod-runs.log"), "utf8").split("\n").filter(Boolean).length;
    await clickSel(page, ".top [data-mod=stamp]");
    const ran = await until(async () => readFileSync(join(vault, "mod-runs.log"), "utf8").split("\n").filter(Boolean).length === before + 1);
    check(ran, "mobile header mod runs");
    await page.waitForTimeout(300);
    await clickSel(page, ".fab", 300);
    await page.type("Mobile task");
    await page.keyPress("Enter");
    const added = await until(async () => (await get("/api/board")).lanes[0].cards.some((c: any) => c.title === "Mobile task"));
    const mobileOpened = await waitFor(page, `location.pathname.endsWith("/Inbox/Mobile%20task.md") && !!document.querySelector(".doc .md.editing textarea")`);
    const mobileEd = await page.evaluate(() => {
      const ta = document.querySelector<HTMLTextAreaElement>(".doc .md.editing textarea");
      return {
        focused: !!ta && document.activeElement === ta,
        val: ta?.value ?? "",
        caret: ta?.selectionStart ?? -1,
        doneVisible: getComputedStyle(document.querySelector(".top [data-act=doneedit]")!).display !== "none",
      };
    });
    check(added && mobileOpened && mobileEd.focused && mobileEd.val === "# Mobile task\n\n" && mobileEd.caret === mobileEd.val.length && mobileEd.doneVisible, `mobile + adds card and opens focused editor (${JSON.stringify(mobileEd)})`);
    await page.keyPress("Escape");
    const mobileReadBlks = await waitFor(page, `document.querySelectorAll(".doc .md .blk").length === 1 && !document.querySelector(".doc .md.editing")`);
    check(mobileReadBlks, "mobile Escape without edits returns cleanly to 1-block reading view");

    await open(page, "/note/" + enc("Reference/Glossary.md"), ".doc .md");
    await clickSel(page, ".top [data-act=more]", 450);
    const sheet = await page.evaluate(() => ({ on: document.querySelector("#sheet")!.classList.contains("on"), n: document.querySelectorAll("#sheet .sact").length }));
    check(sheet.on && sheet.n === 4, `mobile action sheet opens with ${sheet.n} actions`);
    await audit(page, "13-mobile-editor-sheet");

    await open(page, "/reports", ".ritem");
    await audit(page, "14-mobile-reports");
    await clickSel(page, ".ritem", 1000);
    const prev = await page.evaluate(() => !!document.querySelector(".rframe"));
    check(prev, "mobile report opens the preview");
    await audit(page, "15-mobile-report-preview");

    const man = await (await fetch(base + "/manifest.json")).json() as any;
    const font = await fetch(base + "/Inter.woff2");
    check(man.display === "standalone" && man.icons.length >= 3 && font.headers.get("content-type") === "font/woff2", "manifest.json and Inter.woff2 are served");
  } finally {
    await close();
  }
}

try {
  await desktop();
  await mobile();
} catch (e) {
  problems.push(`run failed at ${current}: ${(e as Error).stack ?? e}`);
} finally {
  server.kill();
  await server.exited;
  rmSync(tmp, { recursive: true, force: true });
}

for (const p of passed) console.log(`pass ${p}`);
if (problems.length) {
  console.error(`\n${problems.length} problem(s):\n` + problems.join("\n"));
  process.exit(1);
}
console.log(`\n${passed.length} checks pass. 0 console errors. 0 horizontal overflow. Screenshots in ${shots}.`);
process.exit(0);
