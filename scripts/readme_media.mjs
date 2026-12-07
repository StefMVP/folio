#!/usr/bin/env node
// Generate reproducible README screenshots, hero source images, and demo.webp from public sample data.
// Usage: node scripts/readme_media.mjs [--port 7799]
import { createRequire } from "node:module";
import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, "..");
const OUT = join(ROOT, "docs", "readme");
const PORT = Number(process.argv.includes("--port") ? process.argv[process.argv.indexOf("--port") + 1] : 7799);
const BASE = `http://127.0.0.1:${PORT}`;

function findPlaywright() {
  const req = createRequire(import.meta.url);
  const cands = [];
  if (process.env.PLAYWRIGHT_CORE) cands.push(process.env.PLAYWRIGHT_CORE);
  if (process.env.PLAYWRIGHT_MODULE) cands.push(process.env.PLAYWRIGHT_MODULE);
  try {
    const npmRoot = execFileSync("npm", ["root", "-g"], { encoding: "utf8" }).trim();
    cands.push(
      join(npmRoot, "@playwright/cli/node_modules/playwright"),
      join(npmRoot, "@playwright/cli/node_modules/playwright-core"),
      join(npmRoot, "playwright"),
      join(npmRoot, "playwright-core"),
    );
  } catch {
    // npm not available
  }
  cands.push(
    join(ROOT, "web/node_modules/playwright"),
    join(ROOT, "web/node_modules/playwright-core"),
    "playwright",
    "playwright-core",
  );
  for (const c of cands) {
    try {
      return req(c);
    } catch {
      // try next
    }
  }
  throw new Error("Playwright not found. Set PLAYWRIGHT_CORE or install playwright globally.");
}

function findFolioBinary() {
  const target = process.env.CARGO_TARGET_DIR || join(ROOT, "target");
  for (const profile of ["release", "debug"]) {
    const bin = join(target, profile, "folio");
    if (existsSync(bin)) return bin;
  }
  return "folio";
}

