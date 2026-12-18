// Markdown parsing and rendering for click-to-edit blocks.
// A note splits into blocks at blank lines (fenced code stays one block).
// Each block keeps its source range, so an edit replaces only its own text.

export type Block = { start: number; end: number; src: string; emb: boolean };
export type Doc = { fmEnd: number; blocks: Block[] };
export type EditPlacement =
  | { kind: "start" }
  | { kind: "end" }
  | { kind: "block"; index: number }
  | { kind: "new_paragraph" };

export function splitDocBody(content: string) {
  const fmEnd = frontmatterEnd(content);
  const body = content.slice(fmEnd).replace(/^\n+/, "");
  const leadN = content.slice(fmEnd).length - body.length;
  return { fmEnd, leadN, prefix: content.slice(0, fmEnd + leadN), body };
}

/** Initial textarea content and caret offset for entering whole-document edit mode. */
export function resolveEditBuffer(
  content: string,
  placement: EditPlacement,
): { value: string; caret: number } {
  const { fmEnd, leadN, body: bodySrc } = splitDocBody(content);
  switch (placement.kind) {
    case "start":
      return { value: bodySrc, caret: 0 };
    case "end":
      return { value: bodySrc, caret: bodySrc.length };
    case "block": {
      const b = parseDoc(content).blocks[placement.index];
      const caret = b ? Math.max(0, Math.min(bodySrc.length, b.end - fmEnd - leadN)) : bodySrc.length;
      return { value: bodySrc, caret };
    }
    case "new_paragraph": {
      const value = bodySrc.trim() ? bodySrc.replace(/(?:\r?\n)*$/, "\n\n") : bodySrc;
      return { value, caret: value.length };
    }
    default: {
      const _exhaustive: never = placement;
      return _exhaustive;
    }
  }
}

export interface Ctx {
  resolve(target: string): string | null; // wikilink target -> vault path or null
  asset(target: string, wiki: boolean): string; // embed target -> URL
}

export const esc = (s: string) =>
  String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

const IMG = /\.(png|jpe?g|gif|webp|svg|avif|bmp)$/i;
const VID = /\.(mp4|webm|mov|m4v|ogv)$/i;
export const isImg = (s: string) => IMG.test(s.split("|")[0].split("#")[0].trim());
export const isVid = (s: string) => VID.test(s.split("|")[0].split("#")[0].trim());

export function frontmatterEnd(content: string): number {
  if (!content.startsWith("---\n") && !content.startsWith("---\r\n")) return 0;
  const m = /\r?\n---[ \t]*(\r?\n|$)/.exec(content.slice(3));
  return m ? 3 + m.index + m[0].length : 0;
}

const EMBED_LINE = /^\s*(!\[\[[^\]]+\]\]|!\[[^\]]*\]\([^)]+\))\s*$/;

