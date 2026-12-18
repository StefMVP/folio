import "./style.css";
import { encodePath, esc, hl, isImg, isVid, parseDoc, renderBlock, renderEmbeds, resetTaskSeq, resolveEditBuffer, splitDocBody, toggleTask, type Ctx, type EditPlacement } from "./md";

/* ---------- types ---------- */
type Note = {
  path: string; title: string; folder: string; frontmatter: Record<string, unknown>; tags: string[];
  /** Media links only: the list index (`/index?view=list`) drops the other links. */
  outgoing_links: string[];
  excerpt: string; mtime: number; sha256: string; is_base: boolean; is_board: boolean;
};
type CardKind =
  | { kind: "note_link"; target: string; alias: string | null }
  | { kind: "plain_text" };
type CardTitleSource =
  | { state: "note_synced"; note_path: string }
  | { state: "note_drifted"; note_path: string }
  | { state: "unresolved_link" }
  | { state: "plain_text" };
type Card = {
  id: string;
  raw: string;
  title: string;
  target: string | null;
  checked: boolean;
  kind: CardKind;
  title_source: CardTitleSource;
};
type Lane = { name: string; cards: Card[] };
type Lint = { id: string; kind: string; severity: string; title: string; detail: string; path: string; fixable: boolean; action: string };
type Mod = { id: string; label: string; placement: string[] };
type ModView = { id: string; label: string; kind: string; url?: string };
type ReportKeepState = "unmarked" | "saved" | "pinned" | "pinned_and_saved";
type Report = { id: string; title: string; rel_path: string; root_label: string; mtime: number; size: number; pinned?: boolean; saved?: boolean; keep_state?: ReportKeepState };
type ReportVideo = { url: string; share_url: string; filename: string; label: string; size_bytes: number | null };
type PinnedReport = { id: string; abs_path: string; rel_path: string; pinned_at: number };
type SavedReport = { id: string; abs_path: string; rel_path: string; saved_at: number };
const REPORT_PILLS = ["All", "Pinned", "Saved", "24h"] as const;
type ReportPill = (typeof REPORT_PILLS)[number];
const isReportPill = (s: string): s is ReportPill => (REPORT_PILLS as readonly string[]).includes(s);
type BaseView = { name: string; columns: { key: string; label: string }[]; rows: Record<string, string>[] };
type Base = { path: string; views: BaseView[] };
type Cfg = { inbox_folder: string; board_path: string; attachments_folder: string; hidden_paths: string[]; pinned_paths?: string[]; capture_default?: string | null; time_format?: string; views?: ModView[] };
type View = "inbox" | "editor" | "kanban" | "base" | "reports";
type CapDest = { kind: "note" } | { kind: "todo"; lane: string };
type DocState = { content: string; sha: string; missing?: boolean };

/* ---------- helpers ---------- */
const $ = <T extends Element = HTMLElement>(s: string, r: ParentNode = document) => r.querySelector(s) as T | null;
const $$ = <T extends Element = HTMLElement>(s: string, r: ParentNode = document) => [...r.querySelectorAll(s)] as T[];
const isM = () => matchMedia("(max-width:768px)").matches;
const decodePath = (p: string) => p.split("/").map(decodeURIComponent).join("/");
const stem = (p: string) => p.split("/").pop()!.replace(/\.(md|base)$/i, "");
const unit = (s: string) => (/^[A-Z0-9 _-]+$/.test(s) ? s.charAt(0) + s.slice(1).toLowerCase() : s);

/** Startup fetches that index.html starts before this bundle loads. */
const PRE: Record<string, Promise<Response> | undefined> = (window as unknown as { __pre?: Record<string, Promise<Response>> }).__pre ?? {};
class ApiError extends Error {
  constructor(public status: number, msg: string) { super(msg); }
}
/** Concurrent GETs of one path share one request: renders that run during a load do not start copies. */
const inflight = new Map<string, Promise<unknown>>();
function api<T = any>(path: string, opts: { method?: string; body?: unknown } = {}): Promise<T> {
  if ((opts.method ?? "GET") !== "GET") return request<T>(path, opts);
  const pending = inflight.get(path);
  if (pending) return pending as Promise<T>;
  const p = request<T>(path, opts).finally(() => inflight.delete(path));
  inflight.set(path, p);
  return p;
}
async function request<T>(path: string, opts: { method?: string; body?: unknown }): Promise<T> {
  const method = opts.method ?? "GET";
  const headers: Record<string, string> = {};
  if (method !== "GET") headers["X-Folio"] = "1"; // CSRF guard on every mutating request
  if (opts.body !== undefined) headers["Content-Type"] = "application/json";
  const early = method === "GET" ? PRE[path] : undefined;
  if (early) delete PRE[path];
  // A GET that hangs (weak mobile link) must fail, so the caller can show an error and retry.
  const r = await (early ?? fetch("/api" + path, { method, headers, signal: method === "GET" ? AbortSignal.timeout(15000) : undefined, body: opts.body === undefined ? undefined : JSON.stringify(opts.body) }));
  if (!r.ok) {
    const text = await r.text();
    let msg = text;
    try { msg = JSON.parse(text).error ?? text; } catch { /* plain text */ }
    throw new ApiError(r.status, msg);
  }
  return r.json();
}
async function apiBlob(path: string): Promise<Blob> {
  const r = await fetch("/api" + path, { signal: AbortSignal.timeout(180000) });
  if (!r.ok) {
    const text = await r.text();
    throw new ApiError(r.status, text || `HTTP ${r.status}`);
  }
  return r.blob();
}

const I = {
  inbox: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 9.5 4 3.5h8l1.5 6v3h-11z"/><path d="M2.5 9.5h3l.8 1.5h3.4l.8-1.5h3"/></svg>',
  todo: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2.5" y="2.5" width="11" height="11" rx="2.5"/><path d="m5.5 8 1.8 1.8L10.8 6.3"/></svg>',
  ideas: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M8 2a4 4 0 0 0-2.4 7.2c.5.4.9 1 .9 1.6V11h3v-.2c0-.6.4-1.2.9-1.6A4 4 0 0 0 8 2zM6.5 13.5h3"/></svg>',
  reports: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2.5" y="2.5" width="11" height="11" rx="2"/><path d="M5.5 10.5v-2M8 10.5v-5M10.5 10.5v-3"/></svg>',
  prompt: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2.5" y="2.5" width="11" height="11" rx="2.5"/><path d="m5.5 6 2 2-2 2M8.5 10h2"/></svg>',
  scratch: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M10.8 2.7a1.5 1.5 0 0 1 2.1 2.1L6 11.7l-3 .8.8-3z"/><path d="M9.4 4.1 11.9 6.6"/></svg>',
  doc: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M4 2.5h5.5L12.5 5.5v8h-8.5z"/><path d="M9.5 2.5v3h3M6 8h4M6 10.5h3"/></svg>',
  search: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="7" cy="7" r="4.5"/><path d="m10.5 10.5 3 3"/></svg>',
  chev: '<svg class="chev" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5"><path d="m3 4.5 3 3 3-3"/></svg>',
  link: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M6.5 9.5l3-3M7 4.5l1-1a2.8 2.8 0 0 1 4 4l-1 1M9 11.5l-1 1a2.8 2.8 0 0 1-4-4l1-1"/></svg>',
  dots: '<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><circle cx="3.5" cy="8" r="1.2"/><circle cx="8" cy="8" r="1.2"/><circle cx="12.5" cy="8" r="1.2"/></svg>',
  plus: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6"><path d="M8 3v10M3 8h10"/></svg>',
  back: '<svg width="18" height="18" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M10 3 5 8l5 5"/></svg>',
  dl: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3 13.5h10"/></svg>',
  share: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.5v7.5M5 5.5 8 2.5l3 3"/><path d="M3.5 8.5v4.5a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1V8.5"/></svg>',
  out: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M9 3h4v4M13 3 7.5 8.5M11 9.5v3.5H3V5h3.5"/></svg>',
  pin: '<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor"><path d="M10 1.5 14.5 6l-1.6.6-2.8 2.8.3 3.1-1.1 1.1-2.6-2.6L3 14.7l-.7-.7 3.7-3.7-2.6-2.6L4.5 6.6l3.1.3 2.8-2.8z"/></svg>',
  pinOff: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><path d="M10 1.8 14.2 6l-1.5.6-2.7 2.7.3 3-1 1-2.5-2.5L3 14.5l-.6-.6 3.7-3.7-2.5-2.5 1-1 3 .3 2.7-2.7z"/></svg>',
  bookmark: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><path d="M4 2.5h8v11l-4-2.8-4 2.8z"/></svg>',
  bookmarkFill: '<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"><path d="M4 2.5h8v11l-4-2.8-4 2.8z"/></svg>',
  expand: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2" y="2.5" width="12" height="11" rx="2"/><path d="M6 2.5v11"/></svg>',
  wide: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M10 2.5h3.5V6M13.5 2.5 9.5 6.5M6 13.5H2.5V10M2.5 13.5l4-4"/></svg>',
  play: '<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M5 3.2v9.6L13 8z"/></svg>',
  up: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="m4 10 4-4 4 4"/></svg>',
  down: '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="m4 6 4 4 4-4"/></svg>',
  sTodo: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="3.5" y="3.5" width="13" height="13" rx="3"/><path d="m7 10 2 2 4-4"/></svg>',
  sLink: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M7 4H4.5v12H7M13 4h2.5v12H13"/></svg>',
  sOutline: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M4 5h12M7 10h9M7 15h9"/></svg>',
  sTrash: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M4 6h12M8 6V4h4v2M5.5 6l.8 10h7.4l.8-10"/></svg>',
};
const icon = (svg: string, px: number) => svg.replace(/width="\d+" height="\d+"/, `width="${px}" height="${px}"`);

/* ---------- state ---------- */
const store = {
  get<T>(k: string, d: T): T { try { const v = localStorage.getItem("folio." + k); return v == null ? d : JSON.parse(v); } catch { return d; } },
  set(k: string, v: unknown) { try { localStorage.setItem("folio." + k, JSON.stringify(v)); } catch { /* private mode */ } },
};
const S = {
  cfg: { inbox_folder: "Inbox", board_path: "TODO.md", attachments_folder: "attachments", hidden_paths: [], pinned_paths: [] } as Cfg,
  notes: [] as Note[], byPath: new Map<string, Note>(), bases: [] as string[],
  board: null as Lane[] | null, boardLoaded: false, reportsLoaded: false, lints: [] as Lint[], lintsAt: 0, mods: [] as Mod[], views: [] as ModView[], reports: [] as Report[],
  baseData: new Map<string, Base>(),
  docs: new Map<string, DocState>(),
  view: "inbox" as View, path: "",
  sel: null as string | null, inboxQ: "",
  lane: 0, adding: null as number | null,
  baseView: "", baseQ: "",
  reportSel: null as string | null, reportQ: "", reportPill: "All" as ReportPill, mReport: "list" as "list" | "preview", reportWide: false,
  dialog: null as string | null, sheet: false, drawer: false, outline: false,
  capDest: { kind: "note" } as CapDest,
  folders: store.get<Record<string, boolean>>("folders", {}),
  pins: new Set<string>(store.get<string[]>("pins", [])),
  saved: new Set<string>(),
  dirty: false, loaded: false,
};

/* ---------- derived ---------- */
const inboxPrefix = () => S.cfg.inbox_folder.replace(/\/+$/, "") + "/";
const hidden = (p: string) => S.cfg.hidden_paths.some((h) => p === h || p.startsWith(h.replace(/\/+$/, "") + "/"));
const inboxNotes = () => S.notes.filter((n) => n.path.startsWith(inboxPrefix()) && !n.is_base && !n.is_board);
const defaultBase = () => S.bases.find((b) => /idea/i.test(b)) ?? S.bases[0] ?? "";
const baseLabel = (p: string) => unit(stem(p));
const pinIcon = (p: string) => {
  const s = stem(p).toLowerCase();
  return s.includes("prompt") ? I.prompt : s.includes("scratch") ? I.scratch : I.doc;
};
function pinnedNotes(): Note[] {
  const seen = new Set<string>();
  const out: Note[] = [];
  for (const raw of S.cfg.pinned_paths ?? []) {
    const p = raw.replace(/^\/+/, "");
    if (!p) continue;
    const n = S.byPath.get(p) ?? S.byPath.get(p + ".md");
    if (!n || seen.has(n.path) || hidden(n.path)) continue;
    seen.add(n.path);
    out.push(n);
  }
  return out;
}
const isPinned = (p: string) => pinnedNotes().some((n) => n.path === p);
const laneNames = () => (S.board ?? []).map((l) => l.name);
const firstLane = () => laneNames()[0] ?? "Backlog";
const openCards = () => (S.board ?? []).filter((l) => !/done|complete|archive/i.test(l.name)).reduce((a, l) => a + l.cards.filter((c) => !c.checked).length, 0);

function resolveLink(target: string): string | null {
  const t = target.trim().replace(/^\/+/, "");
  if (!t) return null;
  const direct = S.byPath.get(t) ?? S.byPath.get(t + ".md");
  if (direct) return direct.path;
  const lo = t.toLowerCase().replace(/\.md$/, "");
  for (const n of S.notes) {
    const noExt = n.path.toLowerCase().replace(/\.md$/, "");
    if (noExt === lo || noExt.endsWith("/" + lo)) return n.path;
  }
  return null;
}
function ctxFor(path: string): Ctx {
  const dir = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  return {
    resolve: resolveLink,
    asset(target, wiki) {
      const t = target.split("|")[0].split("#")[0].trim();
      if (/^(https?:|data:)/i.test(t)) return t;
      if (t.startsWith("/")) return "/api/attachments/" + encodePath(t.slice(1));
      if (wiki) return "/api/attachments/" + encodePath(t);
      const parts = (dir ? dir.split("/") : []).concat(t.split("/"));
      const out: string[] = [];
      for (const p of parts) { if (p === "..") out.pop(); else if (p && p !== ".") out.push(p); }
      return "/api/attachments/" + encodePath(out.join("/"));
    },
  };
}

/* ---------- time ---------- */
const MON = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
function dayOf(sec: number) {
  const d = new Date(sec * 1000), now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (d.getTime() >= start) return "Today";
  if (d.getTime() >= start - 864e5) return "Yesterday";
  return "Earlier";
}
const hm = (sec: number) => {
  const d = new Date(sec * 1000);
  const m = String(d.getMinutes()).padStart(2, "0");
  const h24 = d.getHours();
  if (S.cfg.time_format === "24h") return `${h24}:${m}`;
  const ampm = h24 >= 12 ? "PM" : "AM";
  const h12 = h24 % 12 || 12;
  return `${h12}:${m} ${ampm}`;
};
const md = (d: Date) => `${MON[d.getMonth()]} ${d.getDate()}`;
function shortTime(sec: number) {
  const day = dayOf(sec);
  return day === "Today" ? hm(sec) : day === "Yesterday" ? "" : md(new Date(sec * 1000));
}
function ago(sec: number) {
  const s = Math.max(0, Date.now() / 1000 - sec);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  if (s < 86400 * 7) return `${Math.floor(s / 86400)}d ago`;
  return md(new Date(sec * 1000));
}
const host = (u: unknown) => { try { return new URL(String(u)).hostname.replace(/^www\./, ""); } catch { return ""; } };

