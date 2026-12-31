# Lilt architecture

Lilt ships two sibling executables. A desktop shortcut runs `lilt`. The UI can exit after each use or stay hidden between requests.

## From shortcut to launch

1. **Dispatch.** [`lilt`](src/bin/lilt.rs) requests activation on the session bus. If no resident is available, it executes the adjacent `lilt-ui`. The [resident service](src/ui/service.rs) sends requests into the event loop. Only the UI needs to load the catalog and draw.
2. **Present.** [The UI](src/ui.rs) selects a reachable Wayland session or falls back to [native X11](src/ui/x11.rs). [Wayland shell selection](src/ui/shell.rs) supports Layer Shell and xdg-shell. The compositor controls focus and placement.
3. **Find.** [The catalog](src/catalog.rs) resolves XDG desktop files, overrides and visibility. [Search](src/search.rs) indexes normalized names, ranks candidates and returns a bounded result set. [Frequency and recency](src/frecency.rs) distinguish equally ranked results. Exact matches retain priority.
4. **Interact.** [Shared state](src/ui/app.rs) handles editing, selection and launch requests. Backends translate native input and present frames. [Drawing](src/ui/draw.rs) uses system fonts and software rendering. [Icon lookup](src/ui/icons.rs) follows theme inheritance and supports PNG and SVG.
5. **Launch.** Lilt rechecks the selected entry, uses desktop activation or GIO when available and has a direct argument-based fallback. A failed launch leaves the panel usable. [History](src/history.rs) records successful launches.
6. **Dismiss.** A one-shot UI exits. A resident drops presentation resources and keeps the index and bounded caches for the next invocation. Changes to desktop entries, icons and configuration are checked on presentation. The hidden launcher should consume no CPU while idle.

## State and privacy

Search runs locally. Lilt collects no telemetry and saves no typed queries. It uses XDG locations with the following defaults.

| Default location | Purpose |
| --- | --- |
| `~/.config/lilt/config` | [Panel settings](docs/usage.md#configuration) |
| `~/.local/state/lilt/theme` | Last dark or light choice |
| `~/.local/state/lilt/history.sqlite3` | Successful launches, up to 512 records. `LILT_HISTORY` can override this file. |
| `~/.local/state/lilt/install-backup/` | Previous standalone installation for rollback |

Only explicit update commands check for updates. [Uninstall and purge](docs/installation.md#uninstall) have different retention rules. Custom history paths are outside purge.

## Build and distribution

- The headless [library](src/lib.rs) works with `--no-default-features`. The `ui` feature adds Wayland and the default `x11` feature adds native X11. The `probe` feature isolates benchmarks and suppresses actual launches.
- [The installer](install.sh) owns the standalone lifecycle. [The build script](build.rs) embeds management logic in the dispatcher. Keep the CLI and checkout behavior aligned.
- [CI](.github/workflows/ci.yml) builds x86-64 and ARM64 downloads for glibc and musl with bundled SQLite. Native package recipes use system SQLite. [Packaging details](docs/development.md#packaging) cover the differences.

See [engineering notes](docs/engineering.md) for backend choices and input limits, [benchmarks](docs/benchmarks.md) for measurement methods and [compatibility](docs/compatibility-matrix.md) for tested environments.
