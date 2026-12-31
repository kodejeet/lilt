# Working on Lilt

Read [ARCHITECTURE.md](ARCHITECTURE.md) before changing a subsystem. For Rust changes, also follow [src/AGENTS.md](src/AGENTS.md).

## Scope for the 0.1.0 beta

- Build a fast, dependable Linux app launcher for Wayland and X11. Preserve both on-demand and resident operation.
- Keep dark and light as the two built-in themes. Defer more themes and broader configuration until the core behavior is stable.
- No plugins, extension loader or public plugin API. Windows and macOS builds are post-beta work. Avoid abstractions for hypothetical platforms.
- The desktop binds the launch shortcut. Keep the dispatcher usable with any binding and without a global key listener.

## Engineering decisions

1. Reproduce the problem, then make the smallest change that fixes the whole class of failures. Keep unrelated cleanup separate.
2. Preserve behavior first. Measure cold start, warm activation and search latency where relevant. Keep the hidden resident asleep, bound memory and avoid unnecessary dependencies. A smaller binary alone cannot justify slower launches, broken icon coverage or lost functionality.
3. Compare like builds on the same machine. Report installed bytes separately from compressed downloads and process memory. Use the [measurement protocol](docs/benchmarks.md). Explain any regression and why the trade is necessary.
4. Give each feature one owner. Share behavior across backends, keep platform details at the edges and add configuration only for a concrete use case.
5. Protect user data. Exercise installers with temporary homes and prefixes. Never use a real profile for purge, rollback or clipboard tests. Keep tester logs, screenshots with private data and generated artifacts out of patches.

## Before handoff

- Follow [the contributor checks](CONTRIBUTING.md#checks). Formatting, warning-free Clippy, tests and the dependency policy must pass. Report anything blocked or skipped explicitly.
- Update affected docs and tests with the change. Distinguish desktop reports, nested sessions, package tests and compilation.
- Review the diff for unrelated files. Leave changes uncommitted unless asked to commit. Publishing, tagging or merging requires an explicit request.
