<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme/banner-dark.webp">
  <img src="docs/readme/banner-light.webp" width="100%" alt="Two phones show a note with a rendered release diagram and an HTML report with a signups chart">
</picture>

# folio

A fast, local-first Obsidian replacement. Your notes stay plain Markdown on disk, served by one Rust binary to your desktop, phone and agents.

## Why

- **Your notes stay yours.** folio reads and writes your Obsidian vault as it is: `.md` files, YAML frontmatter, `[[wikilinks]]`, `attachments/`, Kanban boards (`TODO.md`) and `.base` tables. Stop using folio and Obsidian still opens the same folder.
- **No Electron.** One Rust binary serves the web app. It opens fast on your laptop and on your phone through Tailscale Serve, and you can add it to your home screen.
- **Your agents can use it too.** The HTTP API and CLI read many notes in one request, search them, and move a note without breaking the links to it. Writes check `If-Match`, so an agent never writes over your edit.
- **Fast because it is small.** An in-memory index holds full text, frontmatter and backlinks. A file watcher keeps it current, and a 3-way merge joins two edits to the same note. There is no database.
- **Kanban, tables and reports built in.** Drag cards in `TODO.md`, filter `.base` views and read sandboxed HTML reports. Add your own sidebar actions and views with TOML files in `~/.config/folio/mods/`.

## Quick start

You need the [Rust toolchain](https://rustup.rs/) and [Bun](https://bun.sh/). Bun builds the web app that goes into the binary.

```sh
git clone https://github.com/StefMVP/folio.git && cd folio
(cd web && bun install && bun run build)
cargo build --release
mkdir -p ~/.config/folio
cp folio.example.toml ~/.config/folio/config.toml
./target/release/folio serve --vault ~/Notes
```

Open `http://127.0.0.1:7795` in your browser. You see the Inbox of your vault.

<img src="docs/readme/demo.webp" width="100%" alt="Sort Inbox notes, move cards on the Kanban board, filter a base table, read HTML reports and search with the Quick Switcher">

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/readme/inbox.webp" width="100%" alt="Inbox note with key actions to move it to TODO or Ideas, file it or trash it, and wikilinks in the preview">
      <br><b>Inbox</b><br><sub>Edit notes and file them with keys</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/readme/kanban.webp" width="100%" alt="Backlog, TODO and Done lanes from TODO.md with tagged cards">
      <br><b>Kanban</b><br><sub>Drag cards between lanes in TODO.md</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/readme/base.webp" width="100%" alt="Table view from IDEAS.base with tabs, a filter and status pills">
      <br><b>Base views</b><br><sub>Tables from .base files</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/readme/reports.webp" width="100%" alt="A sandboxed HTML report with Pin, Copy link and Attach to TODO actions">
      <br><b>HTML Reports mod</b><br><sub>Sandboxed report previews</sub>
    </td>
  </tr>
</table>

## Compared with other tools

| Tool | Client | Obsidian `.base` and Kanban | HTTP API and CLI | Plugins |
| :--- | :--- | :--- | :--- | :--- |
| **folio** | Web and PWA (one Rust binary) | Built in (`TODO.md`, `.base`) | Built in (batch read, search, move) | Few (TOML mods) |
| [Obsidian](https://obsidian.md/) | Electron desktop and native mobile | Core (`.base`) and community Kanban | Through a community plugin | Hundreds of plugins |
| [SilverBullet](https://github.com/silverbulletmd/silverbullet) | Web and PWA | Plain Markdown only | Built in (`sb` CLI and HTTP) | Space Lua and Plugs |
| [Logseq](https://github.com/logseq/logseq) | Electron desktop and mobile apps | Outliner Markdown, Org or DB | Plugin SDK | Plugin marketplace |

Use **folio** when you want a small self-hosted Obsidian replacement for desktop and phone, with an HTTP API for coding agents. Use **Obsidian** when you need graph views, Canvas or many community plugins.

## Configure

Edit `~/.config/folio/config.toml` (a copy of [folio.example.toml](folio.example.toml)):

```toml
vault = "~/Notes"
host = "127.0.0.1"
port = 7795
inbox_folder = "Inbox"
attachments_folder = "attachments"
board_path = "TODO.md"
time_format = "12h"                        # "12h" or "24h"
hidden_paths = ["attachments", "_system", "AGENTS.md", "CLAUDE.md"]
pinned_paths = ["PROMPTS.md", "SCRATCH.md"] # Optional pins at the top of the sidebar
capture_default = "Backlog"                 # Default Quick Capture destination
report_roots = ["~/reports"]                # Optional HTML report folders
```

<details>
<summary><b>CLI and HTTP API</b></summary>

The CLI talks to a running server. Set the server with `--server` or `FOLIO_SERVER_URL` (default `http://127.0.0.1:7795`):

```sh
folio serve [--vault PATH] [--port PORT]    # Run the HTTP and WebSocket vault server
folio search "query" [--tag T] [--folder F] # Ranked full-text search
folio read "Inbox/Note.md" "TODO.md"        # Read many notes in one HTTP request
folio capture "Title" [--todo] [--url URL]  # Capture a note or a TODO card
folio move "Inbox/A.md" "Projects/A.md"     # Rename a note and rewrite the wikilinks to it
folio lints                                 # List missing tags, broken links and drop-zone cards
folio mod list | enable | disable | run     # Manage mods
```

</details>

<details>
<summary><b>Mods</b></summary>

Enable a bundled mod, or put TOML files in `~/.config/folio/mods/`. See [mods/README.md](mods/README.md) for the schema.

```sh
folio mod list
folio mod enable reports
```

</details>

<details>
<summary><b>Security</b></summary>

- The server listens on `127.0.0.1` by default.
- Through Tailscale Serve, folio checks `Tailscale-User-Login` against `allowed_logins` and `tailscale whois` against `allowed_devices`.
- Requests that change data need the `X-Folio: 1` header.
- folio refuses hidden paths (`.git`, `.obsidian`, `.trash`) and paths outside the vault.
- HTML reports show in a CSP sandbox (`sandbox allow-scripts allow-downloads allow-popups`).

</details>

## Develop

```sh
(cd web && bun run check && bun run build)
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

To install folio as a Linux systemd user service, run `bash scripts/deploy.sh`. To make the README screenshots again, run `node scripts/readme_media.mjs`. The hero banner source is in `docs/readme/hero/`.

## License

[MIT](LICENSE). folio includes the [Inter](https://rsms.me/inter/) variable font (`web/public/Inter.woff2`) under the SIL Open Font License 1.1.
