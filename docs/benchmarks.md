# Measurement protocol

## CI benchmarks

The [CI test job](../.github/workflows/ci.yml) runs [the benchmark script](../scripts/bench-ci.sh) on x86-64 Linux. It writes a job summary and a `benchmarks-x86_64-linux` artifact. The script uses the stable, default-feature release build with bundled SQLite. The four portable jobs report compressed archive and executable bytes separately in their own summaries. The optimized nightly binaries, system SQLite packages and compressed downloads have different sizes.

Run `./scripts/bench-ci.sh` on Linux with the [build tools](development.md), Xvfb, libX11, libXtst, D-Bus, GIO utilities, Python 3 and a supported font. On Ubuntu add `xvfb libxtst6 dbus` to the build dependencies. Use `./scripts/bench-ci.sh --no-display` for size and search alone. CI always runs the full script.

| Signal | How to read it |
| --- | --- |
| Binary size | Logical bytes for each executable and their sum. Use the installer dry run separately for download and installed file sizes. |
| Search | [15 fixed queries](../examples/search.rs) over 1,000 synthetic entries. Each query gets 50 warmups, then 500 measurements of the top seven results. Compare p50 and p95 in nanoseconds. |
| Warm activation | [Private X11 soak](../scripts/soak-x11.sh) on Xvfb. Time from starting the dispatcher to observing a window over 100 presentations. Values are microseconds and include polling. This measures neither first painted frame nor Wayland performance. |
| Resident memory | Sample RSS, PSS, private dirty memory and peak RSS in KiB. Compare warmed PSS and private dirty memory. RSS also counts shared pages. |
| Idle CPU | Count process CPU ticks over 15 seconds after dismissal. Zero ticks means no CPU activity recorded at that sampling resolution. |

Existing soak assertions enforce successful launches, bounded memory growth, no descriptor growth and zero idle ticks. Search and opening timings are informational on shared runners. Compare the same toolchain, target, feature set, machine and session over repeated runs. For cold and warm Wayland presentation, use `./scripts/bench.sh activation` in a suitable Wayland session. Run the longer soaks before drawing conclusions about leaks.

## Historical snapshots

All dated results below belong to their recorded builds. Use them for context, and measure the current checkout before quoting a size, latency or RAM figure.

## Beta audit rerun, December 27, 2026

These figures are bytes on disk. The December 22 “After” column and the Phase 4 package hashes below are historical.

| Build | `lilt` | `lilt-ui` | Total |
| --- | ---: | ---: | ---: |
| Native GNU x86-64 at `0bc840a` | 56,512 | 2,320,368 | 2,376,880 |
| Native GNU x86-64 after disabling packed relocations | 57,776 | 2,421,928 | 2,479,704 |
| Portable GNU x86-64, glibc 2.34 | 60,424 | 2,400,272 | 2,460,696 |
| Dynamic musl x86-64 | 324,216 | 3,056,528 | 3,380,744 |
| GNU ARM64 cross-build | 332,560 | 2,839,312 | 3,171,872 |

The native pair grew by 102,824 bytes on disk. The installer rejects packed relocations across both GNU build paths. The portable pair already used unpacked relocations. Disk size alone does not measure a change in resident memory.

### Isolated 1,000-cycle reruns

| Backend | RSS, KiB | PSS, KiB | Private dirty, KiB | File descriptors |
| --- | ---: | ---: | ---: | ---: |
| Headless Mutter | 7,988 → 8,092 | 4,378 → 4,423 | Unmeasured | 9 → 9 |
| Xvfb | 7,104 → 7,132 | 4,310 → 4,340 | 2,276 → 2,304 | 10 → 10 |

Wayland checks final RSS growth ≤1,024 KiB, PSS growth ≤512 KiB and no final descriptor growth. Hidden mappings were zero and the maximum observed descriptor count was 10. X11 uses the 20th cycle as its steady-state baseline after launch and history initialization. At each quarter, end and post-idle sample, RSS and VmHWM may grow by up to 1,024 KiB, PSS and private dirty by up to 512 KiB. The X11 test requires zero retained memfd mappings and no descriptor growth at those checkpoints. Exactly 100 of 100 expected Terminal launches were recorded. The X11 process accumulated zero CPU ticks over the subsequent 30 seconds.

## Historical size, startup and font-mapping pass, December 22, 2026