export function parseDoc(content: string): Doc {
  const fmEnd = frontmatterEnd(content);
  const blocks: Block[] = [];
  let i = fmEnd;
  const n = content.length;
  let start = -1;
  let fence: string | null = null;
  const push = (end: number) => {
    if (start < 0) return;
    let e = end;
    while (e > start && /\s/.test(content[e - 1])) e--;
    const src = content.slice(start, e);
    // Keep a leading ATX H1 as its own block even when body lines follow without a blank line,
    // so the renderer never emits a duplicate <h1> above the editor document.
    if (blocks.length === 0) {
      const nl = src.indexOf("\n");
      if (nl > 0 && /^#\s+\S/.test(src.slice(0, nl))) {
        let h1End = start + nl;
        while (h1End > start && /\s/.test(content[h1End - 1])) h1End--;
        blocks.push({ start, end: h1End, src: content.slice(start, h1End), emb: false });
        let restStart = start + nl + 1;
        while (restStart < e && (content[restStart] === "\n" || content[restStart] === "\r")) restStart++;
        if (restStart < e) {
          const restSrc = content.slice(restStart, e);
          const restLines = restSrc.split("\n");
          blocks.push({ start: restStart, end: e, src: restSrc, emb: restLines.every((l) => EMBED_LINE.test(l)) });
        }
        start = -1;
        return;
      }
    }
    const lines = src.split("\n");
    blocks.push({ start, end: e, src, emb: lines.every((l) => EMBED_LINE.test(l)) });
    start = -1;
  };
  while (i < n) {
    let j = content.indexOf("\n", i);
    if (j < 0) j = n;
    const line = content.slice(i, j);
    const fm = /^\s*(```+|~~~+)/.exec(line);
    if (fence) {
      if (fm && fm[1][0] === fence[0] && fm[1].length >= fence.length && line.trim() === fm[1]) {
        fence = null;
      }
    } else if (fm) {
      if (start < 0) start = i;
      fence = fm[1];
    } else if (line.trim() === "") {
      push(i);
    } else if (start < 0) {
      start = i;
    }
    i = j + 1;
  }
  push(n);
  return { fmEnd, blocks };
}

/* ---------- inline ---------- */

export function inline(s: string, ctx: Ctx): string {
  const slots: string[] = [];
  const keep = (h: string) => `\u0000${slots.push(h) - 1}\u0000`;
  let t = s
    .replace(/`([^`]+)`/g, (_, c) => keep(`<code class="i">${esc(c)}</code>`))
    .replace(/!\[\[([^\]]+)\]\]/g, (_, n) => keep(isImg(n) ? `<img class="inl" src="${esc(ctx.asset(n, true))}" alt="">` : wl(n, ctx)))
    .replace(/\[\[([^\]]+)\]\]/g, (_, n) => keep(wl(n, ctx)))
    .replace(/!\[([^\]]*)\]\(([^)\s]+)[^)]*\)/g, (_, a, u) => keep(`<img class="inl" src="${esc(ctx.asset(u, false))}" alt="${esc(a)}">`))
    .replace(/\[([^\]]+)\]\(([^)\s]+)[^)]*\)/g, (_, a, u) => keep(link(u, a)))
    .replace(/\bhttps?:\/\/[^\s<>()]+[^\s<>().,;:!?'"]/g, (u) => keep(link(u, u)));
  t = esc(t)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/__([^_]+)__/g, "<strong>$1</strong>")
    .replace(/(^|[^*\w])\*([^*\s][^*]*?)\*(?!\w)/g, "$1<em>$2</em>")
    .replace(/(^|[^_\w])_([^_\s][^_]*?)_(?!\w)/g, "$1<em>$2</em>")
    .replace(/~~([^~]+)~~/g, "<del>$1</del>")
    .replace(/==([^=]+)==/g, "<mark>$1</mark>")
    .replace(/(^|[\s(])#([A-Za-z][\w/-]*)/g, '$1<span class="tagi">#$2</span>');
  return t.replace(/\u0000(\d+)\u0000/g, (_, k) => slots[+k]);
}

function link(u: string, label: string) {
  const safe = /^(https?:|mailto:|\/|#)/i.test(u) ? u : "#";
  return `<a class="ext" href="${esc(safe)}" target="_blank" rel="noopener noreferrer">${esc(label)}</a>`;
}

function wl(inner: string, ctx: Ctx) {
  const [rawTarget, alias] = inner.split("|");
  const target = rawTarget.split("#")[0].trim();
  const label = (alias ?? rawTarget).trim();
  const path = target ? ctx.resolve(target) : null;
  if (path) return `<a class="wl" href="/note/${encodePath(path)}" data-link="${esc(path)}">${esc(label)}</a>`;
  return `<a class="wl broken" href="#" data-broken="${esc(target)}" title="Unresolved wikilink">${esc(label)}</a>`;
}

export const encodePath = (p: string) => p.split("/").map(encodeURIComponent).join("/");

/* ---------- blocks ---------- */

const CHECK = '<svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2"><path d="m2.5 6.2 2.3 2.3 4.7-5"/></svg>';

export const speedSel = () =>
  `<div class="speed"><div class="seg" role="group" aria-label="Playback speed">${[0.5, 1, 1.5, 2]
    .map((r) => `<button data-rate="${r}" class="${r === 1 ? "on" : ""}" aria-pressed="${r === 1}">${r}×</button>`)
    .join("")}</div></div>`;

function embed(line: string, ctx: Ctx, compact: boolean): string {
  let target: string, wiki: boolean, cap: string;
  const w = /!\[\[([^\]]+)\]\]/.exec(line);
  if (w) {
    const [t, a] = w[1].split("|");
    target = t.trim(); wiki = true; cap = (a && !/^\d+(x\d+)?$/.test(a.trim()) ? a : t.split("/").pop()!).trim();
  } else {
    const m = /!\[([^\]]*)\]\(([^)\s]+)/.exec(line)!;
    target = m[2]; wiki = false; cap = m[1] || m[2].split("/").pop()!;
  }
  const url = esc(ctx.asset(target, wiki));
  if (isVid(target))
    return `<figure class="fig"><video src="${url}" controls preload="metadata" playsinline></video><figcaption><span>${esc(cap)}</span>${speedSel()}</figcaption></figure>`;
  if (isImg(target) || !wiki)
    return `<figure class="fig"><button class="art" data-zoom="${url}" data-cap="${esc(cap)}" aria-label="Open image"><img src="${url}" alt="${esc(cap)}" loading="lazy"></button>${compact ? "" : `<figcaption><span>${esc(cap)}</span></figcaption>`}</figure>`;
  // Note embed: show as a link.
  return `<p>${wl(w![1], ctx)}</p>`;
}

export function renderEmbeds(src: string, ctx: Ctx): string {
  const lines = src.split("\n").filter((l) => l.trim());
  if (lines.length > 1) return `<div class="gal">${lines.map((l) => embed(l, ctx, true)).join("")}</div>`;
  return embed(lines[0], ctx, false);
}

export function renderBlock(src: string, ctx: Ctx): string {
  const fence = /^\s*(```+|~~~+)\s*([\w+-]*)[^\n]*\n?([\s\S]*?)(?:\n\s*\1\s*)?$/.exec(src);
  if (fence && /^\s*(```|~~~)/.test(src)) {
    const lang = fence[2] || "code";
    return `<div class="block"><div class="bhead"><span>${esc(lang)}</span><span class="sp"></span><button data-act="copycode">Copy</button></div><pre><code>${esc(fence[3])}</code></pre></div>`;
  }
  const lines = src.split("\n");
  let h = "";
  let para: string[] = [];
  const flushP = () => {
    if (para.length) h += `<p>${para.map((l) => inline(l, ctx)).join("<br>")}</p>`;
    para = [];
  };
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    let m: RegExpExecArray | null;
    if ((m = /^(#{1,6})\s+(.*)$/.exec(l))) {
      flushP();
      const lv = m[1].length;
      h += `<h${lv}>${inline(m[2].replace(/\s+#+\s*$/, ""), ctx)}</h${lv}>`;
      i++;
    } else if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(l)) {
      flushP(); h += "<hr>"; i++;
    } else if (/^\s*>/.test(l)) {
      flushP();
      const q: string[] = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) q.push(lines[i++].replace(/^\s*>\s?/, ""));
      h += `<blockquote>${renderBlock(q.join("\n"), ctx)}</blockquote>`;
    } else if (/^\s*\|.*\|\s*$/.test(l) && i + 1 < lines.length && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1])) {
      flushP();
      const row = (r: string) => r.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
      const head = row(l);
      i += 2;
      const body: string[][] = [];
      while (i < lines.length && /^\s*\|/.test(lines[i])) body.push(row(lines[i++]));
      h += `<div class="tbl"><table><thead><tr>${head.map((c) => `<th>${inline(c, ctx)}</th>`).join("")}</tr></thead><tbody>${body
        .map((r) => `<tr>${r.map((c) => `<td>${inline(c, ctx)}</td>`).join("")}</tr>`)
        .join("")}</tbody></table></div>`;
    } else if (/^\s*([-*+]|\d+[.)])\s+/.test(l)) {
      flushP();
      const items: string[] = [];
      while (i < lines.length && lines[i].trim() !== "" && (/^\s*([-*+]|\d+[.)])\s+/.test(lines[i]) || /^\s{2,}\S/.test(lines[i]))) items.push(lines[i++]);
      h += renderList(items, ctx);
    } else if (EMBED_LINE.test(l)) {
      flushP(); h += renderEmbeds(l, ctx); i++;
    } else {
      para.push(l); i++;
    }
  }
  flushP();
  return h;
}

