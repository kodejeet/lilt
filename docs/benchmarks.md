# Measurement protocol

Measurements were taken in the local Wayland session with the locked release and probe builds described in the [README](../README.md). Raw sample files are under `measurements/` (ignored by Git). Startup and activation targets are **not met**; search and idle CPU targets are met, and the installed binaries are compact.

| Metric | Engineering target | Measured result |
| --- | --- | --- |
| Fresh process | Under 100 ms | **Not met.** One-shot `lilt` selects `GSK_RENDERER=cairo` when unset: final split run p50 381.8 ms, p95 565 ms (`split-activation.txt`); earlier isolated Cairo p50 258–289 ms. Default GTK p50 349–586 ms across runs. See `before.txt`, `new-gtk.txt`, `new-cairo.txt`, `final-activation.txt`. |
| Resident activation | Under 16 ms | **Not met.** Final split warm p50 20.2 ms, p95 27.3 ms, max 27.5 ms; first presentation 296.6 ms (`split-activation.txt`). The installed dispatcher process alone measured p50 8.5 ms, p95 12.9 ms, before the UI frame. Earlier single-binary p50 was 52–67 ms; direct `gapplication launch` p50 58 ms. See `new-gtk.txt`, `new-cairo.txt`, `after-direct.txt`, `final-activation.txt`. |
| Search, 1,000 apps | Under 1 ms | **Met.** Final split run: slowest query p50 57 µs, p95 67 µs, single maximum 91 µs (`split-search.txt`). Earlier optimized run: slowest query p50 32 µs, p95 56 µs, single maximum 246 µs (`search-optimized.txt`); the matcher is unchanged. |
| Hidden idle CPU | Approximately 0% | **Met.** Installed service after presentation: 0 process ticks over 15 s, 0.0000% of one core (`installed-idle-shown.txt`). Probe run: 1 tick over 15 s, 0.0666% (`split-activation.txt`); earlier runs recorded 0 ticks. |
| Resident memory | Ideally under 20 MB | **Not met.** Default GTK resident after presentation: PSS 35.2 MiB (RSS 118.3 MiB), from `installed-idle-shown.txt` and `split-activation.txt`. The hidden service before its first presentation used PSS 11.2 MiB (RSS 42.7 MiB); first presentation initializes renderer resources. A Cairo resident used PSS 19.9 MiB (RSS 60.4 MiB) but had 45.9 ms warm p50. |
| Executable | Ideally 1–5 MB | 850,320 bytes total stripped: `lilt` 395,752 bytes and `lilt-ui` 454,568 bytes (0.81 MiB), below the preferred range and excluding shared libraries. |
| Installed footprint | Measure | 850,999 logical bytes / 864,256 allocated across both binaries, the desktop entry, config and optional systemd unit (`size.txt`). |
| Compilation | Measure | Final clean split release build: 115.18 s, 1,736,152 KiB largest-process peak RSS (`final-release-build.txt`). Earlier pre-split clean builds in this workspace: stable 72.58 s / 1,471,440 KiB; release 97.81 s / 1,741,692 KiB; Cranelift+mold 78.07 s / 1,460,696 KiB. |
| Network | Zero launcher traffic | Runtime code contains no network calls. Code review only; no network-isolated launch experiment was run. |

The final split activation run (`split-activation.txt`, conditions in `split-run-conditions.txt`) ran with host load average about 5–6 from unrelated desktop processes and measured warm p50 20.2 ms, cold p50 381.8 ms. The earlier pre-split `final-activation.txt` had a 586 ms cold p50 and 67 ms warm p50 at lower load average (~2.3). Treat small differences between files as directional; measurements are single-host observations, not guarantees.

### Measured environment

Recorded in `measurements/environment-final.txt`: Linux 7.0.0-48-generic x86_64, 13th Gen Intel Core i5-1334U, 12 logical CPUs, 15 GiB RAM, Ubuntu 26.04 GNOME 50.1 Wayland session, stable rustc 1.95.0 (LLVM 22.1.2), GTK 4.22.4, GLib 2.88.0, GTK default renderer for the resident and Cairo for one-shot launches, `Cargo.lock` SHA-256 `1a469617…b68fc942`. Libadwaita 1.9.1 is installed on the host but is no longer a dependency. Cranelift was installed on the existing nightly toolchain and mold was unpacked under `target/tools/mold` rather than installed system-wide. Earlier pre-split records are retained in `measurements/` for comparison.

