# Lilt size, runtime and indexing — answers

> Historical snapshot. See [current architecture](../ARCHITECTURE.md), [desktop reports](compatibility-matrix.md) and [benchmark methods](benchmarks.md#ci-benchmarks) for the current build.

Snapshot: `feat/beta-completion` at `f64fc4e`, Ubuntu 26.04 x86-64, GNOME Wayland.
All numbers below are from the installed release binaries and the currently running resident process unless marked as an estimate.

## Numbers at a glance

| Thing being measured | Value | What it means |
| --- | ---: | --- |
| `lilt` (dispatcher) | 320,496 bytes = 0.306 MiB = 0.320 MB | Runs briefly for Alt+Space, sends D-Bus activation, exits |
| `lilt-ui` (UI + resident) | 1,524,880 bytes = 1.454 MiB = 1.525 MB | Wayland window, catalog, search, rendering |
| **Both binaries on disk** | **1,845,376 bytes = 1.760 MiB = 1.845 MB** | Actual installed executable size |
| Current resident RSS | 8,420 KiB = 8.22 MiB | All resident pages, including shared libraries |
| Current resident PSS | 5,573 KiB = 5.44 MiB | Shared pages divided proportionally |
| Current resident private dirty/anonymous | 4,388 KiB = 4.29 MiB = 4.49 MB | Unique writable working set; roughly what System Monitor displays |
| Current resident `VSZ` | 209,028 KiB = ~204.1 MiB | Reserved virtual address space, mostly unused |
| Earlier `VSZ` reading | 338,800 KiB = ~330.9 MiB | Still virtual reservations, not physical RAM |
| `systemctl status lilt.service` memory | 690.6 MiB | Whole cgroup, **including apps launched by Lilt**, not the `lilt-ui` process |

### Metric definitions

- **File size / disk size:** bytes in the executable. This is not RAM use.
- **VSZ (virtual size):** address space reserved by the process. Most of it may never be touched and consumes no physical RAM. glibc reserves 64 MiB of virtual space per malloc arena on x86-64.
- **RSS (resident set):** physical pages currently mapped, including shared library pages. It overcounts shared pages.
- **PSS (proportional set size):** shared pages divided among the processes using them. Better estimate of real memory cost.
- **Private dirty / anonymous:** writable pages owned only by Lilt. This is the closest match to System Monitor's per-process memory figure.
- **Cgroup memory:** memory of a systemd unit and every descendant process. A resident `lilt.service` launches applications as its children, so `systemctl status` also counts those apps (currently Kitty and Brave), which is why it can suddenly report hundreds of MiB.

The earlier 2.9 MB and current 4.49 MB private-memory readings are not a new leak: the earlier reading was 2,784 KiB (2.72 MiB / 2.85 MB) after fewer presentations; the current reading is after about 12 hours and more cache population. The lazy caches are bounded (font 860 KiB, icons up to 2 MiB, glyphs up to 2 MiB), so the figure should plateau rather than grow forever.

---

## 1. Why are we "pushing a literal font" on installation? Why not let it fetch the OS font?

**No font is installed or embedded.** The installer copies only:

- `~/.local/bin/lilt`
- `~/.local/bin/lilt-ui`
- `local.lilt.Launcher.desktop`
- the optional user config
- optionally `lilt.service`

The repository contains only two test fonts under `tests/fixtures/`; they are not in the release binaries and are not installed. The release binary contains font **path strings**, not font bytes.

At runtime `Renderer::new()` already uses the operating system's font:

1. `$LILT_FONT` if set.
2. `/usr/share/fonts/opentype/cantarell/Cantarell-VF.otf`
3. `/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf`
4. `/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf`
5. `/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf`

It verifies that the candidate renders visible glyphs. On this host Cantarell-VF is rejected (it is a variable font, and `ttf-parser` is built without variable-font support), so it selects AdwaitaSans-Regular.ttf. The 860 KiB anonymous mapping seen in `/proc` matches that OS file being read into a `Vec<u8>` and retained for lazy glyph rasterization.

So the 860 KiB is **OS font data loaded into RAM**, not a font shipped with Lilt. Caveat: selection is path-based, not fontconfig-based; a minimal system that only has variable Cantarell and no other listed font needs `LILT_FONT` or another installed font.

## 2. Is Lilt using OS shared libraries, and would sharing more make it more optimized?

Current dynamic dependencies (`readelf -d`):

- `libc.so.6`
- `libm.so.6`
- `libgcc_s.so.1`
- `libxkbcommon.so.0`

Everything else is statically linked into the Rust binary: the Wayland client/backend, Smithay Client Toolkit, calloop, tiny-skia, PNG/deflate/CRC, ttf-parser, Unicode normalization, and the used parts of Rust's `std`/`core`/`alloc`.

`gio`, `gdbus` and `rsvg-convert` are **external helper processes**, not linked libraries:

- `gio launch` / `gdbus call` only when launching an application.
- `rsvg-convert` only when a selected icon is SVG/SVGZ.

Sharing more libraries would reduce the executable file size, but not automatically make Lilt faster or lighter:

- Low-level system libraries such as `libwayland-client`, `libpng`/`miniz`, `zlib`, FreeType or pixman could replace statically linked Rust code and cut file size.
- But that adds runtime dependencies, dynamic relocation work and usually maps extra library pages into Lilt; if no other running process shares those pages, total PSS can go up.
- It also reintroduces C ABI/version/portability constraints and FFI (`unsafe`) that the current pure-Rust UI avoids.
- The current split is already a deliberate tradeoff: small RSS/startup and self-contained behavior in exchange for a larger executable.

For the 1 MB file-size goal, system libraries are one of the few remaining big levers, but they are a design change, not a free optimization.

## 3. Is the catalog specific to my 84 apps, or will it pick up apps automatically on Fedora or any other OS?

It is generic. There is no hardcoded application catalog in the runtime.

`src/catalog.rs` builds its roots from:

- `$XDG_DATA_HOME`, normally `~/.local/share`
- each entry in `$XDG_DATA_DIRS`, normally including `/usr/local/share`, `/usr/share`, and desktop-specific export directories

Then it scans `<root>/applications/*.desktop`. On this host `XDG_DATA_DIRS` already includes:

- `~/.local/share/flatpak/exports/share`
- `/var/lib/flatpak/exports/share`

So Flatpak exports are picked up automatically when those paths are in `XDG_DATA_DIRS`; Snap exports work the same way when snapd's desktop directory is present in `XDG_DATA_DIRS`.

It parses real desktop entries and applies normal visibility/precedence rules: user overrides, `Hidden=true` tombstones, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `TryExec`, localized `Name[...]`, Flatpak/Snap entries, symlinks, malformed/oversized files ignored, and so on. On a Fedora machine with 150 desktop entries it will discover those 150 entries in that machine's locale/desktop environment; nothing is tied to this host's 84 entries.

## 4. If I install an app via apt/deb/Flatpak, how long until Lilt indexes it? Reboot needed?

No reboot and no persistent database.

- On the first presentation, Lilt scans the XDG application directories, parses `.desktop` entries and builds an in-memory sorted search index.
- On every later presentation, `Catalog::refresh()` checks:
  - modification times of the application directories;
  - if directories are unchanged, the `ctime`, inode and size of each known `.desktop` file to detect in-place edits.
- If a file was added/removed, the directory mtime changes and Lilt re-lists/reparses. If a file was edited, its metadata changes and Lilt reparses.
- The refreshed list is re-indexed in memory.

Practical behavior:

- Install an app, then press Alt+Space: it should be present on the very next open.
- If the Lilt panel is already open while you install the app, it updates on the next presentation (close/reopen or next activation).
- There is no inotify watcher and no background indexing daemon; idle CPU is zero between opens.
- Time to notice is just the next directory scan/parse, milliseconds; it is part of the normal activation path (warm activation measured 43.8–56 ms including Wayland configure/render; cold process 89–145 ms including process startup and first frame).
- If an app installs its `.desktop` file into the standard paths already in `$XDG_DATA_DIRS` (normal apt/deb/Flatpak/Snap integration), no logout is needed. A brand-new export directory not present in the session's `XDG_DATA_DIRS` would require the session environment to be updated.

This refresh behavior is covered by tests for Flatpak edits, additions and removals.

## 5. Why is `.text` so large, what is in it, and what can be reduced? What about `.rodata`?

Current `lilt-ui` section layout:

| Section | Bytes | KiB | Share of `lilt-ui` | Contents |
| --- | ---: | ---: | ---: | --- |
| `.text` | 1,098,940 | 1,073.2 | 72.1% | Machine code |
| `.rodata` | 222,632 | 217.4 | 14.6% | Strings, lookup tables, constants |
| `.eh_frame` + `.eh_frame_hdr` + `.gcc_except_table` | 120,400 | 117.6 | 7.9% | Unwind/backtrace metadata |
| `.data.rel.ro` | 63,168 | 61.7 | 4.1% | Relocated tables, vtables, protocol interface tables |
| Other headers/relocations/data | ~19,740 | ~19.3 | 1.3% | ELF bookkeeping |
| **Total** | **1,524,880** | **1,489.1** | **100%** | |

Approximate `.text` attribution from the optimized release symbol table (percentages of attributed code; small alignment/unnamed code accounts for the remainder):

| Code owner | KiB of `.text` | Share | Why it exists |
| --- | ---: | ---: | --- |
| tiny-skia + tiny-skia-path | 269.9 | 25.3% | Glyph outline rasterization, rounded paths, strokes, PNG decode/encode support |
| Rust core + std + alloc | 319.2 | 29.9% | Runtime, collections, I/O, threads, process launching, formatting |
| Lilt crate (`lilt` + `lilt_ui`) | 139.5 | 13.1% | Catalog, search, UI event loop, drawing, D-Bus service |
| Wayland client/backend/SCTK/calloop/rustix | ~131.8 | 12.4% | Wayland protocol, event loop, keyboard/seat, SHM buffers |
| png + fdeflate + miniz_oxide + crc32fast + adler32 | 64.5 | 6.0% | PNG icon decode (and test encode) |
| ttf-parser | 37.3 | 3.5% | Font table and glyph outline parsing |
| gimli + rustc_demangle + addr2line | 62.3 | 5.8% | Backtrace symbolization/panic diagnostics |
| unicode-normalization | 1.8 (+ tables elsewhere) | 0.2% | Unicode compatibility/case-fold tables |
| Other | ~32 | ~3% | bitflags, hashbrown, small helpers |

`.rodata` is 217 KiB. About 42 KiB of it is printable strings (error/UI text, font paths, icon theme/directory names, Wayland protocol names, panic/backtrace messages and source paths). The rest is tables and constants: Unicode normalization tables, the 16 KiB CRC32 table, PNG/deflate/renderer/font constants and lookup data.

### What can be reduced, and the tradeoffs

| Change | Approximate saving | Tradeoff | Evaluation |
| --- | ---: | --- | --- |
| Remove backtrace symbolization and unwind tables (`panic_immediate_abort`, no `gimli`/`addr2line`/`rustc_demangle`, `-C force-unwind-tables=no`, `build-std`) | ~200–350 KiB across both binaries | Loses useful Rust panic backtraces; requires nightly `build-std`/flags; needs cross-distro relinking validation | **Best first target.** No normal runtime behavior or rendering speed lost |
| Global size optimization (`opt-level="z"` including tiny-skia/ttf-parser) and disable tiny-skia `simd` | ~100–200 KiB | Slower first-frame rasterization; an earlier size-focused trial measured 1.47 ms vs 0.67 ms at 150% scale | Worth testing, but it works against the "super fast" goal; measure before keeping |
| Replace tiny-skia with a targeted rasterizer: SDF/scanline for rounded rects, borders, circle/line; `ab_glyph_rasterizer` or a tiny scanline rasterizer for glyph outlines; use `png` crate directly for icons | Net ~180–260 KiB (tiny-skia is ~270 KiB text plus constants) | Engineering effort and visual regression risk; golden image/scale tests must be revalidated; likely similar or faster because Lilt only draws simple shapes and blits glyph coverage | **Biggest practical size lever while staying pure Rust and keeping features** |
| Replace PNG/deflate stack with a smaller decoder or system zlib/libpng | ~20–50 KiB | System dependency + FFI, or risk of broken PNG icons; SVG still needs PNG output from `rsvg-convert` | Low priority; modest payoff |
| Replace SCTK/calloop with direct minimal Wayland bindings or system `libwayland-client` | ~40–100 KiB | High protocol/event-loop complexity; extra system dependency or large rewrite | Not worth it for this size target unless rewriting anyway |
| Replace ttf-parser with system FreeType | ~37 KiB code, plus font mmap | Adds `libfreetype` (and likely fontconfig) runtime dependency and FFI; library pages increase RSS/startup | Only attractive if already moving to system libraries for raster/font |
| Drop Unicode normalization/case-folding tables | Potentially tens to ~100+ KiB of rodata; must be measured | Breaks accent-insensitive and non-Latin search behavior (`café`, `設定`, compatibility forms) | Do not trade this away for a relatively small saving |
| Merge `lilt` and `lilt-ui` | No real size win; combined still similar/larger, hot path gets worse | Every Alt+Space would load/start the full UI binary instead of the 0.32 MB dispatcher | **Reject** |
| Rewrite in C / link GTK-era or large system libs to minimize file size | Could reach ≤1 MB | Loses safe-Rust codebase, self-contained behavior, portability and likely increases RSS/startup | Only if a hard ≤1 MB is worth a major rewrite |

### Realistic size path

Starting from **1.845 MB** total:

1. **Low-risk compile/runtime cleanup** (no backtrace/unwind, build-std size features, ICF/linker GC): roughly **1.45–1.60 MB** total. No feature loss.
2. **Plus targeted rasterizer replacement** (remove tiny-skia/tiny-skia-path, keep PNG/font/Unicode): roughly **1.20–1.40 MB** total. Still pure Rust and full-featured, but needs rendering revalidation.
3. **Plus aggressive std/PNG/Wayland/runtime cuts or system libraries**: roughly **0.95–1.20 MB**, at the edge. Reaching ≤1.0 MB reliably with full Unicode search, SVG/PNG icons, Wayland keyboard support and cross-distro portability likely requires either system shared libraries or dropping a feature (or a larger rewrite).

Compiler flags alone will not take the current design from 1.845 MB to 1 MB; the rasterizer/runtime objectives are the structural items.

## 6. What is tiny-skia and what is the PNG code doing? Are they necessary? Alternatives? Bottlenecks?

- **tiny-skia** is a pure-Rust 2D software rasterizer (a subset of Skia). It renders paths/shapes into CPU pixel buffers.
- Lilt does **not** use it for the whole panel: panel backgrounds, text alpha blending, icon blitting, row highlights and icon scaling are already hand-written direct pixel loops.
- tiny-skia is used for:
  - rasterizing glyph outlines into small anti-aliased coverage bitmaps, which are then cached and manually blitted;
  - rounded rectangles/borders (search field, selection highlight, fallback icon) and strokes (magnifier, chevron, fallback glyph);
  - PNG decoding through its `png-format` feature (encoding is only needed by tests).
- **PNG code** decodes system PNG icon files (and PNG output from `rsvg-convert` for SVG icons) into premultiplied RGBA pixels, which Lilt downscales/caches and manually blits. It is necessary for PNG icons and for SVG conversion today.

Bottleneck assessment:

- Rendering is not the primary activation bottleneck: measured offscreen rendering is p50 ~0.25 ms at 1×, ~0.38 ms at 1.5×, ~0.76 ms at 2×. Warm activation is ~44–56 ms, dominated by creating/configuring a fresh Wayland toplevel and waiting for the frame callback.
- Glyph outline rasterization happens only on first use of a character at a pixel size; afterwards glyph bitmaps are cached (up to 512 entries / 2 MiB).
- Icon decoding happens only on first use of an icon; PNG decode is synchronous during rendering, while SVG conversion runs asynchronously on a worker via `rsvg-convert` with timeout/size bounds. The cache is bounded to 96 entries / 2 MiB.
- tiny-skia's general rasterizer is overpowered for Lilt's small shape set, so it is a size cost more than a runtime bottleneck.

Alternatives:

- Keep tiny-skia: simplest, proven, already fast enough.
- Replace it with a tiny targeted rasterizer as described in question 5: best pure-Rust size option, moderate revalidation risk.
- Use system Cairo/pixman/FreeType: smaller Lilt binary, but adds shared-library dependencies and FFI; Cairo/GTK stacks hurt RSS and startup, while low-level pixman/FreeType are more reasonable if system dependencies are acceptable.
- Drop PNG/SVG support: would save code but break most real icon themes; not acceptable for a launcher.

## 7. `ttf-parser` also looks big — same evaluation

Actual release `.text` contribution is only **37.3 KiB (3.5%)**, so it is not one of the main size problems. It may consume some additional tables/rodata.

What it does:

- Parses the selected OS font's tables: character map (`cmap`), glyph outlines (`glyf` or CFF), horizontal metrics, units/ascender/descender, and glyph IDs.
- Lilt itself converts outlines to paths and rasterizes them through tiny-skia.
- It is already built minimally: `default-features = false`, only `std`; no OpenType layout, Apple layout, glyph names, or variable-font support. That is why variable Cantarell-VF is rejected.

Necessity/alternatives:

- Needed for arbitrary Unicode app names and dynamic text; shipping pre-rendered glyphs is not practical.
- `ttf-parser` is already one of the smaller pure-Rust options. `swash`/`fontdue`/`ab_glyph` are comparable or larger, and adding shaping (`rustybuzz`) would grow significantly.
- FreeType as a system shared library would remove ~37 KiB of parser code (and could rasterize glyphs itself, helping remove tiny-skia), but adds a dynamic dependency, FFI/unsafe boundary and likely more mapped RSS. It does give robust font/variable-font support and can use fontconfig.
- Removing CFF support or writing a TrueType-only parser might save a small amount, but breaks OTF/CFF fonts and adds maintenance risk for little gain.
- **Conclusion:** keep it; optimize the rasterizer/runtime before touching `ttf-parser`. If moving to system FreeType for other reasons, revisit.

## 8. Why is VSZ 330 MB when the process is supposedly 6–7 MB? What is VSZ?

VSZ is virtual address space, not physical memory. It includes reservations that consume no RAM until touched.

On this x86-64 glibc host:

- Each glibc malloc arena reserves ~64 MiB of virtual address space.
- The current process has 3 such `---p` PROT_NONE guard mappings (~63.87 MiB each = ~191.6 MiB virtual) even though it has only 2 threads now; glibc retains arenas created by earlier worker threads (icon/SVG/launch/paste workers).
- Earlier it had 5 arenas, giving ~320 MiB of reservations plus normal mappings ≈ 330 MiB VSZ.
- Current VSZ is 209,028 KiB (~204 MiB): ~191.6 MiB arena reservations + ~3.1 MiB heap + ~6 MiB shared libraries/executable + thread stack/guard mappings. Only ~8.4 MiB of that is resident RSS; private dirty is ~4.3 MiB.

If desired, setting `MALLOC_ARENA_MAX=2` (or `1`) in the service environment caps the virtual reservations; it changes VSZ, not real RAM use.

Separately, `systemctl status lilt.service` currently reports ~690 MiB because the unit's cgroup includes Kitty and Brave, which were launched by Lilt and inherited the service cgroup. The `lilt-ui` process itself is only ~8.4 MiB RSS / ~5.6 MiB PSS. That cgroup inheritance also means stopping/restarting the service can affect launched apps under systemd's default `KillMode=control-group`; this is a separate operational issue worth fixing later (e.g. `KillMode=process`, launching via a transient scope, or using on-demand mode).

## 9. Does Lilt store icons in the executable or resolve them from the system?

It resolves icons from the system at runtime. No icon image data is embedded in either executable.

A catalog `App` stores only:

- desktop ID
- display name
- optional icon name/description (a string from the `.desktop` file)

At runtime `src/ui/icons.rs`:

- searches XDG icon roots/themes (`$XDG_DATA_HOME/icons`, `$XDG_DATA_DIRS/icons`, `~/.icons`, `/usr/share/pixmaps`),
- follows theme `Inherits=` chains from seed themes (`Yaru`, `Adwaita`, `hicolor`, `gnome`, etc.),
- prefers pre-rendered PNGs, decodes them, downscales/caches the pixels,
- runs `rsvg-convert` asynchronously for SVG/SVGZ files,
- draws a neutral rounded-square fallback if the icon is missing or fails.

The installed desktop entry's `Icon=system-search-symbolic` is also an OS-provided icon name. The two icon/font fixtures in `tests/fixtures/` are test-only and not installed.

## 10. Is "Lilt: could not connect to Wayland: Could not find wayland compositor" fixed? Do you need help?

It is mitigated by the resident unit retry and was demonstrated working on the last login:

```text
15:51:17 systemd: Starting lilt.service
15:51:17 lilt-ui: Lilt: could not connect to Wayland: Could not find wayland compositor
15:51:17 systemd: Main process exited, status=1/FAILURE
15:51:18 systemd: Scheduled restart job, restart counter is at 1
15:51:20 systemd: Started lilt.service
```

The service has been active for over 12 hours since then, with `NRestarts=1`. The current unit has `Restart=on-failure`, `RestartSec=1`, `StartLimitBurst=15`, `StartLimitIntervalSec=30`, so it retries through a short compositor-start race at login.

It is not a mathematically complete fix:

- If the compositor takes longer than the retry window (~15 attempts / 1 s apart), or the systemd user environment never imports `WAYLAND_DISPLAY`, it can still fail.
- No help is needed right now. If it recurs after a future login, collect:

```sh
systemctl --user status lilt.service --no-pager
journalctl --user -u lilt.service -b --no-pager
systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR|XDG_CURRENT_DESKTOP)='
```

Then the next step would be a small `ExecStartPre` wait for the Wayland socket/env, a longer retry window, or using on-demand mode instead of the login service. No code was changed for this answer.

## 11. Instead of shipping an 800 KiB font, what options get rid of it? (Not about choosing a different font)

Again, no font is shipped. If the goal is to avoid keeping an 860 KiB **copy of the OS font in Lilt's anonymous memory**, the options are:

1. **Memory-map the OS font file (`mmap`) instead of `fs::read`.** Keep using the same OS font path, map it read-only with `memmap2` (already present transitively), and parse directly from the mapped bytes. The 860 KiB moves from private anonymous dirty memory to file-backed, evictable/shared page-cache pages; System Monitor's private-memory number drops. This is the lowest-risk, most direct answer. It keeps the same font appearance and avoids copying font data into Rust heap memory.
2. **Use system FreeType/Fontconfig.** FreeType loads/maps faces itself and fontconfig picks the system font reliably; Lilt could drop ttf-parser/font bytes, at the cost of shared library dependencies, FFI, library RSS and startup work.
3. **Parse on demand and release the font buffer.** Re-open/re-read the font only when an uncached glyph is needed. Saves idle memory but adds disk I/O/reparse latency whenever a new character or size appears; bad for responsiveness and complexity.
4. **Ship/embed a tiny bitmap font or subset.** This is the only option that truly embeds font data; it would not save binary size for broad Unicode and would degrade appearance/compatibility. Not recommended.
5. **Status quo:** retain 860 KiB of anonymous memory once lazily loaded, bounded and simple. Acceptable for most users, but `mmap` is a clean future improvement.

## 12. Can query editing be optimized?

It is already small and fast; there is no urgent bottleneck:

- Query is capped at 96 characters; typed/pasted text is sanitized, control chars skipped, line breaks/tabs mapped to spaces on paste, clipboard reads capped at 64 KiB.
- ASCII normalization has a no-allocation fast path; non-ASCII normalization allocates only then.
- Search scans a prebuilt index with fixed-size result arrays and two 64-bit prefilters, avoiding per-keystroke index rebuilds and heap result allocations.
- Measured search on a synthetic 1,000-app index: slowest query (`settnigs`) p50 79 µs, p95 107 µs, max 120 µs; at 84–150 apps this is far lower.
- Offscreen full redraw is ~0.25 ms at 1× / ~0.76 ms at 2×; glyph/shape caches avoid re-rasterizing on each keystroke.

Possible optimizations and tradeoffs:

- Keep an edit character count in state instead of `query.chars().count()` on every insertion (micro-optimization; query is ≤96 chars).
- Incremental filtering from previous hits on append/backspace to avoid rescanning all apps (reduces already-small search time, adds state/bug surface).
- Redraw only the rows/field that changed instead of full frame (saves some CPU at 2×, adds complexity; full redraw is already sub-millisecond offscreen).
- Avoid re-normalizing query on unchanged presentation; negligible.
- Bottleneck is startup/Wayland configure/first frame, not query editing. Any speed work should target first-frame path/paint, not the search editor.

## 13. With 84 apps, will 150 apps increase the index size? By how much? Can we reduce it? Bottlenecks?

Yes, linear in app count, but small.

The in-memory `Index` keeps a sorted `Vec<(Key, App)>`:

- `App`: `id: Box<str>`, `name: Box<str>`, optional `icon: Box<str>` (~48 bytes struct plus heap strings).
- `Key`: normalized name as `Box<[char]>` (4 bytes per character), word-start offsets `Box<[usize]>`, plus two `u64` masks (~48 bytes struct plus heap allocations).
- No persistent index file, no `.desktop` file handles held open, no duplicate full copies of entries beyond the normalized key.

Rough estimate with allocator overhead: ~0.25–0.5 KiB per app → about **20–40 KiB for 84 apps** and roughly **35–70 KiB for 150 apps**; adding 150 instead of 84 adds on the order of **15–30 KiB** (exact value depends on app-name/icon lengths). That is negligible next to the ~860 KiB system font and up to ~4 MiB of bounded glyph/icon caches.

Why it grows: every app stores its strings plus normalized character array, word boundaries and prefilter masks; vector capacity can jump at powers of two.

How it could be reduced (tradeoffs):

- Store normalized text as UTF-8 `Box<str>` instead of `Box<[char]>`: ~3–4× smaller for ASCII text released from the char buffer, but matching becomes byte/charset decoding work and would need careful rewrite.
- Remove word-start offsets and compute them during ranking: saves ~8 bytes + allocation per app, costs CPU.
- Remove `short`/`mask` prefilters: saves 16 bytes per app, costs search speed.
- Arena/intern strings or share names: lower allocator overhead, more complex lifetime/ownership.
- Current design is a good speed/size tradeoff for hundreds or even thousands of apps; reducing it is not worthwhile at 150.

Bottleneck at 150 apps:

- Search time scales linearly with app count, but 1,000 apps still measured p50 79 µs worst case; 150 apps will remain tens of microseconds at worst. Not a bottleneck.
- Catalog refresh does metadata checks for each existing `.desktop` file on each presentation; 150 files is still small (sub-millisecond to a few milliseconds depending on filesystem/disk cache). It is not background CPU work.
- Rendering/visible rows is fixed (6–8 rows) independent of total app count; icon/font caches are bounded.
- The real activation bottleneck is Wayland toplevel creation/configure/frame round trip, not index size/search. If the catalog grew to tens of thousands of apps, then a trie/inverted-index or lazy prefix filtering might matter; at 84–150 it would add complexity without meaningful benefit.

---

## Summary for the ~1 MB goal

- **Not from OS compatibility:** current behavior is generic XDG discovery, OS fonts and OS icons; cross-distro work added no runtime dependencies.
- **Current reality:** 1.845 MB total disk, ~2.7–4.5 MB private resident memory depending on cache fill, ~6–8 MiB RSS, ~0.25–0.76 ms rendering, worst 1,000-app search ~79 µs.
- **Best next size steps without losing speed/features:**
  1. Remove backtrace/panic symbolization/unwind metadata from both binaries (`panic_immediate_abort`, `build-std`, no unwind tables) — ~200–350 KiB.
  2. Replace tiny-skia with a tiny targeted rasterizer (`ab_glyph_rasterizer`/scanline + small SDF shapes + direct `png` decode) — net ~180–260 KiB.
  3. Add selective ICF/gc-sections and trim formatting/Debug code.
- **To reliably reach ≤1 MB:** expect to either link low-level system libraries (FreeType/pixman/libwayland/zlib) or drop functionality/rewrite the renderer/runtime. Compiler flags alone will not get a full-featured pure-Rust Wayland UI under 1 MB from here.
- **Preserve the "super fast" goal:** prioritize the zero-speed-cost cuts first; every `opt-level="z"`/SIMD removal and rasterizer rewrite must be benchmarked against the current sub-millisecond render times.
