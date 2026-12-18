# Measurement protocol

Measurements were taken in the local Wayland session with the locked pure-Rust release and probe builds described in the [README](../README.md). Raw samples are under `measurements/` (ignored by Git); current files are named `rust-*.txt`. Earlier GTK/GIO files are retained locally for comparison only.

| Metric | Engineering target | Current measured result | Previous GTK baseline |
| --- | --- | --- | --- |
| Fresh process | Under 100 ms | **Partly met.** Probe one-shot (`rust-activation.txt`, n=30): p50 89.1 ms, p95 120.5 ms, max 196.7 ms. Median is below 100 ms, but tail samples exceed the target. | p50 381.8 ms, p95 565 ms (`split-activation.txt`). |
| Resident activation | Under 16 ms | **Not met.** Probe warm (`rust-activation.txt`, n=30): p50 43.8 ms, p95 60.4 ms, max 61.6 ms; first resident presentation 52.1 ms. This boundary includes a fresh-toplevel configure round trip and a frame callback. | p50 20.2 ms, p95 27.3 ms, max 27.5 ms at a different GTK `after-paint` boundary (`split-activation.txt`). |
| Search, 1,000 apps | Under 1 ms | **Met.** Current matcher (`rust-search.txt`): slowest query (`settnigs`) p50 79.1 µs, p95 106.6 µs, max 119.6 µs. | Slowest p50 57 µs, p95 67 µs (`split-search.txt`); matcher unchanged apart from pure-Rust normalization. |
| Hidden idle CPU | Approximately 0% | **Met.** Installed service after one presentation: 0 process ticks over 15.03 s = 0.0000% of one core (`rust-installed-idle.txt`). Probe after warm series: 0 ticks over 15.02 s (`rust-activation.txt`). | Installed service 0 ticks over 15 s (`installed-idle-shown.txt`). |
| Resident memory | Ideally under 20 MB | **Met.** Installed service after presentation: RSS 6,440 KiB (6.29 MiB), PSS 3,580 KiB (3.50 MiB) (`rust-installed-idle.txt`). Before first presentation: RSS 4,976 KiB, PSS 2,243 KiB. Probe after presentation: RSS 6,452 KiB (6.30 MiB), PSS 3,586 KiB (3.50 MiB) (`rust-activation.txt`). | Default GTK resident after presentation: RSS 118.3 MiB, PSS 35.2 MiB (`split-activation.txt`). That is roughly 95% less RSS and 90% less PSS. |
| Executable | Ideally 1–5 MB | **Met.** Total 2,263,928 bytes (2.16 MiB) stripped: `lilt` 390,312 bytes, `lilt-ui` 1,873,616 bytes. | 850,320 bytes total (`size.txt`). |
| Installed footprint | Measure | 2,264,607 logical bytes / 2,281,472 allocated bytes (2.16 / 2.18 MiB) across both binaries, desktop entry (357 B), config (62 B) and optional systemd unit (260 B) (`rust-size.txt`). | 850,999 logical / 864,256 allocated bytes (`size.txt`). |
| Compilation | Measure | Clean locked release build (`rust-release-build.txt`): 117.25 s wall, 529,880 KiB largest-process peak RSS, 158 MiB scratch target. | 115.18 s, 1,736,152 KiB peak RSS (`final-release-build.txt`). |
| Network | Zero launcher traffic | Runtime code contains no network calls. Code review only; no network-isolated launch experiment was run. | Same protocol; no network code. |

The current activation run and installed-memory sample are from the same pure-Rust working tree and host session; the probe and installed-service figures differ by a few dozen KiB due to instrumentation, service-thread state and catalog/icon reachability. Small differences are single-host observations, not guarantees. The warm latency increase versus the GTK baseline is real for this boundary: every activation maps a new xdg toplevel (a configure round trip) and renders on CPU, trading latency for a resident footprint around 3.5 MiB PSS. The memory target is comfortably met; warm activation does not meet 16 ms.

## Measured environment

