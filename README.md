<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/banner-dark.png">
    <img src="docs/readme/banner-light.png" alt="folio: local-first Markdown vault server, CLI, and Web/PWA workspace" width="100%">
  </picture>
</p>

<p align="center">
  <b>A fast, agent-native Obsidian replacement for your existing Markdown vault.</b><br>
  One Rust binary serves desktop, phone, and CLI from plain files on disk.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-2563eb?style=flat-square" alt="MIT license">
  <img src="https://img.shields.io/badge/rust-single_binary-111318?style=flat-square&logo=rust&logoColor=white" alt="Single Rust binary">
  <img src="https://img.shields.io/badge/ui-Web_%2F_PWA-4b5260?style=flat-square" alt="Embedded Web and PWA frontend">
  <img src="https://img.shields.io/badge/storage-plain_Markdown-1f7a4d?style=flat-square" alt="Plain Markdown files on disk">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/demo.webp">
    <img src="docs/readme/demo.webp" width="100%" alt="Triage Inbox notes, manage the Kanban board, filter base tables, inspect HTML reports, and jump with Quick Switcher">
  </picture>
</p>

## Why

- **Plain Markdown on disk.** Works directly on an Obsidian-compatible folder of `.md` files, YAML frontmatter, `[[wikilinks]]`, `attachments/`, `obsidian-kanban` boards (`TODO.md`), and `.base` table views.
- **Fast Rust core.** In-memory full-text, frontmatter, and backlink index with debounced file watching, WebSocket live updates, and `diff3` 3-way merge.
- **Agent-native HTTP API and CLI.** Zero-waterfall batch reads (`POST /api/read`), ranked search (`GET /api/search`), `If-Match` concurrency checks, and atomic renames with automatic wikilink rewrites.
- **One UI for desktop and phone.** Lightweight embedded Web/PWA frontend (no Electron) with click-to-edit Markdown, keyboard inbox triage, and Tailscale Serve support for mobile access.
- **Declarative mods.** Add sidebar actions and optional views such as the sandboxed HTML Reports viewer with TOML files in `~/.config/folio/mods/`.

<table>
  <tr>
    <td align="center" width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/inbox-dark.png">
        <img src="docs/readme/inbox-light.png" alt="Split Inbox triage workbench with live filter, Markdown preview, wikilinks, and keyboard actions">
      </picture>
      <br><b>Inbox Triage</b><br><sub>Click-to-edit notes and keyboard filing</sub>
    </td>
    <td align="center" width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/kanban-dark.png">
        <img src="docs/readme/kanban-light.png" alt="Four-lane Kanban board backed by TODO.md with drag-and-drop cards and wikilinks">
      </picture>
      <br><b>Kanban Board</b><br><sub>Drag-and-drop lanes on TODO.md</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/base-dark.png">
        <img src="docs/readme/base-light.png" alt="Evaluated .base table view with status pills, multiple tabs, and live filtering">
      </picture>
      <br><b>Base Views</b><br><sub>Filterable tables from .base files</sub>
    </td>
    <td align="center" width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/reports-dark.png">
        <img src="docs/readme/reports-light.png" alt="Sandboxed HTML Reports viewer with live search, pinning, and inline report preview">
      </picture>
      <br><b>HTML Reports Mod</b><br><sub>Sandboxed previews with live discovery</sub>
    </td>
  </tr>
</table>

## Quick start

Install the [Rust toolchain](https://rustup.rs/) and [Bun](https://bun.sh/) (to build the embedded frontend).

```sh
git clone https://github.com/StefMVP/folio.git && cd folio
(cd web && bun install && bun run build)
cargo build --release
mkdir -p ~/.config/folio
cp folio.example.toml ~/.config/folio/config.toml
./target/release/folio serve --vault ~/Notes
```

Open `http://127.0.0.1:7795` in your browser.

## Compared with other tools

| Tool | Client | Obsidian `.base` & Kanban | HTTP API & CLI | Plugins |
| :--- | :--- | :--- | :--- | :--- |
| **folio** | Web / PWA (one Rust binary) | Built-in (`TODO.md`, `.base`) | Built-in (batch read, search, move) | Small (TOML mods) |
| [Obsidian](https://obsidian.md/) | Electron desktop + native mobile | Core (`.base`) + community Kanban | Via community plugin | Hundreds of plugins |
| [SilverBullet](https://github.com/silverbulletmd/silverbullet) | Web / PWA (Rust server) | Plain Markdown only | Built-in (`sb` CLI + HTTP) | Space Lua + Plugs |
| [Logseq](https://github.com/logseq/logseq) | Electron desktop + mobile apps | Outliner Markdown / Org / DB | Plugin SDK | Plugin marketplace |

Choose **folio** when you want a lightweight, self-hosted Obsidian replacement that runs on desktop and phone with a built-in HTTP API for coding agents. Choose **Obsidian** when you need graph views, Canvas, or a large community plugin ecosystem.

## Configure

Edit `~/.config/folio/config.toml` (copied from [folio.example.toml](folio.example.toml)):

```toml
vault = "~/Notes"
host = "127.0.0.1"
port = 7795
inbox_folder = "Inbox"
attachments_folder = "attachments"
board_path = "TODO.md"
time_format = "12h"                        # "12h" or "24h"
hidden_paths = ["attachments", "_system", "AGENTS.md", "CLAUDE.md"]
pinned_paths = ["PROMPTS.md", "SCRATCH.md"] # Optional top sidebar pins
capture_default = "Backlog"                 # Default Quick Capture destination
report_roots = ["~/reports"]                # Optional HTML report folders
```

<details>
<summary><b>CLI and HTTP API</b></summary>

Point the CLI at a running server with `--server` or `FOLIO_SERVER_URL` (defaults to `http://127.0.0.1:7795`):

```sh
folio serve [--vault PATH] [--port PORT]   # Run the HTTP + WebSocket vault server
folio search "query" [--tag T] [--folder F] # Ranked full-text search
folio read "Inbox/Note.md" "TODO.md"       # Batch-read notes in one HTTP request
folio capture "Title" [--todo] [--url URL] # Capture a note or TODO card
folio move "Inbox/A.md" "Projects/A.md"    # Rename note and rewrite incoming wikilinks
folio lints                                # List missing tags, broken links, and drop-zone cards
folio mod list | enable | disable | run    # Manage declarative mods
```

</details>

<details>
<summary><b>Declarative mods</b></summary>

Enable bundled mods or drop TOML files into `~/.config/folio/mods/`. See [mods/README.md](mods/README.md) for the schema.

```sh
folio mod list
folio mod enable reports
```

</details>

<details>
<summary><b>Security</b></summary>

- Binds to `127.0.0.1` by default.
- When accessed through Tailscale Serve, verifies `Tailscale-User-Login` against `allowed_logins` and `tailscale whois` against `allowed_devices`.
- Mutating HTTP requests require the `X-Folio: 1` header.
- Hidden paths (`.git`, `.obsidian`, `.trash`) and path traversal outside the vault are rejected.
- HTML reports render in a CSP sandbox (`sandbox allow-scripts allow-downloads allow-popups`).

</details>

## Develop

```sh
(cd web && bun run check && bun run build)
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

Install locally as a Linux systemd user service with `bash scripts/deploy.sh`. Regenerate the README screenshots with `node scripts/readme_media.mjs`.

## License

[MIT](LICENSE). Bundles the [Inter](https://rsms.me/inter/) variable font (`web/public/Inter.woff2`) under the SIL Open Font License 1.1.