/* ---------- data loading ---------- */
/** First paint needs only the config and the note list. */
async function loadAll() {
  const [cfg, index] = await Promise.all([api<Cfg>("/config"), api<{ notes: Note[]; bases: string[] }>("/index?view=list")]);
  S.cfg = cfg;
  S.views = cfg.views ?? [];
  setIndex(index.notes, index.bases);
}
let pinsSynced = false;
function applyServerPins(pins: PinnedReport[], saved?: SavedReport[]) {
  S.pins = new Set(pins.map((p) => p.id));
  store.set("pins", [...S.pins]);
  if (saved !== undefined) S.saved = new Set(saved.map((s) => s.id));
}
async function loadReportPins(reports: Report[]) {
  const serverPinned = new Set(reports.filter((x) => x.pinned).map((x) => x.id));
  const serverSaved = new Set(reports.filter((x) => x.saved).map((x) => x.id));
  if (!pinsSynced) {
    pinsSynced = true;
    const migrated = store.get<boolean>("pinsMigrated", false);
    const localIds = migrated ? [] : store.get<string[]>("pins", []);
    const unsynced = localIds.filter((id) => !serverPinned.has(id));
    if (unsynced.length) {
      try {
        const res = await api<{ pins: PinnedReport[]; saved?: SavedReport[] }>("/reports/pins/sync", { method: "POST", body: { ids: unsynced } });
        applyServerPins(res.pins, res.saved);
        store.set("pinsMigrated", true);
        return;
      } catch {
        pinsSynced = false;
      }
    } else {
      store.set("pinsMigrated", true);
    }
  }
  S.pins = serverPinned;
  S.saved = serverSaved;
  store.set("pins", [...S.pins]);
}
/**
 * Everything except the config and the list: after first paint at boot, and after each vault change.
 * Each part renders when it arrives, so one slow call does not hold back the others.
 */
function loadRest() {
  let t: ReturnType<typeof setTimeout> | undefined;
  const later = (p: Promise<unknown>) => p.then(() => {
    S.dirty = true;
    clearTimeout(t);
    t = setTimeout(() => { if (S.dialog === "lints") renderLints(); flushDirty(); }, 30);
  }, () => {});
  const bases = [...new Set([defaultBase(), S.view === "base" ? S.path : ""].filter(Boolean))];
  return Promise.all([
    later(api<{ lanes: Lane[] }>("/board").then((b) => { S.board = b.lanes; }, () => { S.board = null; }).finally(() => { S.boardLoaded = true; })),
    later(api<{ items: Lint[] }>("/lints").then((l) => { S.lints = l.items; S.lintsAt = Date.now() / 1000; })),
    later(api<{ reports: Report[] }>("/reports").then(async (r) => { S.reports = r.reports; await loadReportPins(r.reports); }).finally(() => { S.reportsLoaded = true; })),
    later(api<{ actions: Mod[] }>("/mods").then((m) => { S.mods = m.actions; })),
    ...bases.map((b) => later(loadBase(b).catch((e) => { S.baseData.delete(b); throw e; }))),
  ]);
}
function setIndex(notes: Note[], bases: string[]) {
  S.notes = notes; S.bases = bases;
  S.byPath = new Map(notes.map((n) => [n.path, n]));
}
async function loadBase(path: string) {
  const b = await api<Base>("/base/" + encodePath(path));
  S.baseData.set(path, b);
  return b;
}
async function loadDoc(path: string, force = false): Promise<DocState> {
  const have = S.docs.get(path);
  const meta = S.byPath.get(path);
  if (have && !force && (!meta || meta.sha256 === have.sha)) return have;
  try {
    const r = await api<{ content: string; sha256: string }>("/notes/" + encodePath(path));
    const d = { content: r.content, sha: r.sha256 };
    S.docs.set(path, d);
    return d;
  } catch (e) {
    const d = { content: "", sha: "", missing: true };
    if (e instanceof ApiError && e.status === 404) S.docs.set(path, d);
    return d;
  }
}
/** One batch request warms the cache for many notes (no waterfall). */
async function prefetch(paths: string[]) {
  const need = paths.filter((p) => { const d = S.docs.get(p), m = S.byPath.get(p); return !d || (m && m.sha256 !== d.sha); });
  if (!need.length) return;
  const r = await api<{ notes: { path: string; content: string | null; sha256: string | null }[] }>("/read", { method: "POST", body: { paths: need } }).catch(() => null);
  for (const n of r?.notes ?? []) if (n.content != null && n.sha256) S.docs.set(n.path, { content: n.content, sha: n.sha256 });
}

/* ---------- router ---------- */
function parseRoute() {
  const p = location.pathname.replace(/\/+$/, "") || "/inbox";
  const q = new URLSearchParams(location.search);
  let view: View = "inbox", path = "";
  if (p.startsWith("/note/")) { view = "editor"; path = decodePath(p.slice(6)); }
  else if (p === "/todo") view = "kanban";
  else if (p === "/base" || p.startsWith("/base/")) { view = "base"; path = p.length > 6 ? decodePath(p.slice(6)) : defaultBase(); }
  else if (p.startsWith("/reports")) view = "reports";
  return { view, path, q };
}
function urlFor(view: View, path = "") {
  if (view === "editor") return "/note/" + encodePath(path);
  if (view === "kanban") return "/todo";
  if (view === "base") return "/base/" + encodePath(path || defaultBase());
  if (view === "reports") return "/reports";
  return "/inbox";
}
function go(url: string, replace = false) {
  closeAll(true);
  history[replace ? "replaceState" : "pushState"](null, "", url);
  route();
}
let pendingEdit: { path: string; placement: EditPlacement } | null = null;
function openPath(path: string, opts: { edit?: EditPlacement } = {}) {
  if (path === S.cfg.board_path) { pendingEdit = null; return go("/todo"); }
  if (path.endsWith(".base")) { pendingEdit = null; return go("/base/" + encodePath(path)); }
  pendingEdit = opts.edit ? { path, placement: opts.edit } : null;
  go("/note/" + encodePath(path) + (opts.edit ? "?edit=1" : ""));
}
/** Update one query key in place (dialogs, edit mode, selection) without a new history entry. */
function setQ(k: string, v: string | null) {
  const u = new URL(location.href);
  if (v == null) u.searchParams.delete(k); else u.searchParams.set(k, v);
  history.replaceState(null, "", u.pathname + u.search);
}
function route() {
  const r = parseRoute();
  if (pendingEdit && (r.view !== "editor" || r.path !== pendingEdit.path)) pendingEdit = null;
  const changed = r.view !== S.view || r.path !== S.path || !$("#view")!.childElementCount;
  S.view = r.view; S.path = r.path;
  if (r.view === "inbox" && r.q.get("sel")) S.sel = r.q.get("sel");
  if (r.view === "kanban" && r.q.get("lane")) { const i = laneNames().findIndex((l) => l.toLowerCase() === r.q.get("lane")!.toLowerCase()); if (i >= 0) S.lane = i; }
  if (r.view === "base" && r.q.get("view")) S.baseView = r.q.get("view")!;
  if (r.view === "reports") {
    if (r.q.get("r")) { S.reportSel = r.q.get("r"); S.mReport = "preview"; }
    S.reportWide = r.q.get("wide") === "1";
  } else {
    S.reportWide = false;
  }
  if (changed) S.outline = false;
  render(changed);
  closeAll(true);
  const dlg = r.q.get("dialog");
  if (dlg) open(dlg, true);
  if (r.q.get("sheet") === "actions") openSheet(true);
}

/* ---------- render ---------- */
function render(anim = false) {
  const app = $("#app")!;
  app.className = "app v-" + S.view + (app.classList.contains("collapsed") ? " collapsed" : "") + (S.drawer ? " m-sb" : "") + (S.view === "reports" && S.reportWide ? " r-wide" : "");
  renderSidebar(); renderTabbar();
  const fn = { editor: vEditor, kanban: vKanban, base: vBase, reports: vReports, inbox: vInbox }[S.view];
  const [top, body] = fn();
  $("#top")!.innerHTML = top;
  const v = $("#view")!;
  v.innerHTML = body;
  if (anim) { v.classList.remove("enter"); void v.offsetWidth; v.classList.add("enter"); v.scrollTop = 0; }
  S.dirty = false;
  afterRender();
  document.title = titleFor();
}
function titleFor() {
  if (S.view === "editor") return (S.byPath.get(S.path)?.title ?? stem(S.path)) + " · folio";
  if (S.view === "kanban") return stem(S.cfg.board_path) + " · folio";
  if (S.view === "base") return baseLabel(S.path) + " · folio";
  if (S.view === "reports") return "Reports · folio";
  return "Inbox · folio";
}
function afterRender() {
  if (S.view === "inbox") ensurePane();
  if (S.view === "editor") ensureEditor();
  if (S.view === "base" && S.path && !S.baseData.has(S.path)) loadBase(S.path).then(() => S.view === "base" && render(), () => {});
  if (S.view === "reports") {
    const r = S.reports.find((x) => x.id === S.reportSel);
    if (r) ensureReportVideos(r);
  }
}
const prevHtml = new WeakMap<Element, string>();
function setHtml(el: Element | null, html: string) {
  if (!el || prevHtml.get(el) === html) return;
  prevHtml.set(el, html);
  el.innerHTML = html;
}
const reportsMod = () => S.views.find((v) => v.kind === "html-reports");
const UNORGANIZED_FOLD = "__unorganized__";
function renderSidebar() {
  const n = { inbox: inboxNotes().length, kanban: openCards(), base: S.baseData.get(defaultBase())?.views[0]?.rows.length ?? 0, reports: S.reports.length };
  const rows: [View, string, string, string, number, boolean][] = [
    ["inbox", "Inbox", I.inbox, "/inbox", n.inbox, S.view === "inbox"],
    ["kanban", "TODO", I.todo, "/todo", n.kanban, S.view === "kanban"],
  ];
  if (defaultBase()) rows.push(["base", baseLabel(defaultBase()), I.ideas, urlFor("base"), n.base, S.view === "base" && S.path === defaultBase()]);
  const rmod = reportsMod();
  if (rmod) rows.push(["reports", rmod.label, I.reports, "/reports", n.reports, S.view === "reports"]);
  const navHtml = rows
    .map(([k, l, ic, href, c, on]) => `<a href="${href}" class="row${on ? " on" : ""}" data-nav-view="${k}">${ic}<span class="lbl">${esc(l)}</span><span class="n">${c}</span></a>`)
    .join("");
  const pinHtml = pinnedNotes()
    .map((p) => {
      const href = p.is_base ? "/base/" + encodePath(p.path) : "/note/" + encodePath(p.path);
      const on = (S.view === "editor" || S.view === "base") && S.path === p.path;
      const label = unit(p.title);
      return `<a href="${href}" class="row${on ? " on" : ""}" data-nav-pin="${esc(p.path)}" title="${esc(label)}">${pinIcon(p.path)}<span class="lbl">${esc(label)}</span></a>`;
    })
    .join("");
  setHtml($("#nav"), navHtml + pinHtml);
  renderTree();
  setHtml($("#sbmods"), modButtons("sidebar-footer"));
  const lb = $("#lintb")!;
  lb.textContent = String(S.lints.length);
  lb.classList.toggle("clear", !S.lints.length);
}
function renderTree() {
  const groups = new Map<string, Note[]>();
  const root: Note[] = [];
  const pinnedSet = new Set(pinnedNotes().map((n) => n.path));
  for (const n of S.notes) {
    if (hidden(n.path) || n.is_board || n.path === S.cfg.board_path || pinnedSet.has(n.path)) continue;
    if (n.is_base && S.bases.length && n.path === defaultBase()) continue;
    const i = n.path.indexOf("/");
    if (i < 0) root.push(n);
    else { const f = n.path.slice(0, i); if (!groups.has(f)) groups.set(f, []); groups.get(f)!.push(n); }
  }
  const sorted = (xs: Note[]) => [...xs].sort((a, b) => a.title.localeCompare(b.title));
  const file = (x: Note) => {
    const href = x.is_base ? "/base/" + encodePath(x.path) : "/note/" + encodePath(x.path);
    const on = (S.view === "editor" || S.view === "base") && S.path === x.path;
    return `<a href="${href}" class="row file${on ? " on" : ""}" title="${esc(x.path)}"><span>${esc(x.title)}</span></a>`;
  };
  const renderFolder = (key: string, label: string, files: Note[], isOpen: boolean, extra = "") =>
    `<button class="row fold${extra}${isOpen ? "" : " closed"}" data-fold="${esc(key)}" title="${esc(label)}">${I.chev}<span class="lbl">${esc(label)}</span><span class="n">${files.length}</span></button>
      <div class="files${isOpen ? "" : " closed"}"><div>${isOpen ? files.map(file).join("") : ""}</div></div>`;
  const folders = [...groups.keys()].sort((a, b) => a.localeCompare(b));
  const folderHtml = folders
    .map((f) => {
      const isOpen = S.folders[f] ?? ((S.view === "editor" || S.view === "base") && S.path.startsWith(f + "/"));
      return renderFolder(f, f, sorted(groups.get(f)!), isOpen);
    })
    .join("");
  const rootFiles = sorted(root);
  const rootHtml = rootFiles.length
    ? (folderHtml ? '<div class="tree-hr"></div>' : "") +
      renderFolder(
        UNORGANIZED_FOLD,
        "Unorganized",
        rootFiles,
        S.folders[UNORGANIZED_FOLD] ?? ((S.view === "editor" || S.view === "base") && rootFiles.some((x) => x.path === S.path)),
        " unorg",
      )
    : "";
  setHtml($("#tree"), folderHtml + rootHtml);
}
function renderTabbar() {
  const on = (k: string) => S.view === k || (k === "inbox" && S.view === "editor" && S.path.startsWith(inboxPrefix()));
  const tabs: [string, string, string, string][] = [["inbox", "Inbox", I.inbox, "/inbox"], ["kanban", "TODO", I.todo, "/todo"]];
  const rmod = reportsMod();
  if (rmod) tabs.push(["reports", rmod.label, I.reports, "/reports"]);
  $("#tabbar")!.innerHTML =
    tabs.map(([k, l, ic, href]) => `<a href="${href}" class="${on(k) ? "on" : ""}">${icon(ic, 22)}${esc(l)}</a>`).join("") +
    `<a href="#" data-act="switcher">${icon(I.search, 22)}Search</a>`;
}
const modsFor = (placement: string) => S.mods.filter((m) => (m.placement.length ? m.placement.includes(placement) : placement === "sidebar-footer"));
const modButtons = (placement: string) => modsFor(placement).map((m) => `<button class="btn" data-mod="${esc(m.id)}" title="${esc(m.label)}">${esc(m.label)}</button>`).join("");
const lbadge = () => `<button class="lbadge${S.lints.length ? "" : " clear"}" data-act="lints" aria-label="Lints">${S.lints.length}</button>`;
const expandBtn = `<button class="iconbtn expand desk-only" data-act="collapse" aria-label="Show sidebar">${I.expand}</button>`;
const mNavBtn = `<button class="iconbtn mtop-only m-nav" data-act="mnav" aria-label="Open menu" style="margin:0 -4px 0 -10px">${I.expand}</button>`;

