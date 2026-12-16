# Measurement protocol

Measurements were taken in the local Wayland session with the locked release and probe builds described in the [README](../README.md). Raw sample files are under `measurements/` (ignored by Git). Startup and activation targets are **not met**; search, idle CPU and executable size are within the stated limits.

| Metric | Engineering target | Measured result |
| --- | --- | --- |
| Fresh process | Under 100 ms | **Not met.** Default GTK p50 349–586 ms across runs; `GSK_RENDERER=cairo` p50 258–289 ms. See `before.txt`, `new-gtk.txt`, `new-cairo.txt`, `final-activation.txt`. |
| Resident activation | Under 16 ms | **Not met.** p50 52–67 ms; direct `gapplication launch` p50 58 ms. Best observed p50 52 ms (`before.txt`). See `new-gtk.txt`, `new-cairo.txt`, `after-direct.txt`, `final-activation.txt`. |
| Search, 1,000 apps | Under 1 ms | **Met.** Slowest query p50 32 µs, p95 56 µs; single maximum 246 µs (`search-optimized.txt`). |
| Hidden idle CPU | Approximately 0% | **Met.** 0 process ticks over 5–15 s, 0.0000% of one core in every recorded run. |
| Resident memory | Ideally under 20 MB | **Not met.** Default GTK PSS 36.7 MiB (RSS 123.5 MiB); Cairo PSS 23.0 MiB (RSS 66.8 MiB). |
| Executable | Ideally 1–5 MB | 460,080 bytes stripped (0.44 MiB), below the preferred range and excluding shared libraries. |
| Installed footprint | Measure | Unavailable: no per-user installation exists on this host. |
| Compilation | Measure | Stable 72.58 s / 1,471,440 KiB peak; release 97.81 s / 1,741,692 KiB; Cranelift+mold 78.07 s / 1,460,696 KiB. |
| Network | Zero launcher traffic | Runtime code contains no network calls. Code review only; no network-isolated launch experiment was run. |

The final `SAMPLES=30` activation run (`final-activation.txt`) had a 586 ms cold p50 and 67 ms warm p50 while independent headless browser processes were running (load average about 2.3). Earlier 6–10 sample runs were quieter but are not a controlled match; treat small differences between files as directional. Measurements are single-host observations, not guarantees.

### Measured environment

Recorded in `measurements/environment.txt`: Linux 7.0.0-48-generic x86_64, 13th Gen Intel Core i5-1334U, 12 logical CPUs, 15 GiB RAM, Ubuntu 26.04 GNOME 50.1 Wayland session, stable rustc 1.95.0 (LLVM 22.1.2), GTK 4.22.4, GLib 2.88.0, libadwaita 1.9.1, default renderer (no `GSK_RENDERER` override), `Cargo.lock` SHA-256 `da7d433b…50e037`. Cranelift was installed on the existing nightly toolchain and mold was unpacked under `target/tools/mold` rather than installed system-wide.

## Conditions

Keep the same commit, lockfile, display scale, refresh rate, power profile, locale, desktop entries and background load for comparisons. Record whether running on battery, the CPU and graphics driver, OS, GTK, GLib, libadwaita, compiler, mold version where applicable and any environment overrides. Do not clear the system page cache. Run multiple batches and retain raw samples. The commands used for the measurements above follow.

```sh
mkdir -p measurements
{
    git rev-parse HEAD
    sha256sum Cargo.lock
    uname -srmo
    rustc +stable -Vv
    pkg-config --modversion gtk4 gio-2.0 libadwaita-1
    printf 'Renderer override: %s\n' "${GSK_RENDERER:-default}"
} > measurements/environment.txt
./scripts/bench.sh search > measurements/search.txt
SAMPLES=30 IDLE_SECONDS=15 ./scripts/bench.sh activation > measurements/activation.txt
./scripts/bench.sh size > measurements/size.txt
```

The earlier comparison files were run with reduced sample counts (`SAMPLES=5..10`) and, for `new-cairo.txt`/`before-cairo.txt`, `GSK_RENDERER=cairo` scoped to that command. `LILT_DIRECT=1` selects `gapplication launch` for the warm series (`after-direct.txt`). Renderer comparisons also changed resident memory: Cairo reduced RSS from roughly 123 MiB to 67 MiB and PSS from roughly 37 MiB to 23 MiB, but warm activation was similar (62 ms p50 vs 63 ms) and cold startup improved; default GTK was kept.