## Conditions

Keep the same commit, lockfile, display scale, refresh rate, power profile, locale, desktop entries and background load for comparisons. Record whether running on battery, the CPU and graphics driver, OS, GTK, GLib, compiler, mold version where applicable and any environment overrides. Do not clear the system page cache. Run multiple batches and retain raw samples. The commands used for the measurements above follow.

```sh
mkdir -p measurements
{
    git rev-parse HEAD
    sha256sum Cargo.lock
    uname -srmo
    rustc +stable -Vv
    pkg-config --modversion gtk4 gio-2.0
    printf 'Renderer override: %s\n' "${GSK_RENDERER:-default}"
} > measurements/environment-final.txt
./scripts/bench.sh search > measurements/split-search.txt
SAMPLES=30 IDLE_SECONDS=15 ./scripts/bench.sh activation > measurements/split-activation.txt
./scripts/bench.sh size > measurements/size.txt
IDLE_SECONDS=15 ./scripts/bench.sh idle "$(systemctl --user show --property=MainPID --value lilt.service)" > measurements/installed-idle-shown.txt
```

The earlier comparison files were run with reduced sample counts (`SAMPLES=5..10`) and, for `new-cairo.txt`/`before-cairo.txt`, `GSK_RENDERER=cairo` scoped to that command. `LILT_DIRECT=1` selects `gapplication launch` for the warm series (`after-direct.txt`). Renderer comparisons also changed resident memory: Cairo reduced RSS from roughly 123 MiB to 67 MiB and PSS from roughly 37 MiB to 23 MiB, while its warm activation was slower; one-shot launches therefore select Cairo automatically unless the user set `GSK_RENDERER`, and resident mode keeps GTK's default renderer. A resident launched with a scoped `GSK_RENDERER=cairo` measured about 45.9 ms warm p50 and PSS 19.9 MiB.

The search driver builds the headless library, constructs 1,000 deterministic application names outside the timed region and varies queries across 15 patterns. Each pattern has 50 warmups and 500 timed lookups. Results pass through `black_box`. The repeated stems exercise ties and full top lists. Synthetic results do not predict icon cost, UI latency or the exact name distribution on a real machine.

## Activation and memory