function createSampleVault(rootDir) {
  const vault = join(rootDir, "vault");
  const reportsDir = join(rootDir, "reports");
  const now = Math.floor(Date.now() / 1000);
  const day = 86400;

  function put(rel, body, mtime = now - 600) {
    const p = join(vault, rel);
    mkdirSync(dirname(p), { recursive: true });
    writeFileSync(p, body);
    utimesSync(p, mtime, mtime);
  }

  const fm = (tags, extra = "") =>
    `---\n${tags.length ? "tags:\n" + tags.map((t) => `  - ${t}\n`).join("") : ""}${extra}---\n\n`;

  put(
    "Inbox/SQLite WAL checkpoint tuning.md",
    fm(["database", "performance"], "source_url: https://sqlite.org/wal.html\n") +
      `# SQLite WAL checkpoint tuning\n\n` +
      `Switching from passive to **truncated checkpoints** kept p99 write latency under 2.4 ms during burst imports. Compare with [[Storage Engine Notes]].\n\n` +
      `- Set \`wal_autocheckpoint = 1000\` for steady write workloads\n` +
      `- Measure page cache hit ratio before raising \`mmap_size\`\n` +
      `- Add a nightly vacuum check in [[Operations Checklist]]\n\n` +
      `\`\`\`sql\nPRAGMA journal_mode = WAL;\nPRAGMA synchronous = NORMAL;\nPRAGMA busy_timeout = 5000;\n\`\`\`\n`,
    now - 420,
  );
  put(
    "Inbox/Zero-copy log parser notes.md",
    fm(["rust", "parsers"], "source_url: https://doc.rust-lang.org/std/\n") +
      `# Zero-copy log parser notes\n\n` +
      `Borrowing slices directly from the read buffer cut allocation overhead by 4x on 200 MB trace files. Link into [[Benchmarks]].\n`,
    now - 1800,
  );
  put(
    "Inbox/Weekly release checklist.md",
    fm(["release"]) +
      `# Weekly release checklist\n\n` +
      `- [x] Verify API ETag revalidation and brotli compression\n` +
      `- [x] Confirm offline PWA manifest and icons\n` +
      `- [ ] Publish changelog for v0.4\n`,
    now - 5400,
  );
  put(
    "Inbox/Field notes on local-first sync.md",
    fm(["architecture"], "source_url: https://inkandswitch.com/local-first/\n") +
      `# Field notes on local-first sync\n\n` +
      `Plain files on disk stay legible to git, ripgrep, and coding agents without an opaque database layer.\n`,
    now - day - 3600,
  );
  put(
    "Inbox/Tailscale Serve ACL review.md",
    fm(["networking"]) +
      `# Tailscale Serve ACL review\n\n` +
      `Restrict mobile access by Tailscale login and device name allowlist.\n`,
    now - 3 * day,
  );

  put(
    "Projects/Storage Engine Notes.md",
    fm(["database"]) + "# Storage Engine Notes\n\nBenchmarks for WAL checkpoints, fsync batching, and mmap sizes.\n",
    now - 4 * day,
  );
  put(
    "Projects/Benchmarks.md",
    fm(["rust", "performance"]) + "# Benchmarks\n\nBaseline latency and throughput numbers for the indexer.\n",
    now - 5 * day,
  );
  put(
    "Reference/Operations Checklist.md",
    fm(["ops"]) + "# Operations Checklist\n\nRoutine maintenance checks for local services.\n",
    now - 6 * day,
  );
  put(
    "PROMPTS.md",
    "# PROMPTS\n\nReusable review and synthesis prompts.\n",
    now - 7 * day,
  );
  put(
    "SCRATCH.md",
    "# SCRATCH\n\nTemporary notes and command snippets.\n",
    now - 8 * day,
  );

  put(
    "Ideas/Trigram full-text index.md",
    fm(["search"], "type: idea\nstatus: active\ndescription: Sub-millisecond substring search across 10k Markdown files\nupdated: 2026-04-06\n") +
      "# Trigram full-text index\n\nBuild an in-memory trigram map on startup.\n",
    now - 2 * day,
  );
  put(
    "Ideas/Keyboard-first inbox triage.md",
    fm(["ux"], "type: idea\nstatus: active\ndescription: Single-keystroke filing, board promotion, and undo toast\nupdated: 2026-04-04\n") +
      "# Keyboard-first inbox triage\n",
    now - 3 * day,
  );
  put(
    "Ideas/Offline mobile capture queue.md",
    fm(["mobile"], "type: idea\nstatus: unreviewed\ndescription: Queue captures in IndexedDB when signal drops on transit\nupdated: 2026-04-02\n") +
      "# Offline mobile capture queue\n",
    now - 4 * day,
  );
  put(
    "Ideas/BibTeX citation importer.md",
    fm(["reading"], "type: idea\nstatus: unreviewed\ndescription: Parse DOI links into structured reference notes\nupdated: 2026-03-29\n") +
      "# BibTeX citation importer\n",
    now - 6 * day,
  );
  put(
    "Ideas/Graph neighborhood panel.md",
    fm(["ui"], "type: idea\nstatus: deferred\ndescription: Show two-hop backlinks without cluttering the document canvas\nupdated: 2026-03-21\n") +
      "# Graph neighborhood panel\n",
    now - 10 * day,
  );

  put(
    "IDEAS.base",
    `filters:\n  and:\n    - file.inFolder("Ideas")\nproperties:\n  file.name:\n    displayName: Idea\n  description:\n    displayName: Description\nviews:\n  - type: table\n    name: Ideas\n    order: [file.name, status, description, updated]\n  - type: table\n    name: Unreviewed\n    filters:\n      and:\n        - status == "unreviewed"\n    order: [file.name, status, description, updated]\n`,
    now - day,
  );

  put(
    "TODO.md",
    `---\nkanban-plugin: board\n---\n\n` +
      `## Backlog\n\n` +
      `- [ ] Benchmark WAL checkpoints #database\n` +
      `- [ ] Add CSV export to base views #ui\n` +
      `- [ ] Document Tailscale Serve systemd unit #ops\n\n` +
      `## TODO\n\n` +
      `- [ ] [[Projects/Benchmarks|Ship zero-copy parser v2]] #rust 📅 2026-04-12\n` +
      `- [ ] Verify mobile swipe lane gestures #mobile\n\n` +
      `## Done\n\n` +
      `- [x] Decode HTML entities in report titles #fix\n` +
      `- [x] Add 3-way diff3 merge on concurrent note edits #core\n\n` +
      `## File to note\n\n` +
      `- [ ] [[Inbox/Field notes on local-first sync|Summarize local-first sync tradeoffs]]\n`,
    now - 300,
  );

  mkdirSync(join(reportsDir, "latency-audit"), { recursive: true });
  writeFileSync(
    join(reportsDir, "latency-audit/report.html"),
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Vault Indexer &amp; Sync Latency — Benchmark Report</title><style>
      *{box-sizing:border-box}body{margin:0;background:#fff;color:#16181d;font:14px/1.5 ui-sans-serif,system-ui,sans-serif;font-variant-numeric:tabular-nums}
      .bar{display:flex;align-items:center;gap:12px;padding:12px 24px;border-bottom:1px solid #e3e5e9;white-space:nowrap}
      .bar h1{margin:0;font-size:16px;font-weight:600}.bar time{color:#5b616e;font-size:12.5px}.bar .v{margin-left:auto;color:#1f7a4d;font-weight:600;font-size:12.5px}
      .wrap{max-width:960px;margin:0 auto;padding:24px 28px}
      .strip{display:flex;gap:24px;padding:12px 0;border-bottom:1px solid #e3e5e9;margin-bottom:20px;flex-wrap:wrap}
      .strip span{color:#5b616e;font-size:13px}.strip b{color:#16181d;margin-left:5px}
      .card{border:1px solid #e3e5e9;border-radius:8px;padding:16px 20px;background:#fafafb;margin-bottom:18px}
      .card h2{margin:0 0 12px;font-size:14px;font-weight:600}
      .row{display:grid;grid-template-columns:150px 1fr 72px;align-items:center;gap:12px;margin:8px 0;font-size:13px}
      .track{height:10px;background:#e8eaee;border-radius:999px;overflow:hidden}.fill{height:100%;background:#2563eb;border-radius:999px}
      table{width:100%;border-collapse:collapse;font-size:13px}th,td{text-align:left;padding:8px 10px;border-bottom:1px solid #e3e5e9}th{color:#5b616e;font-weight:500}
    </style></head><body>
      <header class="bar"><h1>Vault Indexer &amp; Sync — Latency Audit</h1><time>12m ago</time><span class="v">All load budgets pass</span></header>
      <main class="wrap">
        <div class="strip"><span>Notes indexed<b>1,240</b></span><span>Cold index<b>38 ms</b></span><span>Warm reload<b>48 ms</b></span><span>API payload<b>18.2 KB br</b></span></div>
        <div class="card"><h2>Request waterfall (cold desktop /inbox)</h2>
          <div class="row"><span>HTML shell</span><div class="track"><div class="fill" style="width:12%"></div></div><b>2 ms</b></div>
          <div class="row"><span>CSS + JS bundle</span><div class="track"><div class="fill" style="width:28%"></div></div><b>9 ms</b></div>
          <div class="row"><span>/api/index?view=list</span><div class="track"><div class="fill" style="width:44%"></div></div><b>19 ms</b></div>
          <div class="row"><span>First content paint</span><div class="track"><div class="fill" style="width:74%"></div></div><b>74 ms</b></div>
        </div>
        <table><thead><tr><th>Endpoint</th><th>Response</th><th>Encoding</th><th>Revalidation</th></tr></thead><tbody>
          <tr><td>GET /api/index?view=list</td><td>58.4 KB</td><td>brotli</td><td>ETag 304</td></tr>
          <tr><td>POST /api/read (batch 12)</td><td>11.9 KB</td><td>brotli</td><td>sha256 match</td></tr>
          <tr><td>GET /api/reports</td><td>16.8 KB</td><td>brotli</td><td>ETag 304</td></tr>
        </tbody></table>
      </main></body></html>`,
  );
  mkdirSync(join(reportsDir, "storage-review"), { recursive: true });
  writeFileSync(
    join(reportsDir, "storage-review/report.html"),
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Storage Engine — WAL &amp; Fsync Tradeoffs</title></head><body><h1>Storage Engine</h1></body></html>`,
  );
  mkdirSync(join(reportsDir, "pwa-audit"), { recursive: true });
  writeFileSync(
    join(reportsDir, "pwa-audit/report.html"),
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Mobile PWA — Tap Targets &amp; Contrast Audit</title></head><body><h1>Mobile PWA Audit</h1></body></html>`,
  );

  const cfgPath = join(rootDir, "config.toml");
  writeFileSync(
    cfgPath,
    `vault = ${JSON.stringify(vault)}\n` +
      `host = "127.0.0.1"\n` +
      `port = ${PORT}\n` +
      `pinned_paths = ["PROMPTS.md", "SCRATCH.md"]\n` +
      `capture_default = "Backlog"\n\n` +
      `[[views]]\n` +
      `id = "reports"\n` +
      `label = "Reports"\n` +
      `kind = "html-reports"\n` +
      `roots = [${JSON.stringify(reportsDir)}]\n`,
  );
  return { vault, reportsDir, cfgPath };
}

async function waitHealth(url, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const r = await fetch(`${url}/api/health`);
      if (r.ok) return;
    } catch {
      // retry
    }
    await new Promise((res) => setTimeout(res, 150));
  }
  throw new Error(`folio server at ${url} did not start within ${timeoutMs}ms`);
}


const tmpDir = mkdtempSync(join(tmpdir(), "folio-readme-media-"));
const { cfgPath, vault } = createSampleVault(tmpDir);
mkdirSync(OUT, { recursive: true });

const bin = findFolioBinary();
const server = spawn(bin, ["--config", cfgPath, "serve", "--vault", vault, "--port", String(PORT)], {
  stdio: "ignore",
  env: { ...process.env, RUST_LOG: "warn", FOLIO_CONFIG: cfgPath },
});

const { chromium } = findPlaywright();
let browser;
try {
  await waitHealth(BASE);
  const execPath = existsSync("/usr/bin/chromium") ? "/usr/bin/chromium" : undefined;
  browser = await chromium.launch({ headless: true, ...(execPath ? { executablePath: execPath } : {}) });

  const ctx = await browser.newContext({ viewport: { width: 1220, height: 740 }, deviceScaleFactor: 1, colorScheme: "light" });
  const page = await ctx.newPage();

  // 1. README figures: one tight 2x crop per view (CSS px clip), readable in a two-column table.
  const figCtx = await browser.newContext({ viewport: { width: 1220, height: 740 }, deviceScaleFactor: 2, colorScheme: "light" });
  const figPage = await figCtx.newPage();
  const figures = [
    // [slug, path, ready selector, viewport width, clip in CSS px]
    ["inbox", "/inbox", ".pane .doc h1", 1220, { x: 568, y: 0, width: 652, height: 350 }],
    ["kanban", "/todo", ".board .card", 1220, { x: 232, y: 0, width: 734, height: 396 }],
    ["base", "/base/IDEAS.base", "table tbody tr", 1020, { x: 232, y: 48, width: 744, height: 330 }],
    ["reports", "/reports", ".rframe", 1220, { x: 497, y: 48, width: 723, height: 372 }],
  ];
  const figRaws = [];
  for (const [slug, path, sel, vw, clip] of figures) {
    await figPage.setViewportSize({ width: vw, height: 740 });
    await figPage.goto(`${BASE}${path}`, { waitUntil: "networkidle" });
    await figPage.waitForSelector(sel);
    await figPage.evaluate(() => document.fonts.ready);
    await figPage.waitForTimeout(450);
    const raw = join(tmpDir, `fig-${slug}.png`);
    await figPage.screenshot({ path: raw, clip });
    figRaws.push([slug, raw]);
  }
  await figCtx.close();

  // 2. Mobile TODO board for the hero banner (docs/readme/hero/hero.html).
  const heroMobCtx = await browser.newContext({ viewport: { width: 390, height: 760 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, colorScheme: "light" });
  const heroMobPage = await heroMobCtx.newPage();
  await heroMobPage.goto(`${BASE}/todo`, { waitUntil: "networkidle" });
  await heroMobPage.waitForSelector(".mcards .card");
  await heroMobPage.evaluate(() => document.fonts.ready);
  await heroMobPage.waitForTimeout(250);
  const heroMobTodoRaw = join(tmpDir, "hero-mobile-todo.png");
  await heroMobPage.screenshot({ path: heroMobTodoRaw });
  await heroMobCtx.close();

  // 3. Capture walkthrough keyframes -> animated WebP (< 1.5 MB)
  const demoDir = join(tmpDir, "frames");
  mkdirSync(demoDir, { recursive: true });
  let idx = 0;
  const grab = async (count) => {
    const p = join(demoDir, `f_${String(idx).padStart(3, "0")}.png`);
    await page.screenshot({ path: p });
    for (let k = 1; k < count; k++) {
      cpSync(p, join(demoDir, `f_${String(idx + k).padStart(3, "0")}.png`));
    }
    idx += count;
  };

  await page.goto(`${BASE}/inbox`, { waitUntil: "networkidle" });
  await page.waitForSelector(".pane .doc h1");
  await page.waitForTimeout(200);
  await grab(6);

  await page.locator('[data-pick="Inbox/Weekly release checklist.md"]').click();
  await page.waitForTimeout(250);
  await grab(5);

  await page.goto(`${BASE}/todo`, { waitUntil: "networkidle" });
  await page.waitForSelector(".board .card");
  await page.waitForTimeout(200);
  await grab(6);

  await page.goto(`${BASE}/base/IDEAS.base`, { waitUntil: "networkidle" });
  await page.waitForSelector("table tbody tr");
  await page.waitForTimeout(200);
  await grab(5);

  await page.goto(`${BASE}/reports`, { waitUntil: "networkidle" });
  await page.waitForSelector(".rframe");
  await page.waitForTimeout(400);
  await grab(6);

  await page.locator(".sbtop .search").click();
  await page.waitForTimeout(150);
  await page.keyboard.type("storage");
  await page.waitForTimeout(200);
  await grab(6);
  await ctx.close();

  execFileSync(
    "ffmpeg",
    [
      "-y",
      "-framerate",
      "4",
      "-i",
      join(demoDir, "f_%03d.png"),
      "-vf",
      "scale=1040:-2",
      "-c:v",
      "libwebp_anim",
      "-quality",
      "80",
      "-loop",
      "0",
      join(OUT, "demo.webp"),
    ],
    { stdio: "ignore" },
  );

  // 4. README figures. The web UI has one light theme, so there is one image per view.
  for (const [slug, rawP] of figRaws) {
    execFileSync("magick", [rawP, "-quality", "90", join(OUT, `${slug}.webp`)]);
  }
  // Hero source images. Render the hero with `cd docs/readme/hero && design media media.toml`.
  const HERO = join(OUT, "hero");
  execFileSync("magick", [heroMobTodoRaw, "-quality", "85", join(HERO, "phone-todo.webp")]);

  console.log("Generated README media in docs/readme/");
} finally {
  if (browser) await browser.close();
  server.kill("SIGTERM");
  rmSync(tmpDir, { recursive: true, force: true });
}
