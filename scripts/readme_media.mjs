#!/usr/bin/env node
// Generate reproducible README screenshots, light/dark banners, and demo.webp from public sample data.
// Usage: node scripts/readme_media.mjs [--port 7799]
import { createRequire } from "node:module";
import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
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
  const rel = join(ROOT, "target/release/folio");
  if (existsSync(rel)) return rel;
  const dbg = join(ROOT, "target/debug/folio");
  if (existsSync(dbg)) return dbg;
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
      `- [ ] [[Projects/Storage Engine Notes|Benchmark WAL checkpoints under burst load]] #database\n` +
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

function toDataUri(filePath) {
  return `data:image/png;base64,${readFileSync(filePath).toString("base64")}`;
}

async function frameShot(browser, rawPath, outPath, theme, urlLabel) {
  const dark = theme === "dark";
  const bg = dark ? "#0d1117" : "#f3f4f6";
  const chromeBg = dark ? "#161b22" : "#ffffff";
  const barBg = dark ? "#1c2128" : "#f8f9fa";
  const border = dark ? "#30363d" : "#e2e5ea";
  const urlColor = dark ? "#9ca3af" : "#5c6473";
  const pillBg = dark ? "#0d1117" : "#ffffff";
  const shadow = dark ? "0 20px 56px rgba(0,0,0,0.58)" : "0 16px 42px rgba(17,19,24,0.10)";

  const html = `<!doctype html><html><body style="margin:0;background:${bg};padding:22px;font-family:-apple-system,BlinkMacSystemFont,Inter,sans-serif;">
    <div style="border-radius:12px;overflow:hidden;border:1px solid ${border};background:${chromeBg};box-shadow:${shadow};">
      <div style="height:34px;background:${barBg};border-bottom:1px solid ${border};display:flex;align-items:center;padding:0 12px;gap:7px;">
        <span style="width:9px;height:9px;border-radius:50%;background:#ef4444;opacity:0.75;"></span>
        <span style="width:9px;height:9px;border-radius:50%;background:#f59e0b;opacity:0.75;"></span>
        <span style="width:9px;height:9px;border-radius:50%;background:#22c55e;opacity:0.75;"></span>
        <span style="margin-left:10px;background:${pillBg};border:1px solid ${border};border-radius:6px;padding:2px 11px;font-size:11px;color:${urlColor};font-family:ui-monospace,SFMono-Regular,Menlo,monospace;">${urlLabel}</span>
      </div>
      <img src="${toDataUri(rawPath)}" style="display:block;width:100%;height:auto;"/>
    </div>
  </body></html>`;

  const ctx = await browser.newContext({ viewport: { width: 1080, height: 700 }, deviceScaleFactor: 1.5 });
  const page = await ctx.newPage();
  await page.setContent(html, { waitUntil: "load" });
  const h = await page.evaluate(() => document.body.scrollHeight);
  await page.setViewportSize({ width: 1080, height: h });
  await page.screenshot({ path: outPath });
  await ctx.close();
}