/* ---------- note document (click-to-edit) ---------- */
function docHtml(path: string, meta: string): string {
  const d = S.docs.get(path);
  if (!d) return "";
  if (d.missing) return `<div class="izero"><b>Not found</b>${esc(path)}</div>`;
  const ctx = ctxFor(path);
  const { blocks } = parseDoc(d.content);
  const note = S.byPath.get(path);
  const h1First = blocks.length > 0 && /^#\s+[^\n]+$/.test(blocks[0].src);
  const parts = blocks.map((b, i) => {
    resetTaskSeq();
    const el = b.emb
      ? `<div class="blk emb" data-b="${i}">${renderEmbeds(b.src, ctx)}</div>`
      : `<div class="blk" data-b="${i}" tabindex="0">${renderBlock(b.src, ctx)}</div>`;
    return i === 0 && h1First ? el + meta + outlineHtml(note, blocks) : el;
  });
  const head = h1First ? "" : `<h1>${esc(note?.title ?? stem(path))}</h1>${meta}${outlineHtml(note, blocks)}`;
  return `${head}<div class="md" data-doc="${esc(path)}">${parts.join("")}</div>`;
}
/** Outline from the rendered blocks, so it stays correct after an edit. */
function outlineHtml(note: Note | undefined, blocks: { src: string }[]) {
  if (!S.outline || !note) return "";
  const hs = blocks.flatMap((b) => { const m = /^(#{2,6})\s+(.+)$/.exec(b.src.split("\n", 1)[0]); return m ? [{ level: m[1].length, text: m[2].trim() }] : []; });
  return `<nav class="outline">${hs.length ? hs.map((h) => `<button data-head="${esc(h.text)}" style="padding-left:${8 + (h.level - 2) * 12}px">${esc(h.text)}</button>`).join("") : '<div class="sw-empty" style="padding:8px">No headings</div>'}</nav>`;
}
function metaHtml(n: Note | undefined, withSource: boolean) {
  if (!n) return '<div class="meta"></div>';
  const src = withSource ? host(n.frontmatter.source_url) : "";
  const tags = n.tags.filter((t) => t !== "todo").map((t) => `<span class="tag">${esc(t)}</span>`).join("");
  const when = withSource ? (dayOf(n.mtime) === "Today" ? "Today " + hm(n.mtime) : shortTime(n.mtime) || "Yesterday") : ago(n.mtime);
  return withSource
    ? `<div class="meta">${src ? `<span class="chip">${esc(src)}</span>` : ""}<span>${when}</span>${tags}</div>`
    : `<div class="meta">${tags}<span>${when}</span></div>`;
}

const fit = (ta: HTMLTextAreaElement) => { ta.style.height = "auto"; ta.style.height = ta.scrollHeight + "px"; };

const wikilinkAlias = (t: string) => t.trim().replace(/[|[\]]/g, "-").replace(/[\r\n]+/g, " ").trim();

type RenameOutcome =
  | { status: "unchanged" }
  | { status: "renamed"; from: string; to: string }
  | { status: "blocked_collision"; desired_path: string }
  | { status: "blocked_protected" }
  | { status: "blocked_invalid_filename" };

type PutNoteResp = {
  path: string;
  title?: string;
  renamed_from?: string | null;
  rename?: RenameOutcome;
  board_synced?: boolean;
  sha256: string;
  merged: boolean;
  content?: string | null;
};

let flushEdit: (() => void) | null = null;
function startEdit(el: HTMLElement | null, placement?: EditPlacement) {
  const mdEl = el?.classList.contains("md") ? el : el?.closest<HTMLElement>(".md");
  if (!mdEl || mdEl.classList.contains("editing")) return;
  const initialPath = mdEl.dataset.doc;
  const d = initialPath ? S.docs.get(initialPath) : null;
  if (!initialPath || !d) return;
  const resolvedPlacement: EditPlacement =
    placement ?? (el && el.dataset.b !== undefined ? { kind: "block", index: +el.dataset.b } : { kind: "end" });
  const { value: initialBody, caret } = resolveEditBuffer(d.content, resolvedPlacement);
  const scrollHost = mdEl.closest<HTMLElement>(".doc, .pane-body, .paper-wrap") ?? document.documentElement;
  const scrollTop = scrollHost.scrollTop;
  let ta!: HTMLTextAreaElement;
  mdEl.classList.add("editing");
  mdEl.innerHTML = `<div class="ed doc-ed"><pre aria-hidden="true"></pre><textarea spellcheck="false" rows="4" aria-label="Markdown"></textarea><kbd class="esc">Esc</kbd></div>`;
  ta = $<HTMLTextAreaElement>("textarea", mdEl)!;
  ta.value = initialBody;
  $("pre", mdEl)!.innerHTML = hl(initialBody);
  fit(ta);
  scrollHost.scrollTop = scrollTop;
  ta.focus({ preventScroll: true });
  ta.setSelectionRange(caret, caret);
  ta.addEventListener("input", () => { $("pre", mdEl)!.innerHTML = hl(ta.value); fit(ta); });
  const curPath = () => mdEl.dataset.doc || initialPath;
  flushEdit = () => {
    const p = curPath();
    const doc = S.docs.get(p);
    if (!doc) return;
    const base = doc.content;
    const parts = splitDocBody(base);
    const oldBody = parts.body.replace(/\s+$/, "");
    const nextBody = ta.value.replace(/\s+$/, "");
    if (nextBody !== oldBody) {
      const next = parts.prefix + nextBody + "\n";
      doc.content = next;
      saveNote(p, next, base, mdEl);
    }
    toast("Saved");
  };
  ta.addEventListener("blur", () => { flushEdit = null; commitDoc(mdEl, curPath(), ta.value); }, { once: true });
  if (S.view === "editor") { setQ("edit", "1"); $("#app")!.classList.add("m-editing"); }
}
function commitDoc(mdEl: HTMLElement, path: string, val: string) {
  if (S.view === "editor") { setQ("edit", null); $("#app")!.classList.remove("m-editing"); }
  const d = S.docs.get(path);
  mdEl.classList.remove("editing");
  if (!d) return;
  const base = d.content;
  const parts = splitDocBody(base);
  const oldBody = parts.body.replace(/\s+$/, "");
  const nextBody = val.replace(/\s+$/, "");
  if (nextBody === oldBody) {
    rerenderDoc(path);
    flushDirty();
    return;
  }
  const next = parts.prefix + nextBody + "\n";
  d.content = next;
  rerenderDoc(path);
  saveNote(path, next, base, mdEl);
}
const saving = new Map<string, Promise<void>>();
const renamedTo = new Map<string, string>();
function resolveSavedPath(path: string): string {
  let cur = path;
  for (let i = 0; i < 8; i++) {
    const next = renamedTo.get(cur);
    if (!next || next === cur) break;
    cur = next;
  }
  return cur;
}
function saveNote(path: string, content: string, baseContent: string, mdEl?: HTMLElement) {
  const queueKey = resolveSavedPath(path);
  const prev = saving.get(queueKey) ?? saving.get(path) ?? Promise.resolve();
  const p = prev.then(async () => {
    const activePath = resolveSavedPath(path);
    const d = S.docs.get(activePath);
    if (!d) return;
    const bodyChangedFromRename = activePath !== path;
    const sendContent = bodyChangedFromRename
      ? splitDocBody(d.content).prefix + splitDocBody(content).body
      : content;
    const sendBase = bodyChangedFromRename ? d.content : baseContent;
    try {
      const r = await api<PutNoteResp>("/notes/" + encodePath(activePath), {
        method: "PUT",
        body: { content: sendContent, base_sha256: d.sha, base_content: sendBase },
      });
      const nextPath = r.path || activePath;
      const nextContent = r.content ?? sendContent;
      const prevMeta = S.byPath.get(activePath);
      const nextTitle = r.title ?? prevMeta?.title;
      const titleChanged = !!(nextTitle && prevMeta && nextTitle !== prevMeta.title);
      if (nextPath !== activePath) {
        renamedTo.delete(nextPath);
        renamedTo.set(activePath, nextPath);
        S.docs.delete(activePath);
        S.docs.set(nextPath, { content: nextContent, sha: r.sha256 });
        if (prevMeta) {
          const updatedMeta: Note = {
            ...prevMeta,
            path: nextPath,
            title: nextTitle ?? stem(nextPath),
            sha256: r.sha256,
          };
          S.byPath.delete(activePath);
          S.byPath.set(nextPath, updatedMeta);
          S.notes = S.notes.map((n) => (n.path === activePath ? updatedMeta : n));
        }
        if (mdEl && mdEl.dataset.doc === activePath) mdEl.dataset.doc = nextPath;
        const liveMd = $<HTMLElement>(`.md[data-doc="${CSS.escape(activePath)}"]`);
        if (liveMd) liveMd.dataset.doc = nextPath;
        if (S.view === "editor" && S.path === activePath) {
          S.path = nextPath;
          history.replaceState(null, "", "/note/" + encodePath(nextPath) + location.search);
          const crumb = $("#top .crumb b");
          if (crumb && nextTitle) crumb.textContent = nextTitle;
          document.title = titleFor();
        }
        if (S.sel === activePath) {
          S.sel = nextPath;
          if (S.view === "inbox") setQ("sel", nextPath);
        }
        if (r.merged) { await loadDoc(nextPath, true); rerenderDoc(nextPath); toast("Merged with a newer version"); }
        void refreshAll();
        return;
      }
      d.sha = r.sha256;
      d.content = nextContent;
      if (titleChanged || r.board_synced) {
        if (prevMeta) {
          const updatedMeta: Note = { ...prevMeta, title: nextTitle ?? prevMeta.title, sha256: r.sha256 };
          S.byPath.set(activePath, updatedMeta);
          S.notes = S.notes.map((n) => (n.path === activePath ? updatedMeta : n));
        }
        if (S.view === "editor" && S.path === activePath) {
          const crumb = $("#top .crumb b");
          if (crumb && nextTitle) crumb.textContent = nextTitle;
          document.title = titleFor();
        }
        void refreshAll();
      }
      if (r.merged) { await loadDoc(activePath, true); rerenderDoc(activePath); toast("Merged with a newer version"); }
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) { toast("Conflict. Loaded the newer version.", { err: true }); await loadDoc(activePath, true); rerenderDoc(activePath); }
      else toast("Save failed: " + (e as Error).message, { err: true });
    }
  });
  saving.set(queueKey, p);
  p.finally(() => {
    if (saving.get(queueKey) === p) saving.delete(queueKey);
    if (saving.size === 0) renamedTo.clear();
    flushDirty();
  });
}
function rerenderDoc(path: string) {
  if (S.view === "editor" && S.path === path) {
    if ($(".doc .md.editing")) { S.dirty = true; return; }
    const art = $(".doc");
    if (art) art.innerHTML = docHtml(path, metaHtml(S.byPath.get(path), false));
  } else if (S.view === "inbox" && S.sel === path) {
    if ($(".pane .md.editing,#mcards .md.editing")) { S.dirty = true; return; }
    const pane = $("#pane");
    if (pane) pane.innerHTML = inboxPane();
  }
}

/** The page area around one note: a click on any non-control part of it edits that note. */
const docArea = (t: HTMLElement) => t.closest<HTMLElement>(".pdoc") ?? (S.view === "editor" ? t.closest<HTMLElement>("#view") : null);
const DOC_CONTROLS = "a,button,input,select,textarea,label,video,.blk.emb,[data-act],[data-open],[data-head],[data-zoom],[data-chk],[data-broken]";
const hasTextSelection = () => !(getSelection()?.isCollapsed ?? true);
/* While editing, a press on the page around the textarea keeps focus, so the press does not end edit mode. */
document.addEventListener("mousedown", (e) => {
  const tg = e.target;
  if (!(tg instanceof HTMLElement) || e.button !== 0) return;
  const ta = docArea(tg)?.querySelector<HTMLTextAreaElement>(".md.editing textarea");
  if (!ta || tg === ta || tg.closest(DOC_CONTROLS)) return;
  e.preventDefault();
  const r = ta.getBoundingClientRect();
  if (e.clientY > r.bottom) ta.setSelectionRange(ta.value.length, ta.value.length);
  else if (e.clientY < r.top) ta.setSelectionRange(0, 0);
});

/* ---------- views: editor ---------- */
function vEditor(): [string, string] {
  const n = S.byPath.get(S.path);
  const folder = n?.folder ?? (S.path.includes("/") ? S.path.slice(0, S.path.lastIndexOf("/")) : "");
  const title = n?.title ?? stem(S.path);
  const inInbox = S.path.startsWith(inboxPrefix());
  const pinned = isPinned(S.path);
  const top = `${expandBtn}
    <button class="iconbtn mtop-only" data-act="back" aria-label="Back" style="margin-left:-8px">${I.back}</button>
    <div class="crumb">${folder ? `<span class="desk-only">${esc(folder)}</span><i class="desk-only">/</i>` : ""}<b>${esc(title)}</b></div>
    <span class="sp"></span>
    <button class="btn ghost desk-only" data-act="copylink">${I.link}Copy link</button>
    ${pinned ? "" : `<button class="btn ghost desk-only" data-act="addtodo">${icon(I.todo, 14)}Add to TODO</button>`}
    ${inInbox ? `<button class="btn mtop-only m-tri" data-tri="todo">TODO</button><button class="btn acc mtop-only m-tri" data-tri="file">File</button>` : ""}
    <button class="btn acc mtop-only m-done" data-act="doneedit">Done</button>
    <button class="iconbtn m-more" data-act="more" aria-label="More">${I.dots}</button>`;
  return [top, `<article class="doc">${docHtml(S.path, metaHtml(n, false))}</article>`];
}
async function ensureEditor() {
  const path = S.path;
  const have = S.docs.get(path), meta = S.byPath.get(path);
  const fresh = have && (!meta || meta.sha256 === have.sha);
  if (!fresh) {
    await loadDoc(path, true);
    if (S.view !== "editor" || S.path !== path) return;
    if ($(".doc .md.editing")) { S.dirty = true; return; }
    const art = $(".doc");
    if (art) art.innerHTML = docHtml(path, metaHtml(S.byPath.get(path), false));
  }
  if (new URLSearchParams(location.search).get("edit") === "1" && !$(".doc .md.editing")) {
    const pending = pendingEdit && pendingEdit.path === path ? pendingEdit.placement : null;
    if (pending) pendingEdit = null;
    const nonH1 = pending ? null : $$(".doc .md .blk:not(.emb)").find((b) => !b.querySelector("h1"));
    const placement: EditPlacement =
      pending ?? (nonH1?.dataset.b !== undefined ? { kind: "block", index: +nonH1.dataset.b } : { kind: "new_paragraph" });
    startEdit($<HTMLElement>(".doc .md"), placement);
  }
}

/* ---------- views: inbox ---------- */
function inboxFiltered() {
  const q = S.inboxQ.trim().toLowerCase();
  const all = inboxNotes();
  if (!q) return all;
  return all.filter((n) => [n.title, n.excerpt, n.path, host(n.frontmatter.source_url), n.tags.join(" ")].join(" ").toLowerCase().includes(q));
}
const mediaOf = (n: Note) => {
  const img = n.outgoing_links.find(isImg), vid = n.outgoing_links.find(isVid);
  return img ? { kind: "img" as const, url: ctxFor(n.path).asset(img, true) } : vid ? { kind: "video" as const, url: ctxFor(n.path).asset(vid, true) } : null;
};
/** Plain text for list rows: the server excerpt keeps raw Markdown syntax. */
const plain = (s: string) =>
  s.replace(/!\[\[[^\]]*\]\]|!\[[^\]]*\]\([^)]*\)/g, "").replace(/\[\[([^\]|]*\|)?([^\]]*)\]\]/g, "$2").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[*_`~=]{1,2}([^*_`~=]+)[*_`~=]{1,2}/g, "$1").replace(/\s+/g, " ").trim();
function rowSub(n: Note) {
  const h = host(n.frontmatter.source_url);
  const ex = plain(n.excerpt) || n.tags.map((t) => "#" + t).join(" ");
  return h ? (ex ? `${h} · ${ex}` : h) : ex;
}
function inboxList() {
  const list = inboxFiltered();
  if (!list.length) return `<div class="sw-empty">${S.inboxQ ? "No items match" : "Inbox zero"}</div>`;
  const groups = ["Today", "Yesterday", "Earlier"].map((g) => [g, list.filter((n) => dayOf(n.mtime) === g)] as const).filter(([, r]) => r.length);
  return groups
    .map(([g, rs]) => `<div class="grp">${g}</div>${rs
      .map((n) => {
        const m = mediaOf(n);
        const right = m?.kind === "img" ? `<span class="th"><img src="${esc(m.url)}" alt="" loading="lazy"></span>` : m?.kind === "video" ? `<span class="th v">${I.play}</span>` : `<span class="tm">${shortTime(n.mtime)}</span>`;
        return `<button class="r5${n.path === S.sel ? " on" : ""}" data-pick="${esc(n.path)}"><span class="bx"><div class="it">${esc(n.title)}</div><div class="im">${esc(rowSub(n))}</div></span>${right}</button>`;
      })
      .join("")}`)
    .join("");
}
function folderList() {
  const set = new Set<string>();
  for (const n of S.notes) if (n.folder && !hidden(n.path) && !n.path.startsWith(inboxPrefix())) set.add(n.folder);
  return [...set].sort((a, b) => a.localeCompare(b));
}
const ideasFolder = () => { const b = defaultBase(); if (!b) return null; const want = stem(b).toLowerCase(); return folderList().find((f) => f.toLowerCase() === want) ?? null; };
function suggestDest(n: Note): string | null {
  const counts = new Map<string, number>();
  for (const o of S.notes) {
    if (o === n || !o.folder || o.path.startsWith(inboxPrefix()) || hidden(o.path)) continue;
    if (o.tags.some((t) => t !== "todo" && n.tags.includes(t))) counts.set(o.folder, (counts.get(o.folder) ?? 0) + 1);
  }
  return [...counts.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? null;
}
function inboxPane() {
  const all = inboxNotes();
  const sel = S.sel ? S.byPath.get(S.sel) : undefined;
  const idf = ideasFolder();
  const abar = `<div class="abar">${expandBtn}<button class="btn" data-tri="todo">→ TODO<kbd>T</kbd></button>${idf ? `<button class="btn" data-tri="idea">→ ${esc(unit(idf))}<kbd>I</kbd></button>` : ""}<button class="btn" data-tri="file">File<kbd>F</kbd></button><button class="btn" data-tri="trash">Trash<kbd>⌫</kbd></button>
    <span class="sp"></span>${sel ? `<button class="btn ghost desk-only" data-act="copylink">${I.link}Copy link</button><span class="nv"><span>${all.indexOf(sel) + 1} / ${all.length}</span><button class="iconbtn" data-step="-1" aria-label="Previous">${I.up}</button><button class="iconbtn" data-step="1" aria-label="Next">${I.down}</button></span>` : ""}</div>`;
  if (!sel) return abar + `<div class="izero"><b>Inbox zero</b>Nothing left to file</div>`;
  if (!S.docs.has(sel.path)) return abar + `<div class="pdoc"></div>`;
  return abar + `<div class="pdoc"><article class="doc">${docHtml(sel.path, metaHtml(sel, true))}</article></div>`;
}
function mCards() {
  const list = inboxFiltered();
  if (!list.length) return `<div class="sw-empty">${S.inboxQ ? "No items match" : "Inbox zero"}</div>`;
  return list
    .map((n) => {
      const m = mediaOf(n);
      const thumb = m?.kind === "img" ? `<div class="thumb"><img src="${esc(m.url)}" alt="" loading="lazy"></div>` : m?.kind === "video" ? `<div class="poster"><span class="play">${I.play}</span></div>` : "";
      const h = host(n.frontmatter.source_url);
      const ex = plain(n.excerpt);
      const tags = n.tags.filter((t) => t !== "todo").map((t) => "#" + t).join(" ");
      return `<div class="c5" data-pick="${esc(n.path)}" role="button" tabindex="0"><div class="it">${esc(n.title)}</div>
      ${ex ? `<div class="im">${esc(ex)}</div>` : ""}${thumb}
      <div class="f5">${h ? `<span class="chip">${esc(h)}</span>` : `<span>${n.tags.includes("todo") ? "TODO" : "Note"}</span>`}<span>${shortTime(n.mtime) || "Yesterday"}</span><span class="sp"></span>${tags ? `<span class="tg">${esc(tags)}</span>` : ""}</div></div>`;
    })
    .join("");
}
const filterInput = () => `<label class="filter">${I.search}<input id="iq" placeholder="Filter inbox…" value="${esc(S.inboxQ)}" autocomplete="off" spellcheck="false"></label>`;
function vInbox(): [string, string] {
  fixSel();
  if (isM()) {
    const top = `${mNavBtn}<span class="title">Inbox</span><span class="cnum">${inboxNotes().length}</span><span class="sp"></span><span style="margin-right:8px">${lbadge()}</span>`;
    return [top, `<div class="mfil">${filterInput()}<button class="mcap" data-act="capture" aria-label="Capture">${I.plus}</button></div><div class="cards5" id="mcards">${mCards()}</div>`];
  }
  return ["", `<div class="isplit"><div class="list5"><div class="lhead">${filterInput()}</div><div id="ilist">${inboxList()}</div></div><div class="pane" id="pane">${inboxPane()}</div></div>`];
}
function fixSel() {
  const list = inboxFiltered();
  if (!S.sel || !list.some((n) => n.path === S.sel)) S.sel = list[0]?.path ?? null;
}
async function ensurePane() {
  const list = inboxFiltered();
  const i = list.findIndex((n) => n.path === S.sel);
  const near = list.slice(Math.max(0, i - 2), i + 12).map((n) => n.path);
  const sel = S.sel;
  if (sel && !isM()) {
    const meta = S.byPath.get(sel), have = S.docs.get(sel);
    if (!have || (meta && have.sha !== meta.sha256)) {
      await prefetch(near.includes(sel) ? near : [sel, ...near]);
      if (!S.docs.has(sel)) await loadDoc(sel);
      if (S.view === "inbox" && S.sel === sel && !$(".pane .md.editing")) $("#pane")!.innerHTML = inboxPane();
    } else prefetch(near);
  }
}
function refreshInbox(paneToo = false) {
  if (S.view !== "inbox") return;
  fixSel();
  if (isM()) { $("#mcards")!.innerHTML = mCards(); return; }
  $("#ilist")!.innerHTML = inboxList();
  if (paneToo) {
    const pane = $("#pane")!;
    pane.innerHTML = inboxPane();
    pane.classList.remove("swap"); void pane.offsetWidth; pane.classList.add("swap");
    ensurePane();
  }
  $(".r5.on")?.scrollIntoView({ block: "nearest" });
}
function pick(path: string) {
  if (isM()) {
    S.sel = path;
    openPath(path);
    return;
  }
  if (S.sel === path) return;
  S.sel = path;
  setQ("sel", path);
  refreshInbox(true);
}
function step(d: number) {
  const list = inboxFiltered(), i = list.findIndex((n) => n.path === S.sel);
  const n = list[Math.max(0, Math.min(list.length - 1, i + d))];
  if (n) pick(n.path);
}
function nextAfter(path: string) {
  const list = inboxFiltered(), i = list.findIndex((n) => n.path === path);
  return (list[i + 1] ?? list[i - 1])?.path ?? null;
}
async function triage(path: string | null, kind: string, anchor?: HTMLElement) {
  const n = path ? S.byPath.get(path) : undefined;
  if (!n) return;
  if (kind === "todo") return addToTodo(n, true);
  if (kind === "trash") {
    const nxt = nextAfter(n.path);
    try {
      await api("/notes/" + encodePath(n.path), { method: "DELETE" });
      dropNote(n.path); S.sel = nxt; refreshAfterLocalChange();
      toast("Moved to trash");
    } catch (e) { toast("Trash failed: " + (e as Error).message, { err: true }); }
    return;
  }
  if (kind === "idea") { const f = ideasFolder(); if (f) return fileTo(n, f); return; }
  if (kind === "file") {
    const dest = anchor?.dataset.dest;
    if (dest) return fileTo(n, dest);
    if (isM()) return openFolderSheet(n);
    openFolderMenu(anchor ?? $("[data-tri=file]"), n);
  }
}
async function fileTo(n: Note, folder: string) {
  const to = `${folder}/${n.path.split("/").pop()}`;
  const nxt = nextAfter(n.path);
  const wasEditingThis = S.view === "editor" && S.path === n.path;
  try {
    await api("/move", { method: "POST", body: { from: n.path, to } });
    dropNote(n.path); S.sel = nxt; refreshAfterLocalChange();
    if (wasEditingThis) go("/inbox");
    toast(`Filed → ${folder}`, {
      undo: async () => {
        await api("/move", { method: "POST", body: { from: to, to: n.path } });
        S.sel = n.path; await refreshAll();
      },
    });
  } catch (e) { toast("Move failed: " + (e as Error).message, { err: true }); }
}
async function addToTodo(n: Note, fromInbox: boolean) {
  const lane = firstLane();
  const raw = `[[${n.path.replace(/\.md$/, "")}|${wikilinkAlias(n.title)}]]`;
  try {
    const r = await api<{ lanes: Lane[] }>("/board/add", { method: "POST", body: { lane, title: raw, create_note: false } });
    S.board = r.lanes;
    renderSidebar();
    if (fromInbox && !isM()) step(1);
    toast(`Added to ${lane}`, {
      undo: async () => {
        const li = laneNames().findIndex((l) => l.toLowerCase() === lane.toLowerCase());
        const ci = S.board?.[li]?.cards.findIndex((c) => c.raw === raw) ?? -1;
        if (ci >= 0) { const u = await api<{ lanes: Lane[] }>("/board/remove", { method: "POST", body: { lane, card_index: ci } }); S.board = u.lanes; renderSidebar(); }
      },
    });
  } catch (e) { toast("Could not add: " + (e as Error).message, { err: true }); }
}
function dropNote(path: string) {
  S.notes = S.notes.filter((x) => x.path !== path);
  S.byPath.delete(path);
}
function refreshAfterLocalChange() {
  renderSidebar();
  if (S.view === "inbox") { refreshInbox(true); setQ("sel", S.sel); }
}

/* ---------- views: kanban ---------- */
const DUE = /(?:📅|@\{|due::?)\s*(\d{4}-\d{2}-\d{2})\}?/;
function cardBits(c: Card) {
  const rawOutsideLink = c.kind.kind === "note_link" ? c.raw.replace(/\[\[[^\]]*\]\]/, " ") : c.raw;
  const due = DUE.exec(rawOutsideLink)?.[1];
  const tags = [...rawOutsideLink.matchAll(/(?:^|\s)#([A-Za-z][\w/-]*)/g)].map((m) => m[1]);
  let t: string;
  let linkedNote: Note | undefined;
  switch (c.title_source.state) {
    case "note_synced":
    case "note_drifted":
      linkedNote = S.byPath.get(c.title_source.note_path);
      // Single source of truth: always show the linked note's canonical title verbatim.
      t = linkedNote?.title ?? c.title;
      break;
    case "unresolved_link":
      t = c.title;
      break;
    case "plain_text":
      t = c.title.replace(DUE, "").replace(/(?:^|\s)#[A-Za-z][\w/-]*/g, "").replace(/\s+/g, " ").trim() || c.title;
      break;
    default: {
      const _exhaustive: never = c.title_source;
      return _exhaustive;
    }
  }
  if (!tags.length && linkedNote) {
    const tg = linkedNote.tags.find((x) => x !== "todo");
    if (tg) tags.push(tg);
  }
  let dueTxt = "";
  if (due) {
    const d = new Date(due + "T00:00:00"), today = new Date(); today.setHours(0, 0, 0, 0);
    dueTxt = d.getTime() === today.getTime() ? "Today" : md(d);
  }
  return { t, tags, due: dueTxt };
}
function cardHtml(c: Card, li: number, ci: number, lane: string) {
  const b = cardBits(c);
  const done = c.checked || /done/i.test(lane);
  const target = c.target ? resolveLink(c.target) : null;
  return `<div class="card${target ? " lnk" : ""}" data-li="${li}" data-ci="${ci}"${target ? ` data-open="${esc(target)}"` : ""}>
    <div class="bx"><div class="tt${done ? " done-t" : ""}">${esc(b.t)}</div>
    ${b.tags.length || b.due ? `<div class="sm">${b.tags.map((t) => `<span>#${esc(t)}</span>`).join("")}${b.due && !done ? `<span>${b.due}</span>` : ""}</div>` : ""}</div>
    <button class="cmore" data-more="${li}:${ci}" aria-label="Card actions">${I.dots}</button></div>`;
}
function vKanban(): [string, string] {
  const lanes = S.board;
  const name = esc(S.cfg.board_path);
  const top = `${expandBtn}${mNavBtn}<span class="mono" style="font-size:13.5px;font-weight:500;color:var(--ink)">${name}</span><span class="sp"></span>${isM() ? `<span class="mods" id="kmods">${modButtons("kanban-mobile-header")}</span>` : ""}`;
  if (!lanes && !S.boardLoaded) return [top, `<div class="boot">Loading…</div>`];
  if (!lanes) return [top, `<div class="izero"><b>No board</b>${name} was not found in the vault</div>`];
  const addrow = (i: number) => (S.adding === i ? `<div class="addrow"><input id="newtask" aria-label="Task title" autocomplete="off" enterkeyhint="done"></div>` : "");
  if (isM()) {
    S.lane = Math.min(S.lane, Math.max(0, lanes.length - 1));
    const lane = lanes[S.lane];
    const body = `<div class="lanes">${lanes.map((l, i) => `<button data-lane="${i}" class="${i === S.lane ? "on" : ""}">${esc(l.name)} (${l.cards.length})</button>`).join("")}</div>
      <div class="mcards" data-li="${S.lane}">${addrow(S.lane)}${lane ? lane.cards.map((c, ci) => cardHtml(c, S.lane, ci, lane.name)).join("") : ""}</div>`;
    return [top, body];
  }
  const body = `<div class="board" style="--lanes:${lanes.length}">${lanes
    .map((l, i) => `<section class="col" data-col="${i}"><div class="colh">${esc(l.name)}<span class="n">${l.cards.length}</span><button class="iconbtn" data-act="addtask" data-lane="${i}" aria-label="Add to ${esc(l.name)}">${I.plus}</button></div>
      <div class="cards">${addrow(i)}${l.cards.map((c, ci) => cardHtml(c, i, ci, l.name)).join("")}</div></section>`)
    .join("")}</div>`;
  return [top, body];
}
function startAdd(li: number) {
  S.adding = S.adding === li ? null : li;
  render();
  $<HTMLInputElement>("#newtask")?.focus();
}
type BoardNoteResp = { lanes: Lane[]; path?: string | null; content?: string | null; note_sha256?: string | null };
function openCreatedNote(r: BoardNoteResp): boolean {
  if (!r.path) return false;
  if (r.content != null && r.note_sha256) S.docs.set(r.path, { content: r.content, sha: r.note_sha256 });
  void refreshAll();
  openPath(r.path, { edit: { kind: "new_paragraph" } });
  return true;
}
let addingCard = false;
async function addCard(li: number, title: string) {
  if (addingCard) return;
  addingCard = true;
  const lane = laneNames()[li] ?? firstLane();
  try {
    const r = await api<BoardNoteResp>("/board/add", { method: "POST", body: { lane, title, create_note: true } });
    S.board = r.lanes;
    S.adding = null;
    if (openCreatedNote(r)) return;
    if (S.view === "kanban") {
      render();
      const c = $(`.card[data-li="${li}"][data-ci="0"]`);
      c?.classList.add("new");
    }
  } catch (e) { toast("Could not add: " + (e as Error).message, { err: true }); }
  finally { addingCard = false; }
}
async function moveCard(fromLi: number, ci: number, toLi: number, toIndex: number) {
  const lanes = S.board;
  if (!lanes) return;
  const from = lanes[fromLi].name, to = lanes[toLi].name;
  const [card] = lanes[fromLi].cards.splice(ci, 1);
  lanes[toLi].cards.splice(Math.min(toIndex, lanes[toLi].cards.length), 0, card);
  if (S.view === "kanban") render();
  try {
    const r = await api<{ lanes: Lane[] }>("/board/move", { method: "POST", body: { from_lane: from, card_index: ci, to_lane: to, to_index: toIndex } });
    S.board = r.lanes;
    renderSidebar();
    if (S.view === "kanban" && !busy()) render();
  } catch (e) {
    toast("Move failed: " + (e as Error).message, { err: true });
    await refreshAll();
  }
}
async function removeCard(li: number, ci: number) {
  const lane = S.board![li].name;
  try {
    const r = await api<{ lanes: Lane[] }>("/board/remove", { method: "POST", body: { lane, card_index: ci } });
    S.board = r.lanes; render(); toast("Deleted");
  } catch (e) { toast("Delete failed: " + (e as Error).message, { err: true }); }
}
async function promoteCard(li: number, ci: number) {
  const lane = S.board![li].name;
  try {
    const r = await api<BoardNoteResp>("/board/promote", { method: "POST", body: { lane, card_index: ci } });
    S.board = r.lanes;
    if (openCreatedNote(r)) return;
    await refreshAll();
  } catch (e) { toast("Create note failed: " + (e as Error).message, { err: true }); }
}

/* card menu */
let menuFor: [number, number] | null = null;
function closeMenu() {
  $("#cmenu")!.classList.remove("on");
  $$(".cmore.on").forEach((b) => b.classList.remove("on"));
  menuFor = null;
}
function placeMenu(m: HTMLElement, r: DOMRect) {
  m.classList.add("on");
  const w = m.offsetWidth, h = m.offsetHeight;
  m.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + "px";
  m.style.top = (r.bottom + 4 + h > innerHeight - 8 ? Math.max(8, r.top - h - 4) : r.bottom + 4) + "px";
}
function openCardMenu(btn: HTMLElement) {
  const [li, ci] = btn.dataset.more!.split(":").map(Number);
  if (menuFor && menuFor[0] === li && menuFor[1] === ci) return closeMenu();
  closeMenu();
  menuFor = [li, ci];
  btn.classList.add("on");
  const c = S.board![li].cards[ci];
  const target = c.target ? resolveLink(c.target) : null;
  const m = $("#cmenu")!;
  m.dataset.kind = "card";
  m.innerHTML =
    (target ? "" : `<button data-cm="promote">Create note</button>`) +
    S.board!.map((l, i) => (i === li ? "" : `<button data-cm="move" data-to="${i}">Move to ${esc(l.name)}</button>`)).join("") +
    `<hr><button data-cm="del" class="danger">Delete</button>`;
  placeMenu(m, btn.getBoundingClientRect());
}
function cardAction(btn: HTMLElement) {
  const at = menuFor;
  const act = btn.dataset.cm!;
  const kind = $("#cmenu")!.dataset.kind;
  closeMenu();
  if (kind === "folder") { const n = S.byPath.get($("#cmenu")!.dataset.note ?? ""); if (n && btn.dataset.folder) fileTo(n, btn.dataset.folder); return; }
  if (kind === "note") return noteAction(act);
  if (!at || !S.board) return;
  const [li, ci] = at;
  const c = S.board[li]?.cards[ci];
  if (!c) return;
  if (act === "promote") promoteCard(li, ci);
  if (act === "move") { const to = +btn.dataset.to!; moveCard(li, ci, to, 0); toast(`Moved to ${S.board[to].name}`); }
  if (act === "del") removeCard(li, ci);
}
function openFolderMenu(anchor: HTMLElement | null, n: Note) {
  closeMenu();
  const m = $("#cmenu")!;
  const sug = suggestDest(n);
  const fs = folderList();
  const order = sug ? [sug, ...fs.filter((f) => f !== sug)] : fs;
  m.dataset.kind = "folder"; m.dataset.note = n.path;
  m.innerHTML = `<div class="fmenu">${order.length ? order.map((f) => `<button data-cm="folder" data-folder="${esc(f)}">${esc(f)}</button>`).join("") : '<div class="sw-empty">No folders</div>'}</div>`;
  menuFor = [-1, -1];
  placeMenu(m, (anchor ?? document.body).getBoundingClientRect());
}
function openNoteMenu(anchor: HTMLElement) {
  closeMenu();
  const m = $("#cmenu")!;
  m.dataset.kind = "note";
  m.innerHTML = `<button data-cm="wikilink">Copy wikilink</button><button data-cm="outline">${S.outline ? "Hide" : "Show"} outline</button><hr><button data-cm="trash" class="danger">Move to trash</button>`;
  menuFor = [-1, -1];
  placeMenu(m, anchor.getBoundingClientRect());
}
async function noteAction(act: string) {
  const n = S.byPath.get(S.path);
  const path = S.path;
  if (act === "todo" && n) addToTodo(n, false);
  if (act === "wikilink") copy(`[[${path.replace(/\.md$/, "")}${n ? "|" + wikilinkAlias(n.title) : ""}]]`, "Copied wikilink");
  if (act === "outline") { S.outline = !S.outline; render(); }
  if (act === "trash") {
    try { await api("/notes/" + encodePath(path), { method: "DELETE" }); dropNote(path); toast("Moved to trash"); go("/inbox"); }
    catch (e) { toast("Trash failed: " + (e as Error).message, { err: true }); }
  }
}

/* desktop drag and drop between lanes (pointer events: mouse, pen and tests) */
type Drag = { card: HTMLElement; li: number; ci: number; x0: number; y0: number; dx: number; dy: number; ghost?: HTMLElement; to?: [number, number] };
let drag: Drag | null = null;
let swallowClick = false;
document.addEventListener("pointerdown", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".board .card");
  if (!card || e.button !== 0 || e.pointerType === "touch" || (e.target as HTMLElement).closest(".cmore,input")) return;
  const r = card.getBoundingClientRect();
  drag = { card, li: +card.dataset.li!, ci: +card.dataset.ci!, x0: e.clientX, y0: e.clientY, dx: e.clientX - r.left, dy: e.clientY - r.top };
});
document.addEventListener("pointermove", (e) => {
  if (!drag) return;
  if (!drag.ghost) {
    if (Math.hypot(e.clientX - drag.x0, e.clientY - drag.y0) < 5) return;
    closeMenu();
    const g = drag.card.cloneNode(true) as HTMLElement;
    g.classList.add("ghost");
    g.style.width = drag.card.offsetWidth + "px";
    document.body.append(g);
    drag.ghost = g;
    drag.card.classList.add("ph");
    document.body.style.userSelect = "none";
  }
  drag.ghost.style.left = e.clientX - drag.dx + "px";
  drag.ghost.style.top = e.clientY - drag.dy + "px";
  const col = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>(".col");
  $$(".col.over").forEach((c) => c !== col && c.classList.remove("over"));
  $(".dropline")?.remove();
  if (!col) { drag.to = undefined; return; }
  col.classList.add("over");
  const cards = $$(".card:not(.ph)", col);
  let idx = cards.findIndex((card) => {
    const bounds = card.getBoundingClientRect();
    return e.clientY < bounds.top + bounds.height * 0.75;
  });
  if (idx < 0) idx = cards.length;
  const line = document.createElement("div");
  line.className = "dropline";
  const box = $(".cards", col)!;
  if (cards[idx]) box.insertBefore(line, cards[idx]); else box.append(line);
  drag.to = [+col.dataset.col!, idx];
});
function endDrag() {
  if (!drag) return null;
  const d = drag;
  drag = null;
  d.ghost?.remove();
  d.card.classList.remove("ph");
  $(".dropline")?.remove();
  $$(".col.over").forEach((c) => c.classList.remove("over"));
  document.body.style.userSelect = "";
  return d;
}
document.addEventListener("pointerup", () => {
  const d = endDrag();
  if (!d?.ghost) return;
  swallowClick = true;
  setTimeout(() => (swallowClick = false), 0);
  if (d.to && (d.to[0] !== d.li || d.to[1] !== d.ci)) moveCard(d.li, d.ci, d.to[0], d.to[1]);
  else if (S.dirty) flushDirty();
});
document.addEventListener("pointercancel", () => endDrag());

/* mobile swipe: right moves to the next lane, left to the previous lane */
let sw: { c: HTMLElement; x: number; y: number; dx: number } | null = null;
document.addEventListener("pointerdown", (e) => {
  const c = (e.target as HTMLElement).closest<HTMLElement>(".mcards .card");
  if (c && e.pointerType === "touch" && !(e.target as HTMLElement).closest(".cmore")) sw = { c, x: e.clientX, y: e.clientY, dx: 0 };
});
document.addEventListener("pointermove", (e) => {
  if (!sw) return;
  sw.dx = e.clientX - sw.x;
  if (Math.abs(e.clientY - sw.y) > 24 && Math.abs(sw.dx) < 24) { sw.c.style.transform = ""; sw = null; return; }
  if (Math.abs(sw.dx) > 6) sw.c.style.transform = `translateX(${sw.dx}px)`;
});
document.addEventListener("pointerup", () => {
  if (!sw) return;
  const { c, dx } = sw;
  sw = null;
  c.style.transform = "";
  if (Math.abs(dx) < 80 || !S.board) return;
  const li = +c.dataset.li!, ci = +c.dataset.ci!, to = li + (dx > 0 ? 1 : -1);
  if (to < 0 || to >= S.board.length) return;
  moveCard(li, ci, to, 0);
  toast(`Moved to ${S.board[to].name}`);
});

/* ---------- views: base ---------- */
function vBase(): [string, string] {
  const path = S.path || defaultBase();
  const top = `${expandBtn}${mNavBtn}<span class="mono" style="font-size:13.5px;font-weight:500">${esc(path.split("/").pop() ?? "")}</span><span class="sp"></span><button class="btn ghost" data-act="capture">${I.plus}New</button>`;
  const b = S.baseData.get(path);
  if (!path) return [top, `<div class="izero"><b>No .base files</b>Add a .base file to the vault</div>`];
  if (!b) return [top, `<div class="pad"></div>`];
  if (!b.views.length) return [top, `<div class="izero"><b>No views</b>${esc(path)} defines no views</div>`];
  const view = b.views.find((v) => v.name === S.baseView) ?? b.views[0];
  const q = S.baseQ.toLowerCase();
  const rows = q ? view.rows.filter((r) => view.columns.some((c) => (r[c.key] ?? "").toLowerCase().includes(q))) : view.rows;
  const cell = (k: string, v: string, i: number) => {
    if (i === 0) return `<td class="idea">${esc(v)}</td>`;
    if (/(^|\.)status$/i.test(k) && v) return `<td><span class="st ${esc(v.toLowerCase().replace(/[^a-z0-9]+/g, "-"))}"><i></i>${esc(v)}</span></td>`;
    if (/date|added|created|updated|modified|due/i.test(k)) return `<td class="d">${esc(v)}</td>`;
    return `<td class="desc">${esc(v)}</td>`;
  };
  const body = `<div class="pad">
    <div class="toolbar">${b.views.length > 1 ? `<div class="seg" id="itabs">${b.views.map((v) => `<button data-itab="${esc(v.name)}" class="${v === view ? "on" : ""}">${esc(v.name)}</button>`).join("")}</div>` : ""}
    <label class="filter">${I.search}<input id="bq" placeholder="Filter" value="${esc(S.baseQ)}" autocomplete="off" spellcheck="false"></label></div>
    <div style="overflow-x:auto"><table><thead><tr>${view.columns.map((c, i) => `<th${i === 0 ? ' style="width:28%"' : ""}>${esc(c.label === "file.name" ? "Name" : c.label === c.key ? c.label.charAt(0).toUpperCase() + c.label.slice(1) : c.label)}</th>`).join("")}</tr></thead>
    <tbody>${rows.map((r) => `<tr data-row="${esc(r._path ?? "")}">${view.columns.map((c, i) => cell(c.key, r[c.key] ?? "", i)).join("")}</tr>`).join("")}</tbody></table></div>
    <div class="tfoot">${rows.length} of ${view.rows.length}</div></div>`;
  return [top, body];
}

/* ---------- views: reports ---------- */
function reportKeepState(id: string): ReportKeepState {
  const pinned = S.pins.has(id);
  const saved = S.saved.has(id);
  if (pinned && saved) return "pinned_and_saved";
  if (pinned) return "pinned";
  if (saved) return "saved";
  return "unmarked";
}
function isReportPinned(state: ReportKeepState): boolean {
  return state === "pinned" || state === "pinned_and_saved";
}
function isReportSaved(state: ReportKeepState): boolean {
  return state === "saved" || state === "pinned_and_saved";
}
function filteredReports() {
  let list = S.reports;
  switch (S.reportPill) {
    case "All": break;
    case "Pinned": list = list.filter((r) => isReportPinned(reportKeepState(r.id))); break;
    case "Saved": list = list.filter((r) => isReportSaved(reportKeepState(r.id))); break;
    case "24h": list = list.filter((r) => Date.now() / 1000 - r.mtime <= 86400); break;
    default: { const _exhaustive: never = S.reportPill; return _exhaustive; }
  }
  const q = S.reportQ.toLowerCase();
  if (q) list = list.filter((r) => (r.title + " " + r.rel_path).toLowerCase().includes(q));
  return [...list].sort((a, b) => Number(isReportPinned(reportKeepState(b.id))) - Number(isReportPinned(reportKeepState(a.id))));
}
const rawUrl = (r: Report) => `/api/reports/${encodeURIComponent(r.id)}/raw`;
function reportItems() {
  const list = filteredReports();
  return list.map((x) => {
    const keep = reportKeepState(x.id);
    const flags = (isReportPinned(keep) ? `<span class="rflag pin" title="Pinned to top">${I.pin}</span>` : "")
      + (isReportSaved(keep) ? `<span class="rflag save" title="Saved (kept during cleanup)">${icon(I.bookmarkFill, 12)}</span>` : "");
    return `<button class="ritem${x.id === S.reportSel && !isM() ? " on" : ""}" data-report="${esc(x.id)}"><div class="rt"><span class="rt-t">${esc(x.title)}</span>${flags ? `<span class="rflags">${flags}</span>` : ""}</div><div class="rm"><span>${esc(x.root_label)}</span><span>·</span><span>${ago(x.mtime)}</span></div></button>`;
  }).join("") || `<div class="sw-empty">No reports match</div>`;
}
const reportVideosCache = new Map<string, { mtime: number; videos: ReportVideo[] }>();
const reportVideosInflight = new Map<string, Promise<ReportVideo[]>>();
const preparedShareFiles = new Map<string, File>();
const shareBusyUrls = new Set<string>();
const shareReadyUrls = new Set<string>();
let activeShareSheetVideos: ReportVideo[] = [];

function formatVideoSize(bytes: number | null | undefined): string {
  if (bytes == null || bytes <= 0) return "";
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  const mb = bytes / (1024 * 1024);
  return `${mb >= 10 ? mb.toFixed(0) : mb.toFixed(1)} MB`;
}

function getCachedReportVideos(r: Report): ReportVideo[] | null {
  const hit = reportVideosCache.get(r.id);
  return hit && hit.mtime === r.mtime ? hit.videos : null;
}

function ensureReportVideos(r: Report) {
  if (getCachedReportVideos(r) !== null) {
    syncReportVideoButton();
    return;
  }
  const key = `${r.id}:${r.mtime}`;
  if (reportVideosInflight.has(key)) return;
  const req = api<{ videos: ReportVideo[] }>(`/reports/${encodeURIComponent(r.id)}/videos`)
    .then((res) => {
      const videos = Array.isArray(res.videos) ? res.videos : [];
      reportVideosCache.set(r.id, { mtime: r.mtime, videos });
      return videos;
    })
    .catch(() => [])
    .finally(() => {
      reportVideosInflight.delete(key);
      if (S.view === "reports" && S.reportSel === r.id) syncReportVideoButton();
    });
  reportVideosInflight.set(key, req);
}

function shareButtonHtml(videos: ReportVideo[]): string {
  if (!videos.length) return "";
  if (videos.length === 1) {
    const v = videos[0];
    if (shareBusyUrls.has(v.share_url)) {
      return `<button class="btn r-share" data-act="sharevideo" aria-busy="true" disabled>${I.share}Preparing…</button>`;
    }
    if (shareReadyUrls.has(v.share_url)) {
      const f = preparedShareFiles.get(v.share_url);
      const sz = formatVideoSize(f?.size ?? v.size_bytes);
      return `<button class="btn r-share ready" data-act="sharevideo">${I.share}Tap to share${sz ? ` (${esc(sz)} ready)` : " (ready)"}</button>`;
    }
    return `<button class="btn r-share" data-act="sharevideo" title="Share video">${I.share}Share video</button>`;
  }
  return `<button class="btn r-share" data-act="sharevideo" title="Share videos (${videos.length})">${I.share}Share video</button>`;
}

function syncReportVideoButton() {
  const r = S.reports.find((x) => x.id === S.reportSel);
  const slot = $(".rbar .r-share-slot");
  if (slot && r) {
    const videos = getCachedReportVideos(r) ?? [];
    slot.innerHTML = shareButtonHtml(videos);
  }
  if (S.sheet && activeShareSheetVideos.length) {
    for (const v of activeShareSheetVideos) {
      const btn = $<HTMLButtonElement>(`#sheet [data-svideo="${CSS.escape(v.share_url)}"]`);
      if (!btn) continue;
      if (shareBusyUrls.has(v.share_url)) {
        btn.setAttribute("aria-busy", "true");
        btn.disabled = true;
        btn.classList.remove("ready");
        btn.textContent = "Preparing…";
      } else if (shareReadyUrls.has(v.share_url)) {
        const f = preparedShareFiles.get(v.share_url);
        const sz = formatVideoSize(f?.size ?? v.size_bytes);
        btn.removeAttribute("aria-busy");
        btn.disabled = false;
        btn.classList.add("ready");
        btn.textContent = `Tap to share${sz ? ` (${sz} ready)` : " (ready)"}`;
      } else {
        btn.removeAttribute("aria-busy");
        btn.disabled = false;
        btn.classList.remove("ready");
        btn.textContent = "Share";
      }
    }
  }
}

