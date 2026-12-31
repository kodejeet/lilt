# Contributing to Lilt

Lilt is preparing for **0.1.0**, its first Linux beta. Useful contributions include reproducible desktop bugs, accessibility improvements, compatibility fixes and measured performance improvements.

Keep proposals focused on launching applications. The current scope includes Wayland, X11, dark and light themes and a small set of settings. Plugins are out of scope. Windows, macOS and broader customization can be revisited after beta.

## Report a problem

Try `lilt` from a graphical terminal and compare it with your shortcut. Include the install method, version or commit, distribution, CPU architecture, desktop or window manager, session type and whether a resident was running. Give the smallest reproduction and the expected result. See [troubleshooting](docs/troubleshooting.md).

Redact private details and share only the relevant output. Use the [security policy](SECURITY.md) for vulnerabilities. Follow the [code of conduct](CODE_OF_CONDUCT.md).

## Make a change

1. Start a focused branch from `main`. Read the [architecture](ARCHITECTURE.md) and [build instructions](docs/development.md). Discuss broad interface or dependency changes before investing in them.
2. Reproduce the bug or describe the user need. Include a regression test when fixing behavior. Keep refactors separate from feature work.
3. Update examples and documentation with changed behavior. For dependencies, review features, the lockfile, license notices and size impact. Explain any proposed policy exception.
4. Open a pull request with the commands you ran, the environments covered and remaining gaps. Never include personal logs, private application catalogs or local build outputs.

## Checks

Use recent stable Rust with rustfmt and Clippy. Install the CI version of cargo-deny once with `cargo install cargo-deny --version 0.22.3 --locked`. Run from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny --locked check
```

CI also runs Clippy and tests on three feature combinations. Reproduce these in Bash when working on shared code or feature gates.

```bash
(
  set -e
  for variant in core wayland probe; do
    case "$variant" in
      core)    flags=(--no-default-features) ;;
      wayland) flags=(--no-default-features --features ui) ;;
      probe)   flags=(--features probe) ;;
    esac
    cargo clippy --locked --all-targets "${flags[@]}" -- -D warnings
    cargo test --locked "${flags[@]}"
  done
)
```

For performance-sensitive work run `./scripts/bench-ci.sh` before and after. Compare equivalent builds and explain the effect on launch time, search, idle memory and CPU, and binary size. The [benchmark guide](docs/benchmarks.md) explains the measurements. Saving a megabyte is a poor trade if common operations get slower or supported desktops stop working.

Use [the integration tests](docs/development.md#integration-tests) for affected backends and packaging. A successful build alone tells us little about focus, icons or app activation.
