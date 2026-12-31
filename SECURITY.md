# Security policy

Report problems against the latest [beta release](https://github.com/kodejeet/lilt/releases) or `main`. Include the version or commit you tested. There are no maintained older release lines.

## Report privately

Use [GitHub private vulnerability reporting](https://github.com/kodejeet/lilt/security/advisories/new) if available. If the form is unavailable, ask [@kodejeet](https://github.com/kodejeet) for a private contact in a new issue. Include only the contact request in that public issue. Keep reproduction details and affected files private.

Include the affected component, install method, distribution, architecture, impact and minimal steps using synthetic data. Remove personal paths, application lists, session credentials and launch history. Coordinate publication with the maintainer after a fix can be tested.

## Review boundaries

- Review desktop entry parsing and launch arguments, icon and font decoders, IPC, clipboard input and permission checks on saved state. Test malformed inputs and failure paths.
- Keep download checks and installer ownership checks intact. Never use a real profile to test a destructive operation. The public installer verifies archive digests embedded in the script. Anyone who can replace that script could also replace those digests.
- Run `cargo deny --locked check` against [deny.toml](deny.toml). Review advisories, license changes, duplicate dependencies and new sources. Document any narrow exception and a condition for removing it.

### Font parser maintenance

[RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) marks `ttf-parser` as unmaintained. The policy excepts that maintenance notice alone. Reassess the parser before the beta, including malformed fonts, glyph coverage, first-frame cost, size and memory. Remove the exception when the dependency is replaced or maintenance resumes. New advisories remain subject to the normal checks.