async function renderBanner(browser, desktopBgRaw, mobileRaw, outPath, theme) {
  const dark = theme === "dark";
  const bg = dark
    ? "radial-gradient(circle at 74% 28%, #1c2436 0%, #10141c 56%, #0b0e14 100%)"
    : "radial-gradient(circle at 74% 24%, #edf1f8 0%, #f5f5f3 54%, #ebebe8 100%)";
  const ink = dark ? "#f3f4f6" : "#111318";
  const sub = dark ? "#9ca3af" : "#4b5260";
  const accent = dark ? "#60a5fa" : "#2563eb";
  const rule = dark ? "rgba(255,255,255,0.08)" : "rgba(17,19,24,0.07)";
  const bgWinBorder = dark ? "rgba(255,255,255,0.12)" : "rgba(17,19,24,0.10)";
  const bgWinShadow = dark
    ? "0 24px 60px rgba(0,0,0,0.55)"
    : "0 20px 50px rgba(17,19,24,0.11)";
  const phoneRim = dark ? "#3f4451" : "#262932";
  const phoneBody = "#12141a";
  const phoneShadow = dark
    ? "0 36px 80px rgba(0,0,0,0.78), 0 12px 28px rgba(0,0,0,0.55)"
    : "0 34px 74px rgba(17,19,24,0.28), 0 10px 24px rgba(17,19,24,0.14)";

  const html = `<!doctype html><html><body style="margin:0;width:1280px;height:560px;background:${bg};overflow:hidden;font-family:-apple-system,BlinkMacSystemFont,Inter,system-ui,sans-serif;border-radius:18px;position:relative;">
    <!-- Subtle architectural drafting lines -->
    <svg width="1280" height="560" viewBox="0 0 1280 560" style="position:absolute;inset:0;pointer-events:none;">
      <line x1="0" y1="484" x2="1280" y2="484" stroke="${rule}" stroke-width="1"/>
      <line x1="468" y1="0" x2="468" y2="560" stroke="${rule}" stroke-width="1"/>
    </svg>

    <div style="position:relative;z-index:2;display:flex;align-items:center;height:100%;padding:0 0 0 54px;gap:34px;">
      <!-- Left editorial copy -->
      <div style="width:404px;flex:none;">
        <div style="display:flex;align-items:center;gap:12px;margin-bottom:28px;">
          <svg width="32" height="32" viewBox="0 0 512 512" style="border-radius:8px;box-shadow:0 4px 12px rgba(0,0,0,0.18);">
            <rect width="512" height="512" rx="112" fill="${dark ? "#f3f4f6" : "#111318"}"/>
            <path d="M168 120h120l72 72v200H168z" fill="${dark ? "#111318" : "#ffffff"}"/>
            <path d="M288 120v72h72" fill="${dark ? "#4b5260" : "#D9DCE1"}"/>
            <path d="M208 268h112M208 316h80" stroke="${dark ? "#f3f4f6" : "#111318"}" stroke-width="20" stroke-linecap="round"/>
          </svg>
          <span style="font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:19px;font-weight:700;color:${ink};letter-spacing:-0.02em;">folio</span>
        </div>

        <div style="font-size:48px;font-weight:800;letter-spacing:-0.035em;line-height:1.06;color:${ink};margin-bottom:20px;">
          Drop-in <span style="color:${accent};">Obsidian</span><br>vault, zero Electron.
        </div>

        <div style="font-size:15.5px;line-height:1.5;color:${sub};margin-bottom:28px;">
          One Rust binary for mobile inbox triage, Kanban boards, .base tables, and agent HTTP APIs.
        </div>

        <div style="font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12.5px;color:${sub};display:flex;gap:14px;">
          <span>Obsidian-compatible</span>
          <span>·</span>
          <span>Web/PWA</span>
          <span>·</span>
          <span>diff3 merge</span>
        </div>
      </div>

      <!-- Right dimensional stage: crisp 1:1 Web UI recessed in back, Mobile PWA hero in front -->
      <div style="position:relative;flex:1;height:560px;">
        <!-- Background Desktop Web UI (cropped close at readable scale, gently recessed) -->
        <div style="position:absolute;top:52px;left:220px;width:620px;height:520px;border-radius:14px;overflow:hidden;background:#ffffff;border:1px solid ${bgWinBorder};box-shadow:${bgWinShadow};opacity:${dark ? "0.94" : "0.97"};">
          <div style="height:30px;background:#f7f8fa;border-bottom:1px solid #eaecef;display:flex;align-items:center;padding:0 16px 0 112px;gap:6px;">
            <span style="font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:11px;color:#5c6473;">127.0.0.1:7795/todo</span>
          </div>
          <img src="${toDataUri(desktopBgRaw)}" style="display:block;width:100%;height:auto;"/>
        </div>

        <!-- Foreground Mobile PWA Hero inside vector iPhone frame -->
        <div style="position:absolute;top:24px;left:36px;width:274px;height:558px;border-radius:46px;background:${phoneBody};padding:9px;box-shadow:${phoneShadow}, inset 0 0 0 1.5px ${phoneRim};">
          <!-- Side hardware buttons -->
          <div style="position:absolute;left:-2.5px;top:96px;width:2.5px;height:24px;border-radius:2px 0 0 2px;background:${phoneRim};"></div>
          <div style="position:absolute;left:-2.5px;top:134px;width:2.5px;height:42px;border-radius:2px 0 0 2px;background:${phoneRim};"></div>
          <div style="position:absolute;left:-2.5px;top:186px;width:2.5px;height:42px;border-radius:2px 0 0 2px;background:${phoneRim};"></div>
          <div style="position:absolute;right:-2.5px;top:148px;width:2.5px;height:58px;border-radius:0 2px 2px 0;background:${phoneRim};"></div>

          <!-- Inner clipped OLED screen (390x844 aspect ratio, crisp rounded display) -->
          <div style="position:relative;width:100%;height:100%;border-radius:38px;overflow:hidden;background:#ffffff;box-shadow:inset 0 0 0 1px rgba(17,19,24,0.06);">
            <!-- Top safe-area bar + Dynamic Island capsule -->
            <div style="position:relative;height:30px;background:#ffffff;display:flex;align-items:center;justify-content:center;">
              <div style="width:78px;height:20px;border-radius:999px;background:#0f1116;margin-top:4px;"></div>
            </div>
            <img src="${toDataUri(mobileRaw)}" style="display:block;width:100%;height:auto;"/>
          </div>
        </div>
      </div>
    </div>
  </body></html>`;

  const ctx = await browser.newContext({ viewport: { width: 1280, height: 560 }, deviceScaleFactor: 1.35 });
  const page = await ctx.newPage();
  await page.setContent(html, { waitUntil: "load" });
  await page.screenshot({ path: outPath });
  await ctx.close();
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

  // 1. Capture raw screens on sample data
  await page.goto(`${BASE}/inbox`, { waitUntil: "networkidle" });
  await page.waitForSelector(".pane .doc h1");
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(250);
  const inboxRaw = join(tmpDir, "inbox.png");
  await page.screenshot({ path: inboxRaw });

  await page.goto(`${BASE}/todo`, { waitUntil: "networkidle" });
  await page.waitForSelector(".board .card");
  await page.waitForTimeout(200);
  const kanbanRaw = join(tmpDir, "kanban.png");
  await page.screenshot({ path: kanbanRaw });

  await page.goto(`${BASE}/base/IDEAS.base`, { waitUntil: "networkidle" });
  await page.waitForSelector("table tbody tr");
  await page.waitForTimeout(200);
  const baseRaw = join(tmpDir, "base.png");
  await page.screenshot({ path: baseRaw });

  await page.goto(`${BASE}/reports`, { waitUntil: "networkidle" });
  await page.waitForSelector(".rframe");
  await page.waitForTimeout(450);
  const reportsRaw = join(tmpDir, "reports.png");
  await page.screenshot({ path: reportsRaw });

  // 2. Capture crisp close-up Web Kanban + Mobile Inbox captures for the layered hero banner
  const heroWebCtx = await browser.newContext({ viewport: { width: 920, height: 680 }, deviceScaleFactor: 2, colorScheme: "light" });
  const heroWebPage = await heroWebCtx.newPage();
  await heroWebPage.goto(`${BASE}/todo`, { waitUntil: "networkidle" });
  await heroWebPage.waitForSelector(".board .card");
  await heroWebPage.evaluate(() => {
    document.querySelector("#app")?.classList.add("collapsed");
    return document.fonts.ready;
  });
  await heroWebPage.waitForTimeout(250);
  const heroWebRaw = join(tmpDir, "hero-web.png");
  await heroWebPage.screenshot({ path: heroWebRaw });
  await heroWebCtx.close();

  const heroMobCtx = await browser.newContext({ viewport: { width: 390, height: 760 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, colorScheme: "light" });
  const heroMobPage = await heroMobCtx.newPage();
  await heroMobPage.goto(`${BASE}/inbox`, { waitUntil: "networkidle" });
  await heroMobPage.waitForSelector("#mcards .c5");
  await heroMobPage.evaluate(() => document.fonts.ready);
  await heroMobPage.waitForTimeout(250);
  const heroMobRaw = join(tmpDir, "hero-mobile.png");
  await heroMobPage.screenshot({ path: heroMobRaw });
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

  // 3. Render framed light + dark captures and banners
  const screens = [
    ["inbox", inboxRaw, "127.0.0.1:7795/inbox"],
    ["kanban", kanbanRaw, "127.0.0.1:7795/todo"],
    ["base", baseRaw, "127.0.0.1:7795/base/IDEAS.base"],
    ["reports", reportsRaw, "127.0.0.1:7795/reports"],
  ];
  for (const [slug, rawP, label] of screens) {
    await frameShot(browser, rawP, join(OUT, `${slug}-light.png`), "light", label);
    await frameShot(browser, rawP, join(OUT, `${slug}-dark.png`), "dark", label);
  }
  await renderBanner(browser, heroWebRaw, heroMobRaw, join(OUT, "banner-light.png"), "light");
  await renderBanner(browser, heroWebRaw, heroMobRaw, join(OUT, "banner-dark.png"), "dark");

  console.log("Generated README media in docs/readme/");
} finally {
  if (browser) await browser.close();
  server.kill("SIGTERM");
  rmSync(tmpDir, { recursive: true, force: true });
}