`measurements/rust-environment.txt` records Linux 7.0.0-48-generic x86_64, Ubuntu 26.04, GNOME Shell 50.1 Wayland, 1.25 fractional display scale, `prefer-dark`, Yaru-purple-dark icon theme, stable rustc 1.95.0 (LLVM 22.1.2), `libxkbcommon` 1.13.1, `rsvg-convert` 2.61.3, `Cargo.lock` SHA-256 `0f9356ca…c0f2`, and crate versions `smithay-client-toolkit` 0.21.1, `tiny-skia` 0.12.0, `ttf-parser` 0.25.1 and `unicode-normalization` 0.1.26. The installed UI maps only `libxkbcommon.so.0`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6` and the loader; no GTK/GIO/GLib/Cairo/Pango/GSK/GL libraries appear in `/proc/PID/maps`.

## Conditions

Keep the same commit, lockfile, display scale, refresh rate, power profile, locale, desktop entries and background load for comparisons. Do not clear the system page cache. Run multiple batches and retain raw samples. The commands used for the current measurements follow.

```sh
mkdir -p measurements
./scripts/bench.sh search > measurements/rust-search.txt
SAMPLES=30 IDLE_SECONDS=15 ./scripts/bench.sh activation > measurements/rust-activation.txt
./scripts/bench.sh size > measurements/rust-size.txt
IDLE_SECONDS=15 ./scripts/bench.sh idle "$(systemctl --user show --property=MainPID --value lilt.service)" > measurements/rust-installed-idle.txt
./scripts/bench.sh build release > measurements/rust-release-build.txt 2>&1
```

The installed-service idle sample was taken after a presentation and Escape dismissal with the service hidden. `rust-size.txt` was taken after `./install.sh --with-service`. The build measurement allocated a fresh temporary target directory, disabled Cargo network access, and used `/usr/bin/time` and `du`; the scratch target was removed by the script afterward.

## Activation and memory

The activation driver builds instrumented binaries under `target/probe` with the `probe` feature while sharing release intermediates. Probe binaries use a process-group-specific application ID, never launch applications and hide after the first frame callback so they cannot open chosen applications or modify the desktop session. Do not install an instrumented build.

- **Cold** starts a fresh one-shot probe process for each sample. The measured interval includes process creation, the dispatcher's raw D-Bus probe, `exec` fallback to `lilt-ui`, Wayland connection/global setup, desktop-entry discovery and indexing, fresh-surface configure, rendering and the first frame callback. Page cache and session services may already be warm. The first sample can include extra caches; report it separately if needed.
- **Warm** starts one hidden probe resident, waits for `ready`, and records the first presentation separately. Each timed activation starts a normal probe dispatcher, which sends raw D-Bus `Activate` to the resident. The resident refreshes the catalog cache, resets the query, creates a fresh xdg toplevel, waits for its configure event, renders and commits its buffer. The interval ends at the `wl_surface.frame` callback requested on that commit. A 150 ms gap separates samples.
- The frame boundary is a Wayland compositor callback, not physical scanout. It includes process creation, D-Bus, fresh-surface configure round trip, CPU rendering and compositor frame scheduling; it does not prove keyboard focus, physical display or that a launched child presented a window. Live interaction was checked separately with synthetic keyboard events through `/dev/uinput` for focus, filtering, arrows, launch, dismissal and reset.
- After the warm series the probe waits one second and samples hidden memory/CPU; it is alive but unmapped with no `memfd` mapping. `/proc/PID/stat` supplies user+kernel process ticks, `/proc/uptime` elapsed time and `getconf CLK_TCK` resolution; `/proc/PID/smaps_rollup` supplies RSS and PSS. Zero ticks over 15 s is bounded by timer resolution and means below roughly 0.07% of one core. Shared library pages count fully in RSS and proportionally in PSS.
- Resident memory before first presentation was measured directly from the hidden systemd service (`Rss: 4976 kB`, `Pss: 2243 kB`) before any catalog discovery. After one open/Escape presentation it rose to about 6.3 MiB RSS / 3.5 MiB PSS and stayed there while hidden.

The earlier GTK measurements remain in `measurements/` (`before*.txt`, `new-*.txt`, `split-*.txt`, `final-*.txt`, `installed-idle*.txt`, `size.txt`) for provenance. They used GTK's `after-paint` boundary and a different dependency stack, so the warm/cold latency figures are directional rather than identical clock boundaries.

## Search benchmark

`./scripts/bench.sh search` builds the headless library with `--no-default-features` and runs `examples/search.rs`. It constructs 1,000 deterministic application names outside the timed region and varies 15 query patterns. Each pattern runs 50 warmups and 500 timed lookups, uses `black_box`, and reports nanoseconds at p50 (sorted index 249), p95 (474) and max (499). The synthetic distribution exercises ties and full top lists but does not predict icon, font or compositor latency. Current raw samples in `rust-search.txt` show the slowest query p50 79,108 ns, p95 106,596 ns, max 119,623 ns, comfortably below the 1 ms target.

## Clean compilation

Resolve and fetch dependencies first. `./scripts/bench.sh build release` creates a fresh temporary target directory, sets `CARGO_NET_OFFLINE=true`, runs `/usr/bin/time` around `scripts/release.sh` and reports the scratch target's disk use before deleting it. The recorded clean run took 117.25 s and 529,880 KiB largest-process peak RSS, with a 158 MiB scratch target (`rust-release-build.txt`). GNU `time` reports the largest child's peak RSS rather than the sum of concurrent compilers; Cargo's single-job configuration keeps concurrency low. Earlier GTK-era clean builds in `measurements/` are retained only for historical comparison.
