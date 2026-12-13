# Validation: Invoice printing (spec 008)

## Automated (2026-12-13, branch `008-invoice-printing`, commit 06161c5, frontend re-run after the convergence fixes T035–T037)

| Check | Result |
|-------|--------|
| `cargo fmt --check` | pass |
| `cargo clippy --all-targets -D warnings` (with and without `--all-features`) | pass |
| `cargo test` (with and without `--all-features`), incl. `purchase_list_net_total_matches_every_golden_purchase` | pass |
| `git diff --exit-code src/lib/bindings.ts` after regeneration | no diff |
| `bun run lint` | pass |
| `bun run db:types && bun run typecheck` | pass |
| `bun run test` | 53 files, 349 tests pass |

SC-004 coverage: `tests/unit/lib/invoice.test.ts` (grouping, rounding, created-by, date format),
`tests/unit/components/invoice-dialog.test.tsx` (Print disabled while items load, retry, one print,
failure toast and report), `tests/unit/components/invoice-print-root.test.tsx` (direction, plain
text, page strings), `tests/unit/lib/print.test.ts`, `tests/unit/lib/print-css.test.ts` (guards the print reset, header and no-split rules; real layout is checked by hand, T032).

## Manual

| Task | Scope | Result |
|------|-------|--------|
| T031 | quickstart §1 development smoke test | not run yet: `bun run tauri dev` uses the maintainer's `./dev.db`, which automated work must not touch |
| T032 | quickstart §2–§5 on Windows 10 and 11 (SC-001, SC-002, SC-003, SC-006, no printer) | not run yet |
| T033 | quickstart §6 comparison with Electron invoices (SC-005) | not run yet |