The activation command builds instrumented `lilt` and `lilt-ui` binaries under `target/probe`. It shares the release [intermediate build directory](https://doc.rust-lang.org/cargo/reference/build-cache.html) to avoid recompiling GTK. It repeatedly opens and hides windows. The probe has a separate process-group-specific application ID, disables launching and suppresses focus-loss dismissal so it cannot accidentally open selected applications. Do not install an instrumented build. The driver times with the same monotonic clock across processes and uses a group timeout of 180 seconds by default. Override with `TIMEOUT=300s` for slower machines.

- **Cold** starts a fresh process for every sample. It includes process creation, the dispatcher's quick bus probe, the `exec` fallback to `lilt-ui` with Cairo auto-selected, initialization, GIO indexing and the first measured frame with a completed index. Page cache, icon caches and session services may already be warm. Report the first sample separately for context.
- **Warm** starts one hidden probe `lilt --resident`, waits for its `ready` line and records the initial presentation separately. Each timed activation then starts a normal probe `lilt` process that sends the raw D-Bus `Activate` call to the resident. The default gap is 150 ms.
- Both end at the GDK [after-paint signal](https://docs.gtk.org/gdk4/signal.FrameClock.after-paint.html) after registering a tick with a ready index. This is a GTK frame boundary. It excludes shortcut routing before process creation and cannot verify compositor presentation, physical scanout, complete icon decoding or actual focus. A frame interval alone can exceed the target.
- After the warm series the script waits three seconds and samples the hidden resident. It accepts either `lilt` or `lilt-ui` as the process name, uses process user and kernel ticks from `/proc/PID/stat`, elapsed uptime, `CLK_TCK`, and RSS and PSS from `smaps_rollup`. A zero tick delta is bounded by timer resolution. Shared GTK pages make RSS and PSS differ. Neither metric captures all GPU memory.

For the installed resident running through systemd, repeat the idle measurement without probe instrumentation. Keep the launcher hidden throughout; the numbers above were sampled after one presentation so renderer resources were resident.

```sh
IDLE_SECONDS=60 ./scripts/bench.sh idle "$(systemctl --user show --property=MainPID --value lilt.service)"
```

The size command reports both release binaries' logical lengths. After per-user installation, it also measures both binaries, the desktop entry, existing config and optional user unit. It excludes shared libraries, generated caches, directory overhead and the repository. `size.txt` is the installed result on this host.

If startup or memory exceeds budget, compare the toolkit default with a scoped `GSK_RENDERER=cairo ./scripts/bench.sh activation` on GTK versions supporting that renderer. The override applies only to the measurement command and its children and is honored by both the dispatcher and the resident. Do not force a renderer globally.

## Clean compilation

Resolve and fetch dependencies in advance. A fresh temporary target is allocated for each measurement, Cargo network access is disabled for the build, and only that new target is removed afterward. Disable any compiler cache wrappers when comparing cold builds. Standard output and timing diagnostics use different streams, so capture both.

```sh
./scripts/bench.sh build stable > measurements/stable.txt 2>&1
./scripts/bench.sh build release > measurements/final-release-build.txt 2>&1
./scripts/bench.sh build cranelift > measurements/cranelift.txt 2>&1
MOLD=1 ./scripts/bench.sh build cranelift > measurements/cranelift-mold.txt 2>&1
SCOPE=1 ./scripts/bench.sh build release > measurements/release-scope.txt 2>&1
```

The final release build after splitting the binaries and dropping libadwaita took 115.18 s and 1,736,152 KiB largest-process peak RSS (`final-release-build.txt`). The earlier stable and Cranelift measurements in the table predate that split and are retained for build-tool comparison. The Cranelift and mold commands require the [optional tools](engineering.md#build-profiles-and-trade-offs). GNU time reports wall seconds and peak RSS in KiB. On Linux the [largest child's peak RSS](https://man7.org/linux/man-pages/man2/getrusage.2.html) does not sum concurrent compilers. `SCOPE=1` creates a transient foreground systemd user scope and reads cgroup v2 `memory.peak` where supported. This includes concurrent tools and charged filesystem cache. It is a different measure from RSS. For incremental iteration, time the same small source change on separately warmed backend directories and record the patch.

## December 18, 2026 verification

The comparison used the local GNOME Wayland session. Baseline was `68f238a`.
Sizes include both stripped stable release executables. The probe used a private
D-Bus name and sampled the GTK after-paint signal. Each run included 15 fresh
processes, one resident first use (excluded from warm statistics), then 15 warm
requests spaced 150 ms apart. Cold means a new process with filesystem caches
available. With 15 samples the nearest-rank p95 is the maximum.

| Metric | Baseline | After activation and launch fixes |
| --- | ---: | ---: |
| Release bytes | 850,320 | 854,176 |
| Cold p50 / p95, ms | 267.03 / 308.57 | 274.73 / 314.44 |
| Warm p50 / p95, ms | 24.39 / 42.60 | 21.51 / 42.64 |
| Hidden RSS / PSS, KiB | 117,600 / 36,069 | 117,788 / 36,134 |
| Hidden CPU ticks in 10.02 s at 100 Hz | 0 | 1 |
| Search `settnigs` p50 / p95, µs | 78.25 / 125.27 | 71.27 / 106.22 |

The revised probe measured 36,249 KiB PSS on the last visible frame. The
resident consumed 32 CPU ticks between readiness and the last hide, including
first use, sampling and GTK worker threads. Use `LILT_MEMORY=1` to sample
`smaps_rollup` after each timestamp and `LILT_WARM_ONLY=1` to skip fresh
processes. The matcher did not change. Treat small timing differences as run
variation. The synthetic search fixture has 1,000 apps and 500 timed queries
per input. Raw logs are local to `measurements/branches/main-*`.

Default, headless and probe builds passed tests and Clippy with warnings denied.
The private Wayland fixture checked focus, 500 filter/selection/reset cycles,
empty results, launch of `/usr/bin/true`, dismissal and reopening. Isolated
launch tests exercised renderer inheritance and stale entry rejection. GIO
decoded the dispatcher's activation token in a unit test. Compositor focus
policy, global shortcuts and third-party extensions were not changed or
individually tested.
