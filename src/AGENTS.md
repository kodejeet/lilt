# Rust changes

Follow the [repository instructions](../AGENTS.md). Keep the following boundaries when editing anything under `src/`.

- Keep `bin/lilt.rs` small. The short-lived dispatcher handles arguments and activation. UI state, rendering and catalog discovery belong outside this path.
- Keep `lib.rs` and its modules usable without a display. Put ranking in `search.rs` and `frecency.rs`. Record successful launches only. Never persist query text.
- Put shared editing, result selection and launch behavior in `ui/app.rs`. Adapt events, focus, surfaces and clipboard transport in the corresponding backend. Test the same behavior on Wayland and X11.
- Keep work off the input and redraw paths. Bound allocations, helper output, waits and caches. Invalidate stale entries when apps or icons change. Avoid background polling while hidden.
- Treat desktop entries, icon data, fonts, clipboard contents and saved state as fallible. Preserve size limits, path checks, shell-free argument handling and usable fallbacks. Keep the crate’s unsafe-code lint and the narrow font mapping exception.
- Preserve `probe` isolation. Instrumented runs must never launch real applications. Keep test fixtures independent of the user's desktop, bus and history.

Add a regression test at the smallest relevant boundary. For feature-gated code, run the [feature matrix](../CONTRIBUTING.md#checks). For changes to drawing, input or activation, include the relevant backend test and describe what you actually observed.