The search driver builds the headless library, constructs 1,000 deterministic application names outside the timed region and varies queries across 15 patterns. Each pattern has 50 warmups and 500 timed lookups. Results pass through `black_box`. The repeated stems exercise ties and full top lists. Synthetic results do not predict icon cost, UI latency or the exact name distribution on a real machine.

## Activation and memory

The activation command builds an instrumented release under `target/probe`. It shares the release [intermediate build directory](https://doc.rust-lang.org/cargo/reference/build-cache.html) to avoid recompiling GTK. It repeatedly opens and hides windows. The probe has a separate process-group-specific application ID, disables launching and suppresses focus-loss dismissal so it cannot accidentally open selected applications. Do not install an instrumented build. The driver times with the same monotonic clock across processes and uses a group timeout of 180 seconds by default. Override with `TIMEOUT=300s` for slower machines.

- **Cold** starts a fresh process for every sample. It includes process creation, initialization, GIO indexing and the first measured frame with a completed index. Page cache, icon caches and session services may already be warm. Report the first sample separately for context.
- **Warm** starts one hidden resident and waits for its index. It records the initial presentation separately. Each timed activation then starts a normal secondary process that forwards activation to the resident. The default gap is 150 ms.
- Both end at the GDK [after-paint signal](https://docs.gtk.org/gdk4/signal.FrameClock.after-paint.html) after registering a tick with a ready index. This is a GTK frame boundary. It excludes shortcut routing before process creation and cannot verify compositor presentation, physical scanout, complete icon decoding or actual focus. A frame interval alone can exceed the target.
- After the warm series the script waits three seconds and samples the hidden resident. It uses process user and kernel ticks from `/proc/PID/stat`, elapsed uptime, `CLK_TCK`, and RSS and PSS from `smaps_rollup`. A zero tick delta is bounded by timer resolution. Shared GTK pages make RSS and PSS differ. Neither metric captures all GPU memory.

For a production resident already running through systemd, repeat the idle measurement without probe instrumentation. Keep the launcher hidden throughout.

```sh
IDLE_SECONDS=60 ./scripts/bench.sh idle "$(systemctl --user show --property=MainPID --value lilt.service)"
```

The size command reports the release binary's logical length. After per-user installation, it also measures the binary, desktop entry, existing config and optional user unit. It excludes shared libraries, generated caches, directory overhead and the repository. It prints an explicit unavailable message when no installation exists; that is the current result because the installer was not run on this host.

If startup or memory exceeds budget, compare the toolkit default with a scoped `GSK_RENDERER=cairo ./scripts/bench.sh activation` on GTK versions supporting that renderer. The override applies only to the measurement command and its children. Compare both memory and latency. Do not force a renderer globally.

## Clean compilation

Resolve and fetch dependencies in advance. A fresh temporary target is allocated for each measurement, Cargo network access is disabled for the build, and only that new target is removed afterward. Disable any compiler cache wrappers when comparing cold builds. Standard output and timing diagnostics use different streams, so capture both.

```sh
./scripts/bench.sh build stable > measurements/stable.txt 2>&1
./scripts/bench.sh build release > measurements/release.txt 2>&1
./scripts/bench.sh build cranelift > measurements/cranelift.txt 2>&1
MOLD=1 ./scripts/bench.sh build cranelift > measurements/cranelift-mold.txt 2>&1
SCOPE=1 ./scripts/bench.sh build release > measurements/release-scope.txt 2>&1
```

The Cranelift and mold commands require the [optional tools](engineering.md#build-profiles-and-trade-offs). GNU time reports wall seconds and peak RSS in KiB. On Linux the [largest child's peak RSS](https://man7.org/linux/man-pages/man2/getrusage.2.html) does not sum concurrent compilers. `SCOPE=1` creates a transient foreground systemd user scope and reads cgroup v2 `memory.peak` where supported. This includes concurrent tools and charged filesystem cache. It is a different measure from RSS. For incremental iteration, time the same small source change on separately warmed backend directories and record the patch.
