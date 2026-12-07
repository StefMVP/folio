# folio Mods

Mods extend `folio` with declarative TOML files in `~/.config/folio/mods/`. No JavaScript runtime or build step is required.

## Two Mod Types

1. **Action Mod (`[[actions]]`)** — adds a button (`sidebar-footer`, `kanban-mobile-header`, or `lints`) that runs a command (argv array, never shell-evaluated).
2. **View Mod (`[[views]]`)** — adds a sidebar tab backed by a built-in optional view (`kind = "html-reports"`) or an external local URL (`kind = "iframe"`).

## Bundled Mods

| Mod | Type | Purpose |
| :--- | :--- | :--- |
| `reports` | View (`html-reports`) | Full-width sandboxed HTML report viewer scanning configured directories (supports `*` globs like `~/projects/*/reports`). |
| `agent-hook.example` | Action | Example sidebar button triggering an external CLI or agent script. |
| `b2-backup.example` | Action | Example encrypted off-site backup trigger (Backblaze B2 / Restic). |

## CLI

```sh
folio mod list              # list bundled and enabled mods
folio mod enable reports    # install ~/.config/folio/mods/reports.toml
folio mod disable reports   # remove ~/.config/folio/mods/reports.toml
folio mod run <id>          # execute an action mod via the server
```