Measured on Ubuntu 26.04 x86-64 in the same GNOME 50.1 Wayland session.
"Before" is `feat/beta-completion` at `f64fc4e` built with the previous stable
release profile (rustc 1.95.0). "After" is the same tree with panic/unwind
metadata removal, read-only font mapping and the service allocator cap, built
by `scripts/release.sh` with nightly rustc 1.97.0 and `rust-src`
(`-Z build-std=std,panic_abort -Z build-std-features=optimize_for_size`).
Tests used stable rustc 1.95.0. The host had the normal desktop workload and
power-save CPU frequency scaling, so startup and rendering figures are
interleaved medians rather than single runs.

### Size and dependencies

| Artifact | Before (bytes) | After (bytes) | Change |
| --- | ---: | ---: | ---: |
| `lilt` | 320,496 | 54,928 | -265,568 (-82.9%) |
| `lilt-ui` | 1,524,880 | 1,021,448 | -503,432 (-33.0%) |
| **Both** | **1,845,376** | **1,076,376** | **-769,000 (-41.7%)** |

| Section | `lilt` before | `lilt` after | `lilt-ui` before | `lilt-ui` after |
| --- | ---: | ---: | ---: | ---: |
| `.text` | 253,506 | 41,056 | 1,098,988 | 801,992 |
| `.rodata` | 21,192 | 5,184 | 222,632 | 174,472 |
| `.data.rel.ro` | 6,688 | 840 | 63,288 | 30,344 |
| `.eh_frame` + `.eh_frame_hdr` | 22,260 | 68 | 114,884 | 68 |
| `.gcc_except_table` | 4,312 | absent | 5,580 | absent |

