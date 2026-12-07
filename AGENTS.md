# folio

- Before a commit, run `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release`, and `(cd web && bun run check && bun run build)` (or `fleet gate run --tier land --all` when installed). For a change to loading, fetching or rendering, also run `web/test/perf.mjs` (budgets) and `web/test/stagehand.ts`.
- First paint waits only for `/config` and `/index?view=list`. Load new data in `loadRest()`, which renders each part when it arrives.
- All client requests go through `api()`: it adds the GET timeout, the CSRF header and one shared request per GET path. `.test-guard.toml` (`folio-no-raw-fetch`) rejects raw `fetch()`.
- The web list uses `/index?view=list`. Keep `/api/index` full: the CLI and agents read it.
- `index.html` starts the early API fetches above the stylesheet. `web/build.ts` fails if the order changes.