function canNativeShareFile(file: File): boolean {
  try {
    return typeof navigator.share === "function" && typeof navigator.canShare === "function" && navigator.canShare({ files: [file] });
  } catch {
    return false;
  }
}

function triggerBrowserDownload(file: File, filename: string) {
  const url = URL.createObjectURL(file);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function shareVideo(video: ReportVideo) {
  const cachedFile = preparedShareFiles.get(video.share_url);
  if (cachedFile && canNativeShareFile(cachedFile)) {
    // Synchronous call inside click handler preserves iOS user gesture.
    navigator.share({ files: [cachedFile], title: video.label }).then(
      () => {
        shareReadyUrls.delete(video.share_url);
        if (S.sheet) closeAll();
        syncReportVideoButton();
      },
      (err: unknown) => {
        const name = err instanceof Error ? err.name : "";
        if (name !== "AbortError") {
          const msg = err instanceof Error ? err.message : String(err);
          toast("Share failed: " + msg, { err: true });
        }
        syncReportVideoButton();
      },
    );
    return;
  }
  if (shareBusyUrls.has(video.share_url)) return;
  void prepareAndShareVideo(video);
}

async function prepareAndShareVideo(video: ReportVideo) {
  shareBusyUrls.add(video.share_url);
  syncReportVideoButton();
  try {
    const apiPath = video.share_url.startsWith("/api/") ? video.share_url.slice(4) : video.share_url;
    const blob = await apiBlob(apiPath);
    const file = new File([blob], video.filename, { type: "video/mp4" });
    preparedShareFiles.set(video.share_url, file);
    shareBusyUrls.delete(video.share_url);

    if (canNativeShareFile(file)) {
      try {
        await navigator.share({ files: [file], title: video.label });
        shareReadyUrls.delete(video.share_url);
        if (S.sheet) closeAll();
      } catch (err: unknown) {
        const name = err instanceof Error ? err.name : "";
        if (name === "AbortError") {
          shareReadyUrls.delete(video.share_url);
        } else if (name === "NotAllowedError") {
          shareReadyUrls.add(video.share_url);
        } else {
          const msg = err instanceof Error ? err.message : String(err);
          toast("Share failed: " + msg, { err: true });
        }
      }
    } else {
      triggerBrowserDownload(file, video.filename);
      const sz = formatVideoSize(file.size);
      toast(`Saved ${video.filename}${sz ? ` (${sz})` : ""}`);
      if (S.sheet) closeAll();
    }
  } catch (err: unknown) {
    const msg = err instanceof Error ? err.message : String(err);
    toast("Share failed: " + msg, { err: true });
  } finally {
    shareBusyUrls.delete(video.share_url);
    syncReportVideoButton();
  }
}

function openVideoShareSheet(r: Report, videos: ReportVideo[]) {
  closeAll(true);
  S.sheet = true;
  activeShareSheetVideos = videos;
  const rows = videos.map((v) => {
    const sz = formatVideoSize(preparedShareFiles.get(v.share_url)?.size ?? v.size_bytes);
    const ready = shareReadyUrls.has(v.share_url);
    const busy = shareBusyUrls.has(v.share_url);
    const btnText = busy ? "Preparing…" : ready ? `Tap to share${sz ? ` (${sz} ready)` : " (ready)"}` : "Share";
    return `<div class="vrow">
      <div class="vrow-info"><div class="vrow-t">${esc(v.label)}</div>${sz ? `<div class="vrow-m">${esc(sz)}</div>` : ""}</div>
      <div class="vrow-acts">
        <button class="btn primary vrow-share${ready ? " ready" : ""}" data-svideo="${esc(v.share_url)}"${busy ? ' aria-busy="true" disabled' : ""}>${esc(btnText)}</button>
        <a class="btn vrow-save" href="${esc(v.share_url)}" download="${esc(v.filename)}">Save</a>
      </div>
    </div>`;
  }).join("");
  $("#sheet")!.innerHTML = `<div class="grp-s">
    <div class="sh-h"><div class="grab"></div><div class="a">Share video</div><div class="b">${esc(r.title)}</div></div>
    <div class="sh-list">${rows}</div>
  </div><button class="cancel" data-act="close">Cancel</button>`;
  $("#scrim")!.classList.add("on");
  $("#sheet")!.classList.add("on");
}

function syncReportControls() {
  const list = $("#ritems");
  if (list) list.innerHTML = reportItems();
  const r = S.reports.find((x) => x.id === S.reportSel);
  if (!r) return;
  const keep = reportKeepState(r.id);
  const pinned = isReportPinned(keep);
  const saved = isReportSaved(keep);
  const pinBtn = $<HTMLButtonElement>('.rbar [data-act="pin"]');
  if (pinBtn) {
    pinBtn.setAttribute("aria-pressed", String(pinned));
    pinBtn.setAttribute("aria-label", pinned ? "Unpin from top" : "Pin to top");
    pinBtn.title = pinned ? "Unpin from top" : "Pin to top (also kept during cleanup)";
    pinBtn.innerHTML = pinned ? icon(I.pin, 14) : I.pinOff;
  }
  const saveBtn = $<HTMLButtonElement>('.rbar [data-act="savereport"]');
  if (saveBtn) {
    saveBtn.setAttribute("aria-pressed", String(saved));
    saveBtn.setAttribute("aria-label", saved ? "Unsave report" : "Save report");
    saveBtn.title = saved ? "Saved (kept during cleanup) — click to unsave" : "Save report (keep during cleanup)";
    saveBtn.innerHTML = saved ? I.bookmarkFill : I.bookmark;
  }
  ensureReportVideos(r);
}
function setReportWide(on: boolean) {
  S.reportWide = on;
  $("#app")!.classList.toggle("r-wide", on && S.view === "reports");
  setQ("wide", on ? "1" : null);
}
function vReports(): [string, string] {
  if (!S.reportsLoaded) return [`${expandBtn}<span class="title">Reports</span>`, `<div class="boot">Loading…</div>`];
  if (!S.reportSel || !S.reports.some((r) => r.id === S.reportSel)) S.reportSel = filteredReports()[0]?.id ?? S.reports[0]?.id ?? null;
  const r = S.reports.find((x) => x.id === S.reportSel);
  const listHtml = `<div class="rlist">
      <label class="filter">${I.search}<input id="rq" placeholder="Search reports" value="${esc(S.reportQ)}" autocomplete="off" spellcheck="false"></label>
      <div class="rpills">${REPORT_PILLS.map((p) => `<button data-rpill="${p}" class="${p === S.reportPill ? "on" : ""}">${p}</button>`).join("")}</div>
      <div class="ritems" id="ritems">${reportItems()}</div></div>`;
  const keep = r ? reportKeepState(r.id) : "unmarked";
  const pinned = isReportPinned(keep);
  const saved = isReportSaved(keep);
  const prev = r
    ? `<div class="rprev"><div class="rbar">
      <button class="btn ghost desk-only r-back" data-act="rwide" title="Show sidebars (Esc)">${icon(I.back, 14)}Reports</button>
      <span class="mono path desk-only">${esc(r.rel_path)}</span>
      <div class="racts">
        <button class="iconbtn ract" data-act="pin" aria-pressed="${pinned}" aria-label="${pinned ? "Unpin from top" : "Pin to top"}" title="${pinned ? "Unpin from top" : "Pin to top (also kept during cleanup)"}">${pinned ? icon(I.pin, 14) : I.pinOff}</button>
        <button class="iconbtn ract" data-act="savereport" aria-pressed="${saved}" aria-label="${saved ? "Unsave report" : "Save report"}" title="${saved ? "Saved (kept during cleanup) — click to unsave" : "Save report (keep during cleanup)"}">${saved ? I.bookmarkFill : I.bookmark}</button>
        <button class="iconbtn ract" data-act="linknote" aria-label="Copy link" title="Copy link">${I.link}</button>
        <button class="iconbtn ract" data-act="attach" aria-label="Attach to TODO" title="Attach to TODO">${icon(I.todo, 15)}</button>
        <a class="iconbtn ract desk-only" href="${rawUrl(r)}?original=1" download="${esc(r.rel_path.split("/").pop() ?? "report.html")}" aria-label="Download HTML" title="Download HTML">${I.dl}</a>
        <button class="iconbtn ract desk-only r-exp" data-act="rwide" aria-label="Expand" title="Full width (F)">${I.wide}</button>
      </div>
      <span class="r-share-slot">${shareButtonHtml(getCachedReportVideos(r) ?? [])}</span>
      <a class="btn r-open" href="${rawUrl(r)}" target="_blank" rel="noopener">${I.out}Open</a></div>
      <div class="paper-wrap"><iframe class="rframe" title="${esc(r.title)}" src="${rawUrl(r)}" sandbox="allow-scripts allow-popups allow-downloads" allow="fullscreen" allowfullscreen referrerpolicy="no-referrer"></iframe></div></div>`
    : `<div class="rprev"><div class="rempty">No reports found</div></div>`;
  const segM = `<div class="seg" id="mrseg"><button data-mr="list" class="${S.mReport === "list" ? "on" : ""}">List</button><button data-mr="preview" class="${S.mReport === "preview" ? "on" : ""}">Preview</button></div>`;
  const top = isM()
    ? S.mReport === "preview" && r
      ? `<button class="iconbtn" data-mr="list" style="margin-left:-8px" aria-label="Back">${I.back}</button><div class="crumb"><b>${esc(r.title)}</b></div><span class="sp"></span>${segM}`
      : `${mNavBtn}<span class="title">Reports</span><span class="cnum">${S.reports.length}</span><span class="sp"></span>${segM}`
    : `${expandBtn}<span class="title">Reports</span><span style="color:var(--ter);font-size:12.5px;margin-left:2px;font-variant-numeric:tabular-nums">${S.reports.length}</span>`;
  if (isM()) return [top, S.mReport === "preview" && r ? prev : listHtml];
  return [top, `<div class="split">${listHtml}${prev}</div>`];
}

/* ---------- overlays ---------- */
function closeAll(silent = false) {
  closeMenu();
  ["#switcher", "#capture", "#lints", "#sheet", "#scrim"].forEach((s) => $(s)!.classList.remove("on"));
  $("#app")!.classList.remove("m-sb");
  $("#scrim")!.style.background = "";
  const had = S.dialog || S.sheet || S.drawer;
  S.dialog = null; S.sheet = false; S.drawer = false;
  activeShareSheetVideos = [];
  if (!silent && had) { setQ("dialog", null); setQ("sheet", null); }
}
function openDrawer() {
  closeAll(true);
  S.drawer = true;
  $("#scrim")!.classList.add("on");
  $("#app")!.classList.add("m-sb");
}
function open(kind: string, silent = false) {
  closeAll(true);
  S.dialog = kind;
  if (kind === "switcher") {
    $("#scrim")!.classList.add("on"); $("#switcher")!.classList.add("on");
    $<HTMLInputElement>("#swq")!.value = ""; swSel = 0; renderSwitcher();
    setTimeout(() => $<HTMLInputElement>("#swq")!.focus(), 30);
  } else if (kind === "capture") {
    $("#scrim")!.classList.add("on"); $("#capture")!.classList.add("on");
    renderCapture();
    setTimeout(() => $<HTMLInputElement>("#capt")!.focus(), 30);
  } else if (kind === "lints") {
    $("#scrim")!.classList.add("on"); $("#scrim")!.style.background = "transparent";
    renderLints(); $("#lints")!.classList.add("on");
    refreshLints();
  } else { S.dialog = null; return; }
  if (!silent) setQ("dialog", kind);
}
function openSheet(silent = false) {
  if (S.view !== "editor") return;
  closeAll(true);
  S.sheet = true;
  const n = S.byPath.get(S.path);
  const pinned = isPinned(S.path);
  $("#sheet")!.innerHTML = `<div class="grp-s">
    <div class="sh-h"><div class="grab"></div><div class="a">${esc(n?.title ?? stem(S.path))}</div><div class="b">${esc([n?.folder, n ? ago(n.mtime) : ""].filter(Boolean).join(" · "))}</div></div>
    ${pinned ? "" : `<button class="sact" data-sheet="todo">${I.sTodo}Add to TODO<span class="r">${esc(firstLane())}</span></button>`}
    <button class="sact" data-sheet="wikilink">${I.sLink}Copy wikilink</button>
    <button class="sact" data-sheet="outline">${I.sOutline}Toggle outline</button>
    <button class="sact danger" data-sheet="trash">${I.sTrash}Move to trash</button>
  </div><button class="cancel" data-act="close">Cancel</button>`;
  $("#scrim")!.classList.add("on"); $("#sheet")!.classList.add("on");
  if (!silent) setQ("sheet", "actions");
}
function openFolderSheet(n: Note) {
  closeAll(true);
  S.sheet = true;
  const sug = suggestDest(n);
  const fs = folderList();
  const order = sug ? [sug, ...fs.filter((f) => f !== sug)] : fs;
  $("#sheet")!.innerHTML = `<div class="grp-s">
    <div class="sh-h"><div class="grab"></div><div class="a">File to folder</div><div class="b">${esc(n.title)}</div></div>
    <div class="sh-list">${order.length
      ? order.map((f) => `<button class="sact" data-sfolder="${esc(f)}" data-snote="${esc(n.path)}">${esc(f)}${f === sug ? '<span class="r">Suggested</span>' : ""}</button>`).join("")
      : '<div class="sw-empty">No folders</div>'}</div>
  </div><button class="cancel" data-act="close">Cancel</button>`;
  $("#scrim")!.classList.add("on"); $("#sheet")!.classList.add("on");
}

/* switcher */
type SwItem = { n: string; ty: string; p: string; go: () => void; t: number; path?: string };
let swResults: { it: SwItem; html: string }[] = [];
let swSel = 0;
function swItems(): SwItem[] {
  const out: SwItem[] = [];
  for (const n of S.notes) {
    if (hidden(n.path)) continue;
    out.push({ n: n.title, ty: n.is_board || n.path === S.cfg.board_path ? "Board" : n.is_base ? "Base" : "Note", p: n.folder || "/", go: () => openPath(n.path), t: n.mtime, path: n.path });
  }
  (S.board ?? []).forEach((l, li) => l.cards.forEach((c) => out.push({ n: cardBits(c).t, ty: "Card", p: l.name, go: () => { S.lane = li; go("/todo"); }, t: 0 })));
  if (reportsMod()) for (const r of S.reports) out.push({ n: r.title, ty: "Report", p: r.root_label, go: () => { S.reportSel = r.id; S.mReport = "preview"; go("/reports?r=" + encodeURIComponent(r.id)); }, t: r.mtime });
  return out;
}
function fuzzy(q: string, s: string) {
  if (!q) return { score: 0, html: esc(s) };
  const lo = s.toLowerCase();
  let qi = 0, score = 0, last = -2, out = "";
  for (let i = 0; i < s.length; i++) {
    if (qi < q.length && lo[i] === q[qi]) { score += (i === last + 1 ? 3 : 1) + (i === 0 || s[i - 1] === " " ? 2 : 0); last = i; qi++; out += `<mark>${esc(s[i])}</mark>`; }
    else out += esc(s[i]);
  }
  return qi === q.length ? { score, html: out } : null;
}
function renderSwitcher() {
  const raw = $<HTMLInputElement>("#swq")!.value;
  const q = raw.trim().toLowerCase().replace(/\s+/g, " ");
  const items = swItems();
  if (!q) {
    const pins = pinnedNotes();
    const pinPaths = new Set(pins.map((n) => n.path));
    const pinItems: SwItem[] = pins.map((n) => ({
      n: unit(n.title), ty: "Pin", p: n.folder || "", go: () => openPath(n.path), t: n.mtime, path: n.path,
    }));
    const recent = items
      .filter((x) => x.ty !== "Card" && (!x.path || !pinPaths.has(x.path)))
      .sort((a, b) => b.t - a.t)
      .slice(0, Math.max(0, 8 - pinItems.length));
    swResults = [...pinItems, ...recent].map((it) => ({ it, html: esc(it.n) }));
  } else swResults = items.map((it) => ({ it, m: fuzzy(q, it.n) })).filter((x) => x.m).sort((a, b) => b.m!.score - a.m!.score || b.it.t - a.it.t).slice(0, 9).map((x) => ({ it: x.it, html: x.m!.html }));
  swSel = Math.min(swSel, Math.max(0, swResults.length - 1));
  $("#swlist")!.innerHTML = swResults.length
    ? swResults.map((x, i) => `<button class="sw-item${i === swSel ? " on" : ""}" data-sw="${i}"><span class="badge">${x.it.ty}</span><span class="nm">${x.html}</span><span class="pt">${esc(x.it.p)}</span></button>`).join("")
    : `<div class="sw-empty"><kbd>↵</kbd> Capture “${esc(raw)}”</div>`;
}
function swGo(i: number) {
  const x = swResults[i];
  if (!x) return captureFrom($<HTMLInputElement>("#swq")!.value);
  closeAll(true);
  x.it.go();
}
function captureFrom(text: string) {
  S.capDest = { kind: "note" };
  open("capture");
  $<HTMLInputElement>("#capt")!.value = text;
  renderCapture();
}

/* capture */
const sanitize = (t: string) => t.trim().replace(/[/\\\0?*"<>|]/g, "-").trim().replace(/^\.+|\.+$/g, "").slice(0, 120);
function capLanes(): string[] {
  const ls = laneNames().filter((l) => !/file to note/i.test(l));
  return ls.length ? ls : ["Backlog", "TODO", "Done"];
}
function defaultCapDest(): CapDest {
  const ls = capLanes();
  if (S.view === "kanban") {
    const cur = laneNames()[S.lane];
    return { kind: "todo", lane: cur && ls.includes(cur) ? cur : ls[0] };
  }
  const pref = S.cfg.capture_default?.trim();
  if (pref) {
    if (/^note$/i.test(pref)) return { kind: "note" };
    const match = ls.find((l) => l.toLowerCase() === pref.toLowerCase());
    return { kind: "todo", lane: match ?? pref };
  }
  return { kind: "note" };
}
function renderCapture() {
  const lanes = capLanes();
  const curLane = S.capDest.kind === "todo" ? S.capDest.lane : "";
  $("#capseg")!.innerHTML =
    lanes.map((l) => `<button data-clane="${esc(l)}" class="${curLane === l ? "on" : ""}">${esc(l)}</button>`).join("") +
    `<button data-ckind="note" class="${S.capDest.kind === "note" ? "on" : ""}">Note</button>`;
  const title = sanitize($<HTMLInputElement>("#capt")!.value) || "Untitled";
  $("#capnote")!.innerHTML = S.capDest.kind === "note"
    ? `<span class="mono" style="font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(inboxPrefix() + title)}.md</span>`
    : `<span class="mono" style="font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(S.cfg.board_path)} · ${esc(S.capDest.lane)}</span>`;
}
async function saveCapture() {
  const ti = $<HTMLInputElement>("#capt")!, bd = $<HTMLTextAreaElement>("#capd")!;
  const body = bd.value.trim();
  const title = ti.value.trim() || body.split("\n")[0].slice(0, 80).trim();
  if (!title) { ti.focus(); return; }
  const btn = $<HTMLButtonElement>('#capture [data-act="save"]')!;
  btn.setAttribute("aria-busy", "true");
  const dest = S.capDest;
  try {
    const r = await api<{ path: string; kind: string }>("/capture", {
      method: "POST",
      body: { title, body, kind: dest.kind, tags: [], source_url: null, lane: dest.kind === "todo" ? dest.lane : null },
    });
    ti.value = ""; bd.value = "";
    closeAll();
    toast(dest.kind === "todo" ? `Added to ${dest.lane}` : `Saved to ${stem(S.cfg.inbox_folder)}`);
    if (r.kind !== "todo" && S.view === "inbox") S.sel = r.path;
    await refreshAll();
  } catch (e) {
    toast("Capture failed: " + (e as Error).message, { err: true });
  } finally {
    btn.removeAttribute("aria-busy");
  }
}

/* lints */
function renderLints() {
  const items = S.lints;
  $("#lints")!.innerHTML = `<div class="pop-h">Lints<span class="q">${ago(S.lintsAt)}</span></div>
    ${items.length ? items.map((l, i) => `<div class="lint"><span class="dot ${l.severity === "error" ? "bad" : "warn"}"></span><div class="lb"><div class="lt">${esc(l.title)}</div><div class="ld${l.kind === "missing-tag" ? " mono" : ""}"${l.kind === "missing-tag" ? ' style="font-size:11.5px"' : ""}>${esc(l.detail)}</div></div><button class="btn" data-fix="${i}">${esc(l.action || "Open")}</button></div>`).join("") : `<div class="sw-empty">No lints</div>`}`;
}
async function refreshLints() {
  const r = await api<{ items: Lint[] }>("/lints").catch(() => null);
  if (!r) return;
  S.lints = r.items; S.lintsAt = Date.now() / 1000;
  if (S.dialog === "lints") renderLints();
  renderSidebar();
}
function fixLint(i: number) {
  const l = S.lints[i];
  if (!l) return;
  if (l.action === "Run") {
    const m = modsFor("lints")[0];
    closeAll();
    if (m) return runMod(m.id);
    return go("/todo");
  }
  closeAll();
  openPath(l.path);
}

/* mods */
async function runMod(id: string, btn?: HTMLElement) {
  const m = S.mods.find((x) => x.id === id);
  if (!m) return;
  const btns = $$(`[data-mod="${CSS.escape(id)}"]`);
  btns.forEach((b) => b.setAttribute("aria-busy", "true"));
  try {
    const r = await api<{ ok: boolean; stdout: string; stderr: string; exit_code: number | null }>(`/mods/${encodeURIComponent(id)}/run`, { method: "POST", body: {} });
    if (r.ok) toast(`${m.label} · done`);
    else toast(`${m.label} failed${r.stderr ? ": " + r.stderr.split("\n")[0] : r.exit_code != null ? ` (exit ${r.exit_code})` : ""}`, { err: true });
  } catch (e) {
    toast(`${m.label} failed: ${(e as Error).message}`, { err: true });
  } finally {
    btns.forEach((b) => b.removeAttribute("aria-busy"));
    btn?.blur();
  }
}

/* toast */
let toastT: ReturnType<typeof setTimeout> | undefined;
let toastUndo: (() => void | Promise<void>) | null = null;
function toast(msg: string, o: { err?: boolean; undo?: () => void | Promise<void> } = {}) {
  const t = $("#toast")!;
  toastUndo = o.undo ?? null;
  t.innerHTML = `<span class="dot"></span><span class="msg">${esc(msg)}</span>${o.undo ? '<button data-act="undo">Undo</button>' : ""}`;
  t.classList.add("on");
  t.classList.toggle("u", !!o.undo);
  t.classList.toggle("err", !!o.err);
  t.setAttribute("role", o.err ? "alert" : "status");
  clearTimeout(toastT);
  toastT = setTimeout(() => t.classList.remove("on"), o.err ? 4200 : 2600);
}
function copy(text: string, msg: string) {
  try { navigator.clipboard?.writeText(text).catch(() => {}); } catch { /* insecure context */ }
  toast(msg);
}

/* lightbox */
let lbSrc: HTMLElement | null = null;
const lbOpen = () => $("#lbx")!.classList.contains("on");
function openLb(src: HTMLElement) {
  lbSrc = src;
  const lb = $("#lbx")!, box = $("#lbxi")!;
  box.innerHTML = `<img src="${esc(src.dataset.zoom!)}" alt="">${src.dataset.cap ? `<div class="lbx-c">${esc(src.dataset.cap)}</div>` : ""}`;
  lb.classList.add("on");
  const a = src.getBoundingClientRect(), b = box.getBoundingClientRect();
  box.style.transition = "none";
  box.style.transform = `translate(${a.left + a.width / 2 - (b.left + b.width / 2)}px,${a.top + a.height / 2 - (b.top + b.height / 2)}px) scale(${a.width / b.width})`;
  box.getBoundingClientRect();
  box.style.transition = ""; box.style.transform = "";
}
function closeLb() {
  const box = $("#lbxi")!;
  if (lbSrc?.isConnected) {
    const a = lbSrc.getBoundingClientRect(), b = box.getBoundingClientRect();
    box.style.transform = `translate(${a.left + a.width / 2 - (b.left + b.width / 2)}px,${a.top + a.height / 2 - (b.top + b.height / 2)}px) scale(${a.width / b.width})`;
  }
  $("#lbx")!.classList.remove("on");
  setTimeout(() => { box.style.transform = ""; }, 320);
}

/* ---------- live reload ---------- */
const busy = () => !!(drag?.ghost || $(".md.editing") || $("#newtask") || menuFor || saving.size);
function flushDirty() {
  if (S.dirty && !busy()) softRender();
}
function softRender() {
  S.dirty = false;
  renderSidebar();
  if (S.view === "inbox") {
    if (isM()) { setHtml($("#mcards"), mCards()); return; }
    const before = S.sel;
    fixSel();
    setHtml($("#ilist"), inboxList());
    const d = before === S.sel && S.sel ? S.docs.get(S.sel) : null;
    const meta = S.sel ? S.byPath.get(S.sel) : null;
    if (!d || !meta || d.sha !== meta.sha256 || !$("#pane .md")) { $("#pane")!.innerHTML = inboxPane(); ensurePane(); }
    else $("#pane .nv span") && ($("#pane .nv span")!.textContent = `${inboxNotes().indexOf(meta) + 1} / ${inboxNotes().length}`);
  } else if (S.view === "editor") {
    const d = S.docs.get(S.path), meta = S.byPath.get(S.path);
    if (!meta) return; // deleted or moved elsewhere: keep what is on screen
    const crumb = $("#top .crumb b");
    if (crumb) crumb.textContent = meta.title;
    document.title = titleFor();
    if (!d || d.sha !== meta.sha256) ensureEditor();
  } else if (S.view === "reports") {
    if ($("#ritems") || $(".rbar")) syncReportControls(); else render();
    if (S.dialog === "lints") renderLints();
  } else {
    const f = document.activeElement as HTMLInputElement | null;
    const id = f && f.id && $("#view")!.contains(f) ? f.id : null;
    const pos = id ? f!.selectionStart : null;
    render();
    if (id) { const n = $<HTMLInputElement>("#" + id); n?.focus(); if (pos != null) n?.setSelectionRange(pos, pos); }
  }
}
async function refreshAll() {
  const index = await api<{ notes: Note[]; bases: string[] }>("/index?view=list").catch(() => null);
  if (!index) return;
  setIndex(index.notes, index.bases);
  S.dirty = true;
  flushDirty();
  await loadRest();
}
let refreshT: ReturnType<typeof setTimeout> | undefined;
const scheduleRefresh = () => { clearTimeout(refreshT); refreshT = setTimeout(refreshAll, 120); };
let wsDelay = 1000;
function connectWs() {
  const ws = new WebSocket((location.protocol === "https:" ? "wss://" : "ws://") + location.host + "/api/ws");
  let opened = false;
  ws.onopen = () => { if (wsDelay > 1000) scheduleRefresh(); opened = true; wsDelay = 1000; };
  ws.onmessage = (ev) => {
    try { if (JSON.parse(String(ev.data)).type === "vault_changed") scheduleRefresh(); } catch { /* ignore */ }
  };
  ws.onclose = () => {
    if (!opened) wsDelay = Math.min(wsDelay * 2, 15000);
    else wsDelay = 2000;
    setTimeout(connectWs, wsDelay);
  };
}
document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible" && S.loaded) scheduleRefresh(); });

/* ---------- events ---------- */
document.addEventListener("click", (e) => {
  if (swallowClick) { swallowClick = false; e.preventDefault(); return; }
  const tg = e.target as HTMLElement;
  const z = tg.closest<HTMLElement>("[data-zoom]"); if (z) return openLb(z);
  const rt = tg.closest<HTMLElement>("[data-rate]");
  if (rt) { const v = rt.closest("figure")?.querySelector("video"); if (v) v.playbackRate = +rt.dataset.rate!; return; }
  const tri = tg.closest<HTMLElement>("[data-tri]");
  if (tri) return void triage(tri.closest<HTMLElement>("[data-pick]")?.dataset.pick ?? (S.view === "editor" ? S.path : S.sel), tri.dataset.tri!, tri);
  const st = tg.closest<HTMLElement>("[data-step]"); if (st) return step(+st.dataset.step!);
  const pk = tg.closest<HTMLElement>("[data-pick]");
  if (pk && !tg.closest(".pane")) return pick(pk.dataset.pick!);
  const broken = tg.closest<HTMLElement>("[data-broken]");
  if (broken) { e.preventDefault(); return captureFrom(broken.dataset.broken!); }
  const chk = tg.closest<HTMLElement>("[data-chk]");
  if (chk) return toggleCheck(chk);
  const editMd = tg.closest(DOC_CONTROLS + ",.ed") ? null : tg.closest<HTMLElement>(".md:not(.editing) .blk") ?? docArea(tg)?.querySelector<HTMLElement>(".md:not(.editing)");
  if (editMd) {
    const placement: EditPlacement | undefined =
      editMd.dataset.b !== undefined
        ? undefined
        : e.clientY < editMd.getBoundingClientRect().top
          ? { kind: "start" }
          : { kind: "end" };
    return void (hasTextSelection() || startEdit(editMd, placement));
  }
  const opn = tg.closest(".cmore") ? null : tg.closest<HTMLElement>("[data-open]");
  if (opn) return openPath(opn.dataset.open!);
  const row = tg.closest<HTMLElement>("tr[data-row]"); if (row?.dataset.row) return openPath(row.dataset.row);
  const a = tg.closest<HTMLElement>("[data-act],[data-fold],[data-lane],[data-itab],[data-rpill],[data-report],[data-mr],[data-sw],[data-fix],[data-sheet],[data-sfolder],[data-svideo],[data-more],[data-cm],[data-mod],[data-head],#capseg button");
  if (menuFor && !(a && (a.dataset.more || a.dataset.cm))) closeMenu();
  if (!a) {
    const link = tg.closest<HTMLAnchorElement>("a[href^='/']");
    if (link && !link.target && !link.hasAttribute("download") && !e.metaKey && !e.ctrlKey && !e.shiftKey && !link.getAttribute("href")!.startsWith("/api/")) {
      e.preventDefault();
      go(link.getAttribute("href")!);
    }
    return;
  }
  const d = a.dataset;
  if (a.closest("#capseg")) { S.capDest = d.clane ? { kind: "todo", lane: d.clane } : { kind: "note" }; renderCapture(); return; }
  if (d.fold) { S.folders[d.fold] = a.classList.contains("closed"); store.set("folders", S.folders); renderTree(); return; }
  if (d.more) { openCardMenu(a); return; }
  if (d.cm) { cardAction(a); return; }
  if (d.mod) { runMod(d.mod, a); return; }
  if (d.head) { const h = $$(".doc .md h2,.doc .md h3,.doc .md h4").find((x) => x.textContent === d.head); h?.scrollIntoView({ behavior: "smooth", block: "start" }); return; }
  if (d.act === "addtask") { e.preventDefault(); startAdd(+d.lane!); return; }
  if (d.lane && a.closest(".lanes")) { S.lane = +d.lane; S.adding = null; setQ("lane", laneNames()[S.lane]); render(); return; }
  if (d.itab) { S.baseView = d.itab; setQ("view", d.itab); render(); return; }
  if (d.rpill && isReportPill(d.rpill)) { S.reportPill = d.rpill; render(); return; }
  if (d.report) { S.reportSel = d.report; S.mReport = "preview"; setQ("r", d.report); render(isM()); return; }
  if (d.mr) { S.mReport = d.mr as "list" | "preview"; render(true); return; }
  if (d.sw) { swGo(+d.sw); return; }
  if (d.fix) { fixLint(+d.fix); return; }
  if (d.sheet) { const k = d.sheet; closeAll(); noteAction(k); return; }
  if (d.sfolder) { const n = S.byPath.get(d.snote ?? ""); closeAll(); if (n) fileTo(n, d.sfolder); return; }
  if (d.svideo) { const v = activeShareSheetVideos.find((x) => x.share_url === d.svideo); if (v) shareVideo(v); return; }
  const rep = S.reports.find((x) => x.id === S.reportSel);
  switch (d.act) {
    case "collapse":
      if (isM()) { closeAll(); break; }
      $("#app")!.classList.toggle("collapsed");
      store.set("collapsed", $("#app")!.classList.contains("collapsed"));
      break;
    case "mnav": openDrawer(); break;
    case "switcher": e.preventDefault(); open("switcher"); break;
    case "capture":
      e.preventDefault();
      if (S.view === "kanban" && a.classList.contains("fab")) { startAdd(S.lane); break; }
      S.capDest = defaultCapDest();
      open("capture");
      break;
    case "lints": open("lints"); break;
    case "close": closeAll(); break;
    case "undo": if (toastUndo) { const u = toastUndo; toastUndo = null; $("#toast")!.classList.remove("on"); Promise.resolve(u()).catch((err) => toast("Undo failed: " + err.message, { err: true })); } break;
    case "save": saveCapture(); break;
    case "doneedit": $<HTMLTextAreaElement>(".md.editing textarea")?.blur(); break;
    case "back": if (history.length > 1) history.back(); else go("/inbox"); break;
    case "copylink": {
      const target = S.view === "inbox" ? S.sel : S.path;
      if (target) copy(location.origin + "/note/" + encodePath(target), "Link copied");
      break;
    }
    case "copycode": copy(a.closest(".block")?.querySelector("pre")?.innerText ?? "", "Code copied"); break;
    case "addtodo": { const n = S.byPath.get(S.path); if (n) addToTodo(n, false); break; }
    case "more": if (isM()) openSheet(); else openNoteMenu(a); break;
    case "pin":
      if (rep) {
        const nextPinned = !S.pins.has(rep.id);
        if (nextPinned) S.pins.add(rep.id); else S.pins.delete(rep.id);
        store.set("pins", [...S.pins]);
        syncReportControls();
        api<{ id: string; pinned: boolean; pins: PinnedReport[] }>(`/reports/${encodeURIComponent(rep.id)}/pin`, { method: "POST", body: { pinned: nextPinned } })
          .then((res) => {
            applyServerPins(res.pins);
            rep.pinned = res.pinned;
            syncReportControls();
            toast(nextPinned ? "Pinned to top" : "Unpinned");
          }, (err) => {
            if (nextPinned) S.pins.delete(rep.id); else S.pins.add(rep.id);
            store.set("pins", [...S.pins]);
            syncReportControls();
            toast("Pin failed: " + err.message, { err: true });
          });
      }
      break;
    case "savereport":
      if (rep) {
        const nextSaved = !S.saved.has(rep.id);
        if (nextSaved) S.saved.add(rep.id); else S.saved.delete(rep.id);
        syncReportControls();
        api<{ id: string; saved: boolean; saved_reports: SavedReport[] }>(`/reports/${encodeURIComponent(rep.id)}/save`, { method: "POST", body: { saved: nextSaved } })
          .then((res) => {
            S.saved = new Set(res.saved_reports.map((s) => s.id));
            rep.saved = res.saved;
            syncReportControls();
            toast(nextSaved ? "Saved — kept during cleanup" : "Removed from saved");
          }, (err) => {
            if (nextSaved) S.saved.delete(rep.id); else S.saved.add(rep.id);
            syncReportControls();
            toast("Save failed: " + err.message, { err: true });
          });
      }
      break;
    case "rwide": setReportWide(!S.reportWide); break;
    case "sharevideo":
      if (rep) {
        const videos = getCachedReportVideos(rep) ?? [];
        if (videos.length === 1) shareVideo(videos[0]);
        else if (videos.length > 1) openVideoShareSheet(rep, videos);
      }
      break;
    case "linknote": if (rep) copy(`[${rep.title}](${rawUrl(rep)})`, "Link copied"); break;
    case "attach":
      if (rep) api<{ lanes: Lane[]; path?: string }>("/board/add", { method: "POST", body: { lane: firstLane(), title: `[${rep.title}](${rawUrl(rep)})`, create_note: true } })
        .then((r) => { S.board = r.lanes; void refreshAll(); toast(`Attached to ${firstLane()}`); }, (err) => toast("Attach failed: " + err.message, { err: true }));
      break;
  }
});
function toggleCheck(chk: HTMLElement) {
  const blk = chk.closest<HTMLElement>(".blk");
  const path = blk?.closest<HTMLElement>(".md")?.dataset.doc;
  const d = path ? S.docs.get(path) : null;
  if (!blk || !path || !d) return;
  const b = parseDoc(d.content).blocks[+blk.dataset.b!];
  if (!b) return;
  const on = !chk.classList.contains("on");
  chk.classList.toggle("on", on);
  chk.nextElementSibling?.classList.toggle("done-t", on);
  const base = d.content;
  const src = toggleTask(b.src, +chk.dataset.chk!, on);
  d.content = base.slice(0, b.start) + src + base.slice(b.end);
  saveNote(path, d.content, base);
}
$("#scrim")!.addEventListener("click", () => closeAll());
$("#lbx")!.addEventListener("click", closeLb);
document.addEventListener("ratechange", (e) => {
  const v = e.target as HTMLVideoElement;
  const fig = v.closest?.("figure");
  if (!fig) return;
  $$<HTMLElement>("[data-rate]", fig).forEach((b) => { const on = +b.dataset.rate! === v.playbackRate; b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); });
}, true);
document.addEventListener("input", (e) => {
  const t = e.target as HTMLInputElement;
  if (t.id === "swq") { swSel = 0; renderSwitcher(); }
  if (t.id === "iq") { S.inboxQ = t.value; refreshInbox(!isM()); }
  if (t.id === "capt") renderCapture();
  if (t.id === "bq" || t.id === "rq") {
    if (t.id === "bq") S.baseQ = t.value; else S.reportQ = t.value;
    if (t.id === "rq") { $("#ritems")!.innerHTML = reportItems(); return; }
    const pos = t.selectionStart; render(); const n = $<HTMLInputElement>("#" + t.id)!; n.focus(); n.setSelectionRange(pos, pos);
  }
});
document.addEventListener("focusout", () => setTimeout(flushDirty, 0));
document.addEventListener("keydown", (e) => {
  const mod = e.metaKey || e.ctrlKey;
  const k = e.key.toLowerCase();
  const t = e.target as HTMLElement;
  if (mod && k === "s") {
    e.preventDefault();
    if (flushEdit) flushEdit();
    else if (S.dialog === "capture") saveCapture();
    return;
  }
  if (mod && (k === "p" || k === "k")) { e.preventDefault(); S.dialog === "switcher" ? closeAll() : open("switcher"); return; }
  if (e.key === "Escape" && lbOpen()) { closeLb(); return; }
  if (t.matches?.(".ed textarea")) {
    if (e.key === "Escape" || (e.key === "Enter" && mod)) { e.preventDefault(); t.blur(); }
    return;
  }
  if (t.id === "newtask") {
    const inp = t as HTMLInputElement;
    if (e.key === "Enter" && !e.isComposing && inp.value.trim()) {
      e.preventDefault();
      if (addingCard) return;
      const v = inp.value.trim();
      inp.value = "";
      addCard(S.adding ?? 0, v);
    }
    if (e.key === "Escape") { S.adding = null; render(); }
    return;
  }
  if (e.key === "Escape") {
    if (menuFor) { closeMenu(); return; }
    if (S.dialog || S.sheet || S.drawer) { closeAll(); return; }
    if (S.view === "reports" && S.reportWide) { setReportWide(false); return; }
    if (t.id === "iq") { t.blur(); return; }
    return;
  }
  if (S.dialog === "switcher") {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      swSel = (swSel + (e.key === "ArrowDown" ? 1 : -1) + swResults.length) % Math.max(1, swResults.length);
      renderSwitcher();
      $(".sw-item.on")?.scrollIntoView({ block: "nearest" });
    }
    if (e.key === "Enter") { e.preventDefault(); if (mod) captureFrom($<HTMLInputElement>("#swq")!.value); else swGo(swSel); }
    return;
  }
  if (S.dialog === "capture" && mod && e.key === "Enter") { e.preventDefault(); saveCapture(); return; }
  const typing = /INPUT|TEXTAREA|SELECT/.test(document.activeElement?.tagName || "") || (document.activeElement as HTMLElement)?.isContentEditable;
  if (typing || mod || e.altKey || S.dialog) return;
  if (k === "c") { e.preventDefault(); S.capDest = defaultCapDest(); open("capture"); return; }
  if (S.view === "reports" && !isM() && k === "f") { e.preventDefault(); setReportWide(!S.reportWide); return; }
  if (S.view === "inbox" && !isM()) {
    if (k === "/") { e.preventDefault(); $<HTMLInputElement>("#iq")?.focus(); return; }
    if (k === "j" || k === "arrowdown") { e.preventDefault(); return step(1); }
    if (k === "k" || k === "arrowup") { e.preventDefault(); return step(-1); }
    if (k === "e" || k === "enter") { e.preventDefault(); return startEdit($(".pane .blk:not(.emb)")); }
    if (k === "o" && S.sel) { e.preventDefault(); return openPath(S.sel); }
    if (k === "z" && toastUndo) { $<HTMLElement>("[data-act=undo]")?.click(); return; }
    const map: Record<string, string> = { t: "todo", i: "idea", f: "file", backspace: "trash", delete: "trash" };
    if (map[k] && S.sel) { e.preventDefault(); return void triage(S.sel, map[k], $<HTMLElement>(`[data-tri="${map[k]}"]`) ?? undefined); }
  }
});
window.addEventListener("popstate", route);
window.addEventListener("resize", closeMenu);
document.addEventListener("scroll", (e) => { if (!(e.target as HTMLElement).closest?.("#cmenu")) closeMenu(); }, true);
let wasM = isM();
window.addEventListener("resize", () => { const m = isM(); if (m !== wasM) { wasM = m; if (!m && S.drawer) closeAll(true); render(); } });

/* ---------- boot ---------- */
async function boot() {
  if (store.get("collapsed", false)) $("#app")!.classList.add("collapsed");
  if (location.pathname === "/" || location.pathname === "/index.html") history.replaceState(null, "", "/inbox" + location.search);
  try {
    await loadAll();
  } catch (e) {
    $("#view")!.innerHTML = `<div class="izero"><b>Cannot reach the vault server</b>${esc((e as Error).message)}</div>`;
    setTimeout(boot, 3000);
    return;
  }
  S.loaded = true;
  route();
  loadRest();
  connectWs();
}
boot();