`lilt-ui` no longer loads `libgcc_s.so.1`; its remaining dynamic dependencies
are `libxkbcommon.so.0`, `libm.so.6` and `libc.so.6` (`lilt` needs only
`libc.so.6`). Strings associated with backtraces or panic symbolization
(`gimli`, `addr2line`, `rustc_demangle`, `RUST_BACKTRACE`, `panicked at`,
`/rustc/`) fell from 51 to 0 in `lilt` and from 87 to 0 in `lilt-ui`.
Bundled `rust-lld` section GC plus ICF contributed only about 3 KiB beyond
plain stripping; it was kept because it requires no extra host linker package.
The trade-off is a longer clean build: 151.72 s, 969,696 KiB largest-process
peak RSS and a 308 MiB scratch target, versus 117.25 s, 529,880 KiB and
158 MiB before. The full profile details are in
[build profiles and trade-offs](engineering.md#build-profiles-and-trade-offs).

### Activation, memory and font mapping

Three rounds of 20 cold processes, one resident first presentation and 20 warm
presentations were interleaved across the three probe builds. The table shows
the median of each round's summary. All probes used the private `--features
probe` binaries; the optimized column uses the same nightly release flags as
`scripts/release.sh`.

| Metric | Before (stable) | After, stable flags | After, optimized flags |
| --- | ---: | ---: | ---: |
| Cold one-shot p50 / p95, ms | 123.0 / 133.0 | 118.4 / 134.1 | 108.0 / 132.1 |
| First resident presentation, ms | 60.6 | 50.9 | 42.0 |
| Warm resident p50 / p95, ms | 45.7 / 52.4 | 45.1 / 60.1 | 42.6 / 51.3 |
| Visible RSS / PSS, KiB | 6,964 / 3,135 | 6,420 / 3,177 | 5,852 / 2,902 |
| Hidden RSS / PSS, KiB | 6,140 / 2,723 | 5,596 / 2,765 | 5,028 / 2,490 |
| Hidden CPU ticks over 2 s | 0 | 0 | 0 |

Against the before build, the optimized probe improved cold p50 by 12.2%,
first resident presentation by 30.7%, warm p50 by 6.9%, visible RSS by 16.0%
and hidden RSS by 18.1%; PSS fell 0.2 MiB visible and 0.2 MiB hidden (shared
page apportionment varies with desktop processes, while the private
working-set reduction is stable). Twenty warm opens plus first use took 13,
12 and 12 resident CPU ticks respectively. Separate 12 s hidden idle runs
recorded zero ticks.

With `MALLOC_ARENA_MAX=2`, the optimized hidden probe's virtual size was
72,680 KiB versus 203,752 KiB without the cap (-64.3%), and its read-write
anonymous mappings totaled 1,490,944 bytes in 12 regions versus 7,331,840
bytes in 19 regions for the before installed service (-79.7%). Hidden memory
with the cap was 4,916 KiB RSS, 2,419 KiB PSS, 1,012 KiB anonymous PSS and
1,896 KiB private dirty. The OS font
(`/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf`, 879,796 bytes)
was an 880,640-byte anonymous heap region before and a read-only `r--s`
mapping after; the mapping had 384 KiB resident after the first frame because
only touched glyph pages are paged in. User-owned or writable fonts stay on
the bounded-copy path, covered by tests. The optional service sets
`MALLOC_ARENA_MAX=2`; launched helpers remove it and the unit uses
`KillMode=process` so applications launched through Lilt survive restarts
(both verified in tests).

### Rendering, search and verification

The release render soak (500 frames, 7 rows, rotating selection) preserved
rendering speed: p50 at 1×, 1.5× and 2× was 0.386 / 0.635 / 0.880 ms before
and 0.385 / 0.640 / 0.878 ms after. Power-save frequency scaling caused
roughly ±20% run-to-run spread; the 2× figures are from four CPU-pinned runs.
Golden snapshots and font tests passed unchanged. The headless search example
built before and after is byte-identical (SHA-256
`e476665d911114d806ce0d3e0c00c20293c579954300e5ed8f7f780c5f6a1c30`), so
search performance did not change.

The default, `--no-default-features` and `--features probe` test suites,
`--all-targets` Clippy with `-D warnings`, formatting, `scripts/test-wayland.sh`,
`scripts/test-scales.sh` (100%, 125%, 150%, 200%) and the release render soak
all passed on the host. Clean Debian 13, Fedora 45, Arch Linux and openSUSE
Tumbleweed containers passed the full non-Wayland test suite and the optimized
release build. Their release sizes were: Debian 13 `54,920 + 1,021,424`
(glibc 2.39), Fedora 45 `55,656 + 1,022,192` (glibc 2.43), Arch
`54,648 + 1,021,168` (glibc 2.43) and openSUSE Tumbleweed
`55,392 + 1,022,520` (glibc 2.43). All four dropped `libgcc_s.so.1` and linked
only `libxkbcommon.so.0`, `libm.so.6` and `libc.so.6` for `lilt-ui`. Because
the font candidate list is Ubuntu/Debian-oriented, the Fedora, Arch and
openSUSE runs set `LILT_FONT` to the distribution's DejaVu Sans path for the
system-font test.

### Beta-completion feature build, December 22, 2026

The feature-complete tree on top of `79a1829` adds `Alt+1`–`Alt+0`
launching, bundled-SQLite launch history/frecency, automatic bounded font
fallback, the global SVG conversion cap and parser property tests. Built with
the same `scripts/release.sh` profile on the same host:

| Artifact | Bytes |
| --- | ---: |
| `lilt` | 54,928 |
| `lilt-ui` | 2,100,592 |
| **Both** | **2,155,520** |

## Phase 2 baseline vs Phase 6 final measurements (December 26, 2026)

Measured apples-to-apples on the same Ubuntu 26.04 x86-64 host (`rustc 1.100.1`
stable, `nightly` with `build-std=std,panic_abort` and `optimize_for_size` via
`scripts/release.sh`), comparing a clean detached worktree of Phase 2
(`feat/wayland-layer-shell`, `694e25d`) against Phase 6
(`feat/compatibility-matrix`, `1d5655c`). All Wayland timings ran sequentially
inside an isolated `dbus-run-session` + headless `mutter --headless --wayland
--virtual-monitor 1920x1080 --no-x11` with 20 synthetic `.desktop` fixtures;
no active desktop process or clipboard was touched.

### Binary sizes and dynamic library dependencies across targets

| Build / target | `lilt` (bytes) | `lilt-ui` (bytes) | Total (bytes) | `NEEDED` (`lilt-ui`) | ABI / notes |
| --- | ---: | ---: | ---: | --- | --- |
| Phase 2 native release (`694e25d`, nightly) | 56,512 | 2,160,496 | 2,217,008 | `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6` | No `libgcc_s`, no X11 `.so` |
| Phase 2 portable glibc 2.34 (recorded Phase 2) | 60,424 | 2,235,536 | 2,295,960 | `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6` | `glibc <= 2.34`, no `DT_RELR` |
| Phase 3 portable glibc 2.34 (`1d9e581`, recorded) | 60,424 | 2,386,320 | 2,446,744 | `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6` | +150,784 B for `x11rb` backend |
| Phase 6 native release (`1d5655c`, nightly) | 56,512 | 2,320,368 | 2,376,880 | `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6` | **+0 B dispatcher, +159,872 B (+7.21% total) vs Phase 2** |
| Phase 5/6 portable glibc 2.34 (AlmaLinux 9, nightly) | 60,424 | 2,400,272 | 2,460,696 | `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6` | **+164,736 B (+7.18%) vs Phase 2 portable** |
| Phase 5/6 native musl (`alpine:latest`, stable) | 324,216 | 3,056,528 | 3,380,744 | `libxkbcommon.so.0`, `libgcc_s.so.1`, `libc.musl-x86_64.so.1` | Stable Rust (no `-Zbuild-std`); no `DT_RELR`, no glibc symbols, no `libsqlite3.so` |
| Phase 5/6 ARM64 glibc (`debian:trixie`, stable cross) | 332,560 | 2,839,312 | 3,171,872 | `libxkbcommon.so.0`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6` | `ELF64 AArch64`, `LILT_PORTABLE=1`, no `DT_RELR`; ran under `qemu-aarch64` |

### Wayland startup, memory, idle CPU, and render/indexing (Phase 2 vs Phase 6)

| Metric | Phase 2 (`694e25d`) | Phase 6 (`1d5655c`) | Delta |
| --- | ---: | ---: | ---: |
| Cold one-shot (`n=30`) p50 / p95 / p99 / max (µs) | 15,866 / 16,820 / 66,000 / 66,000 | 15,746 / 16,490 / 39,415 / 39,415 | -120 µs p50 (-0.8%) |
| Resident first presentation (µs) | 20,061 | 22,648 | +2,587 µs |
| Warm resident (`n=30`) p50 / p95 / p99 / max (µs) | 22,420 / 23,734 / 24,010 / 24,010 | 23,165 / 25,012 / 26,157 / 26,157 | +745 µs p50 (+3.3%) |
| Resident idle CPU over 15 s | 0 ticks (0.0000%) | 0 ticks (0.0000%) | 0 |
| Resident RSS after warm (KiB) | 6,304 | 6,736 | +432 KiB |
| Resident PSS after warm (KiB) | 2,949 | 3,328 | +379 KiB |
| Hidden `Private_Dirty` (kB, separate probe) | 1,288 | 1,288 | 0 kB |
| Peak RSS `VmHWM` (kB, separate probe) | 7,660 | 7,704 | +44 kB |
| `VmData` (kB) | 292 | 292 | 0 kB |
| Hidden `memfd` mappings | 0 | 0 | 0 |
| Clean-FD count (`close_fds=True`, Wayland resident) | — | 10 | 0–2 stdio + Wayland/D-Bus/calloop only |
| Catalog indexing (20 apps, µs) | 329 | 211 | -118 µs |
| `renderer_init_us` (µs) | 479 | 354 | -125 µs |
| `draw_header_us` (µs) | 1,604 | 971 | -633 µs |
| `render_us` (µs) | 2,842 | 1,610 | -1,232 µs |

*Note on FD counts:* Running inside the host IDE shell inherited ~68–71 extra
file descriptors (`icudtl.dat`, `app.asar`, GPU caches), so raw harness logs
show `fds=71..78`. Auditing with `close_fds=True` confirmed Lilt itself opens
exactly **10 FDs** on both Wayland (`0..2` `/dev/null`, Wayland socket,
`eventpoll`, 3×`eventfd`, `timerfd`, D-Bus socket) and X11 (`10` before and
after 31 warm cycles).

### X11 latency & clean-FD measurements (Phase 6, private `Xvfb` 1280×800)

| Metric | Value |
| --- | ---: |
| Cold one-shot (`n=30`) p50 / p95 / p99 / max (µs) | 15,794 / 25,011 / 27,497 / 27,497 |
| Warm resident (`n=30`) p50 / p95 / p99 / max (µs) | 9,541 / 15,677 / 15,945 / 15,945 |
| Clean-FD count (before / after 31 warm cycles) | 10 / 10 |
| Resident RSS / PSS / `Private_Dirty` (kB) | 8,072 / 4,728 / 2,320 |

### Large synthetic catalog (2,000 `.desktop` entries, headless Mutter)

| Metric | Value |
| --- | ---: |
| Catalog indexing (`catalog_indexed - catalog`) | 17,376 µs (17.4 ms) |
| `renderer_init_us` | 245 µs |
| `render_us` | 1,083 µs (1.08 ms) |
| Total `present` → `frame` callback | 22,672 µs (22.7 ms) |

### 1,000-cycle lifecycle soaks (Wayland & X11)

- **Wayland (`SOAK_CYCLES=1000 ./scripts/soak.sh`, headless Mutter, 4.53 s):**
  - Baseline: `rss=8,300 KiB`, `pss=3,952 KiB`, `fds=77` (inherited), `memfds=0`
  - Cycle 300–1,000 (every 100-cycle sample identical): `rss=8,356 KiB`, `pss=3,958 KiB`, `fds=77`, `memfds=0`
  - Max FDs: `77` (0 leak), max `memfd`: `0` (0 leak). **0 bytes growth from cycle 300 to 1,000.**
- **X11 (`SOAK_CYCLES=1000 SOAK_IDLE_SECONDS=30 ./scripts/soak-x11.sh`, private `Xvfb`, 16.81 s + 30 s idle):**
  - Baseline: `rss=6,864 KiB`, `pss=3,480 KiB`, `private_dirty=972 KiB`, `vmhwm=7,300 KiB`, `fds=78`, `memfd=0`
  - Cycles 250, 500, 750, 1,000, and after 30 s idle (all five identical): `rss=7,924 KiB`, `pss=4,233 KiB`, `private_dirty=1,464 KiB`, `vmhwm=8,284 KiB`, `fds=78`, `memfd=0`
  - Open latency across 1,000 cycles: `p50=9,898 µs`, `p95=10,663 µs`, `p99=11,591 µs`, `max=15,904 µs`
  - Launches verified: `100 / 100`
  - Post-soak 30.00 s idle CPU: **`0 ticks (0.0000%)`**. **0 bytes growth from cycle 250 to 1,000 and through 30 s idle.**

### Search latency (Phase 2 vs Phase 6, `n=500`, `./scripts/bench.sh search`)

| Query | Phase 2 p50 (ns) | Phase 6 p50 (ns) | Phase 2 p95 (ns) | Phase 6 p95 (ns) |
| --- | ---: | ---: | ---: | ---: |
| `""` | 114 | 97 | 116 | 98 |
| `"t"` | 8,488 | 15,427 | 16,985 | 16,319 |
| `"te"` | 12,452 | 13,876 | 14,635 | 18,352 |
| `"term"` | 23,954 | 11,865 | 29,616 | 13,864 |
| `"bave"` | 5,233 | 4,660 | 5,878 | 4,732 |
| `"barve"` | 4,507 | 4,540 | 4,807 | 4,596 |
| `"kity"` | 3,313 | 3,387 | 3,525 | 3,448 |
| `"firfx"` | 5,284 | 5,277 | 5,633 | 5,349 |
| `"vsc"` | 3,848 | 3,769 | 4,089 | 3,910 |
| `"stng"` | 5,602 | 5,429 | 5,807 | 5,518 |
| `"chrme"` | 5,528 | 5,571 | 5,605 | 5,619 |
| `"settnigs"` | 12,256 | 11,945 | 12,636 | 12,100 |
| `"café"` | 1,947 | 1,887 | 1,990 | 1,929 |
| `"設定"` | 1,269 | 1,266 | 1,322 | 1,295 |
| `"qxyp"` | 2,595 | 2,476 | 2,619 | 2,512 |

The results are mixed. Median `t` latency rose from 8,488 to 15,427 ns and p95 for `te` rose from 14,635 to 18,352 ns, while `term` improved. These samples cannot establish the cause or distinguish run-to-run variability from a repeatable regression.

### Packaging artifact sizes and SHA-256 (`target/dist`, generated at Phase 4)

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| `lilt-0.1.0.tar.gz` (source) | 764,254 | `f9bbdaf6fe36d122fb3503a30c3cde45ee8765668c0213c86ecdee41bdb564ed` |
| `lilt-0.1.0-linux-x86_64.tar.gz` | 1,291,080 | `5e7d7c8ae5c18aef97f1babb37065e4aa98570e0b00e72d183f89230a2d99d37` |
| `lilt_0.1.0-1_amd64.deb` | 1,130,212 | `2f80c29a24923545ccc85419fc09bd1ef9a33b233bec6de0623a5e97595ba081` |
| `lilt-0.1.0-1.fc45.x86_64.rpm` | 1,288,418 | `c70123e69765685d74a5e16c5e2432d461a7a5904f5efdfb185e41b470e31ff0` |
| `lilt-0.1.0-1-x86_64.pkg.tar.zst` (Arch container, Phase 4) | 1,932,745 | Built inside `lilt-test-arch` |

*Note:* `target/dist/` artifacts were built during Phase 4 (`1200313`). They predate Phases 5 and 6. Rebuild from the exact commit being distributed and generate fresh checksums.

`lilt` still links only `libc.so.6`; `lilt-ui` links only
`libxkbcommon.so.0`, `libm.so.6` and `libc.so.6`, with SQLite compiled in
statically (no `libsqlite3.so` and no `libgcc_s.so.1`). The increase over the
1,076,376-byte optimization build is mostly bundled SQLite plus the new
history, fallback-font and SVG-worker code. The startup, memory, idle-CPU and
rendering figures above were measured on `79a1829` before these features; the
new build's hidden-state bounds were checked by the lifecycle soak below, but
the latency benchmark was not repeated for this change.

A 500-cycle `scripts/soak.sh` run in a private headless Mutter session on the
feature tree bounded hidden RSS at 8,404 KiB (baseline 8,340), PSS at 4,314 KiB
(baseline 4,307), file descriptors at 9 (max 9, baseline 9) and `memfd`
mappings at 0, with persisted history verified. `./scripts/bench.sh search`
rebuilt against the frecency-aware index reported worst p50/p95 of
21.3/24.9 µs (`t`) across the 15 inputs, still well under the 1 ms target.

### PNG icon memory fix, December 22, 2026

Querying real applications exposed a retained-memory jump after the
beta-completion build. Small 30×30 icons were being decoded from source PNGs
up to 1024×1024 through `tiny-skia::Pixmap::decode_png`, allocating full-size
decoded and resize buffers that glibc kept in anonymous arena mappings after
they were freed. `src/ui/icons.rs` now decodes non-interlaced PNGs row-by-row
with the direct optional `png` 0.18 dependency and downscales directly into
the cached target; interlaced and APNG inputs retain the full-decode fallback.
A parity test compares streaming output with full decode plus resize across
RGB/RGBA/grayscale/alpha/palette/16-bit, equal-size, downscale and upscale
cases.

Controlled before/after runs used the release test harness in an isolated
`dbus-run-session`, with the same cloned history, desktop fixtures and real
application icons, issuing queries `a`, `e` and `m`:

| Metric | Before | After |
| --- | ---: | ---: |
| Hidden baseline anonymous, KiB | 900 | 896 |
| Post-`a` anonymous, KiB | 1,300 | 956 |
| Post-`e` anonymous, KiB | 2,836 | 1,064 |
| Post-`m` anonymous, KiB | 3,112 | 1,260 |
| Post-`m` RSS, KiB | 10,656 | 8,852 |
| Post-`m` PSS, KiB | 6,862 | 5,058 |

The rebuilt stripped release executables are `lilt` 54,928 bytes and `lilt-ui`
2,110,576 bytes (**2,165,504 bytes / 2.07 MiB** total). A fresh restarted
hidden service measured 4,216 KiB RSS, 1,773 KiB PSS, 848 KiB
anonymous/private-dirty memory, 10 file descriptors and zero `memfd`
mappings. A post-fix 500-cycle `scripts/soak.sh` run bounded hidden RSS at
8,112 KiB (baseline 8,048), PSS at 3,456 KiB (baseline 3,450), file
descriptors at 9 and `memfd` mappings at 0. Locked formatting, Clippy and test
matrix runs for default, no-default and probe features, the streaming PNG
parity and malformed-input tests, `scripts/test-wayland.sh`,
`scripts/test-scales.sh` and the 500-cycle soak all passed.

## Branch comparison, December 19, 2026

Tested on Ubuntu 26.04 x86-64 in the same GNOME Wayland session. The builds used
stable Rust, locked dependencies and one Cargo job. The GTK comparison is
`main` at `16906e1`. The Wayland comparison uses the release at `0ce30a8`
and the revised release at `a78c5b2`. Baseline probe instrumentation counted
resident CPU ticks and sampled visible memory after the original frame timestamp.
The normal release binaries contain no probe.

| Metric | main | tiny-memory before | tiny-memory after |
| --- | ---: | ---: | ---: |
| Dispatcher + UI, bytes | 854,176 | 2,263,928 | 1,767,192 |
| Hidden RSS / PSS, KiB | 117,728 / 38,606 | 6,508 / 3,670 | 6,084 / 3,224 |
| Visible RSS / PSS, KiB | 117,660 / 45,635 | 7,544 / 4,189 | 7,120 / 3,743 |
| Idle CPU ticks over 12 s | 0 | 0 | 0 |
| Resident CPU ticks for first use + 20 warm opens | 49 | 13 | 15 |
| First resident presentation, ms | 318.06 | 73.42 | 48.29 |
| Fresh process p50 / p95, ms | 369.78 / 405.41 | 117.99 / 173.58 | 144.63 / 164.96 |
| Warm p50 / p95, ms | 25.15 / 30.38 | 54.33 / 65.39 | 56.09 / 92.07 |

The activation table uses 20 new processes with filesystem caches available,
then one first resident presentation and 20 timed warm opens at 150 ms intervals.
The parent starts timing before dispatch. GTK reports after-paint. The direct
Wayland probe reports the compositor frame callback on a fresh toplevel.
These endpoints differ, so they cannot establish a precise cross-branch
difference in time to visible pixels. Memory is the median of the warm frame
samples and one post-idle sample from `smaps_rollup`. RSS includes shared
pages. PSS apportions them. CPU is measured in the resident process at 100 Hz,
including probe overhead and excluding dispatchers, subprocesses and compositor.
Zero observed idle ticks does not exclude activity below timer resolution.
The direct Wayland probe had ten file descriptors and zero mapped memfd regions
both before first use and after the last hide.

### Startup and CPU

A second pair in reverse order gave fresh-process medians of 150.10 ms
for the revised binary and 98.84 ms for the original. Across both orders,
using nearest-rank percentiles from 40 samples per version, **cold p50
regressed from 113.44 to 150.10 ms** and p95 moved from 173.58 to 170.43 ms.
Warm p50 moved from 55.85 to 57.52 ms and p95 from 82.09 to 92.07 ms.
The second pair used 15 CPU ticks per resident over 21 presentations on
both versions. The 100 ms cold and 16 ms warm latency targets remain open.

A separate trace with 25 warm requests measured a median 10.75 ms from
creating the new surface to configure, 2.81 ms drawing, and 43.32 ms
from the commit marker to the frame callback. These medians describe
separate stages and do not sum to a single observed frame. The callback
wait dominates warm latency. Cold traces also showed substantial variation
in setup before presentation and about 14 ms of icon work on the first
draw. A one-shot experiment moved the initial protocol synchronization
into the first configure wait. It delivered keyboard focus on all 31 probe
frames but still took 144 ms at cold p50. The original synchronization
was retained. No compositor changes or global keyboard injection were used.

### Search

The same 1,000-app fixture ran five times per version with order alternating.
Each run used 50 warmups and 500 timed searches per input. Numbers are the
medians of the five p50 and p95 values in microseconds.

| Input | main | tiny-memory before | tiny-memory after |
| --- | ---: | ---: | ---: |
| `te` | 48.08 / 76.97 | 61.88 / 86.74 | 19.30 / 24.31 |
| `term` | 36.16 / 40.65 | 37.95 / 46.54 | 31.79 / 40.64 |
| `settnigs` | 40.87 / 50.15 | 38.48 / 45.99 | 22.43 / 25.30 |
| Slowest p50 across 15 inputs | 48.08 | 61.88 | 31.79 |

The slowest p50 fell by 48.6%. Some inputs regressed. For example, `stng`
increased from 7.65 to 14.73 µs. The median of the 15 input medians went
from 11.10 to 12.72 µs. The extra short-query filter costs eight bytes per
indexed name. The tests compare pruned search against full sorting for all
visible limits, and compare 130,050 bounded distances with the banded matcher.

### Size and rendering decisions

The two final stripped files are 320,008 and 1,447,184 bytes. The combined
size fell 496,736 bytes (21.9%). **The target below 1,000,000 bytes was missed.**
`size -A` reports 1,037,756 bytes of UI machine code alone and another 219,880
bytes of read-only data. The UI links its Wayland client, rasterizer, font
parser and Unicode support statically. GTK relies on large system libraries
shared with the desktop. File size alone understates that runtime cost.

The smallest stable trial totaled 1,649,352 bytes. A size-focused render
trial took 1.47 ms at 2× compared with 0.67 ms originally. The final profile
prioritizes rasterization speed and keeps the rest compact. Full LTO increases
link work. Packed relative relocations require loader support, and release
panics abort. See [build trade-offs](engineering.md#build-profiles-and-trade-offs).

| Offscreen rendering p50 / p95, ms | Original | Final |
| --- | ---: | ---: |
| 1× | 0.269 / 0.409 | 0.246 / 0.754 |
| 1.5× | 0.427 / 0.662 | 0.384 / 0.419 |
| 2× | 0.669 / 1.168 | 0.764 / 0.874 |

Each scale used 500 timed redraws after warmup, with seven rows, fallback
icons and rotating keyboard selection. These runs measure CPU rendering into
an existing bitmap. They exclude window creation, loading desktop icons and
compositor latency. The absolute values varied with host load.

### Verification and reproduction

The default, headless and probe builds passed tests and Clippy with warnings
denied. The suite includes a 4,096-entry ranking stress test, 500 edit/reset
cycles, stale metadata, XDG precedence, malformed launch fields, failing
and successful helper stubs, duplicate bus ownership, mapped keyboard
readiness, repeat suppression, Unicode, selection wrapping, dismissal,
reactivation and release of shared-memory mappings. Rendering checks cover
6–8 rows at 1×, 1.25×, 1.5× and 2×. The GNOME session reported ten enabled
and ten active extensions, including Blur My Shell version 80. This is a
status check. Individual extension behavior was not exhaustively tested.

Verification added on December 20, 2026 extended coverage without changing the
release profile or the historical measurements above. Renderer regression
tests assert visible text pixels for app names, placeholder, query and Escape
state, compare deterministic 6/7/8-row, selection, empty-results and
launch-error goldens under `tests/fixtures/render/`, check caret visibility and
reject blank-gap, corrupt and oversized font files. `xkbcommon` tests build
real US, US-international, French, German and Russian keymaps and cover dead
keys, compose, AltGr, numpad Enter, Escape, repeat and editing shortcuts;
bounded clipboard tests and an opt-in live clipboard test cover `Ctrl+V`.
Private-fixture tests exercise real desktop entries (including terminal,
D-Bus-activatable, localized, Flatpak and Snap entries, symlinks, unreadable,
malformed and oversized files), catalog refresh, `gio launch` helpers,
install/upgrade/uninstall lifecycle and fake-bus service failure/restart
paths. `scripts/test-scales.sh` exercises 100%, 125%, 150% and 200% fractional
scales in a private headless Mutter session, and `scripts/test-wayland.sh`
reruns the live resident/one-shot/keyboard checks. Clean Debian 13, Fedora 45,
Arch Linux and openSUSE Tumbleweed containers built the release binaries and
passed the full non-ignored test suite with locked stable Rust 1.95.0; only
Ubuntu 26.04 had a live GNOME Wayland session. These checks validate the
current tree and do not alter the measured benchmark results above.

```sh
./scripts/release.sh
stat -c '%s %n' target/release/lilt target/release/lilt-ui
./scripts/bench.sh search
LILT_MEMORY=1 SAMPLES=20 IDLE_SECONDS=12 ./scripts/bench.sh activation
LILT_TIMING=1 LILT_WARM_ONLY=1 SAMPLES=25 ./scripts/bench.sh activation
CARGO_BUILD_BUILD_DIR="$PWD/target" ./scripts/test-wayland.sh
cargo +stable test --locked --release --bin lilt-ui render_soak -- --ignored --nocapture
cargo +stable test --locked --all-targets
./scripts/test-scales.sh
desktop-file-validate packaging/local.lilt.Launcher.desktop
# Regenerate the deterministic renderer goldens after an intentional change:
LILT_UPDATE_GOLDENS=1 cargo +stable test --locked --bin lilt-ui ui::draw::tests::golden_snapshots
```

Raw logs are local under `measurements/branches/`. The primary comparison
uses `main-probe-repeat-*`, `tiny-original-repeat-*` and `tiny-final-*`.
The reversed runs use `*-reverse-*`. The five search runs use `*-search-1`
through `*-search-5`. The pre-change test harness was built with matching
probe counters. The historical installed-service numbers below describe
an earlier version. This comparison did not install a launcher or change
the shortcut, service, GNOME Shell configuration or extension settings.

## Historical measurements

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