let taskSeq = 0;
function renderList(lines: string[], ctx: Ctx): string {
  type Item = { indent: number; ordered: boolean; text: string; kids: string[] };
  const items: Item[] = [];
  for (const l of lines) {
    const m = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/.exec(l);
    if (m && (items.length === 0 || m[1].replace(/\t/g, "  ").length <= items[0].indent)) {
      items.push({ indent: m[1].replace(/\t/g, "  ").length, ordered: /\d/.test(m[2]), text: m[3], kids: [] });
    } else if (items.length) {
      items[items.length - 1].kids.push(l);
    }
  }
  if (!items.length) return "";
  const allTasks = items.every((it) => /^\[[ xX]\]\s/.test(it.text));
  const tag = items[0].ordered ? "ol" : "ul";
  const lis = items
    .map((it) => {
      const t = /^\[([ xX])\]\s+(.*)$/.exec(it.text);
      const idx = t ? taskSeq++ : -1; // source order: parent before its children
      const sub = it.kids.length ? renderList(dedent(it.kids), ctx) : "";
      if (t) {
        const on = t[1] !== " ";
        return `<li><button class="chk${on ? " on" : ""}" data-chk="${idx}" aria-label="Done">${CHECK}</button><span${on ? ' class="done-t"' : ""}>${inline(t[2], ctx)}${sub}</span></li>`;
      }
      return `<li>${inline(it.text, ctx)}${sub}</li>`;
    })
    .join("");
  return `<${tag}${allTasks ? ' class="tasks"' : ""}>${lis}</${tag}>`;
}

function dedent(lines: string[]) {
  const min = Math.min(...lines.filter((l) => l.trim()).map((l) => /^\s*/.exec(l.replace(/\t/g, "  "))![0].length));
  return lines.map((l) => l.replace(/\t/g, "  ").slice(min));
}

/** Toggle the n-th task checkbox (in source order) inside a block's Markdown. */
export function toggleTask(src: string, n: number, on: boolean): string {
  let k = -1;
  return src
    .split("\n")
    .map((l) => (/^\s*([-*+]|\d+[.)])\s+\[[ xX]\]\s/.test(l) && ++k === n ? l.replace(/\[[ xX]\]/, on ? "[x]" : "[ ]") : l))
    .join("\n");
}

export function resetTaskSeq() {
  taskSeq = 0;
}

/** Syntax tint for the edit overlay. Same text as the textarea, so caret and glyphs line up. */
export function hl(src: string): string {
  return (
    esc(src)
      .split("\n")
      .map((l) => {
        let m = l.match(/^(#{1,6} )(.*)$/);
        if (m) return `<span class="mk">${m[1]}</span><span class="hd">${m[2]}</span>`;
        m = l.match(/^(\s*(?:[-*+]|\d+[.)]) (?:\[[ xX]\] )?)(.*)$/);
        const pre = m ? `<span class="mk">${m[1]}</span>` : "";
        const body = m ? m[2] : l;
        return (
          pre +
          body
            .replace(/\*\*([^*]+)\*\*/g, '<span class="mk">**</span><span class="bd">$1</span><span class="mk">**</span>')
            .replace(/\[\[([^\]]+)\]\]/g, '<span class="mk">[[</span><span class="wk">$1</span><span class="mk">]]</span>')
            .replace(/`([^`]+)`/g, '<span class="mk">`</span>$1<span class="mk">`</span>')
        );
      })
      .join("\n") + "\n"
  );
}
