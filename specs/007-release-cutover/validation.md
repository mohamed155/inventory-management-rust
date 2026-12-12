# Validation: Release and cutover

Recorded on 2026-12-13 on macOS (Darwin 27.2.0), at branch `007-release-cutover` (see `git log` for the exact commit). Only
what was observed is recorded. Nothing here was run on Windows, and nothing was pushed.

## 0. Automated checks (quickstart section 0)

| Check | Result |
|-------|--------|
| `cargo fmt --check` | pass |
| `cargo clippy --all-targets -- -D warnings` | pass |
| `cargo test` | pass, every suite reports 0 failed |
| `cargo clippy --all-targets --all-features -- -D warnings` | pass |
| `cargo test --all-features` | pass, every suite reports 0 failed |
| `git diff --exit-code src/lib/bindings.ts` | pass (bindings regenerated and committed) |
| `bun run lint` | pass (`src/lib/bindings.ts` is now ignored: it is generated and its event helper uses `any`) |
| `bun run db:types && bun run typecheck` | pass |
| `bun run test` | pass, 49 files, 312 tests |
| Release-build check of the Windows-only branches | `cargo clippy --release --lib -- -D warnings` passes on macOS. `win.rs` was type-checked and linted for `x86_64-pc-windows-msvc` in a scratch crate. The full crate was not cross-checked for Windows (an offline dependency cache gap). |
| Bridge release (`/Volumes/external/inventory-management-bridge`, branch `bridge-release`, `369cb64`) | `bun run test`: 28 files, 275 tests pass. `bunx tsc -b` passes. |
| Bridge `bun run lint` | cannot run: already broken at v2.2.1 (typescript-eslint does not support TypeScript 7). Left alone because FR-003 forbids changing the current app's behavior. |
| Current app untouched | `/Volumes/external/inventory-management` is on `fix/delete-inventory-with-history` at `4c1d59b`; `git status --short` is identical to the record taken before the work. |
| The user's own `dev.db` and `app.db.adopted` | checksums unchanged. |

## 1. Maintainer set-up (T051)

Not run yet. It needs the maintainer: create the release repository, generate the updater signing key
(with an offline backup), add the four CI secrets, put the public key in `tauri.conf.json` (it is a
placeholder), and **confirm the database folder on a real 2.2.1 install** (research R9; the
`TODO(FR-011)` comment in `paths.rs`). Until the folder is confirmed, the order of the folder probe is a
best guess. Evidence from the reference code (not a real install): `productName` is set only under the
electron-builder `build` key, not at the top level of `package.json`, and the code never calls
`app.setName` or overrides `userData`, so Electron most likely names the folder `inventory-management`.

## 2. Installer (T041, T052)

Not run yet. NSIS cannot be built on this machine, so the installer size (limit 20 MB), the English and
Arabic installer pages, the side-by-side install next to the old app, and SmartScreen and Defender
behavior are unobserved. The installer configuration and the pre-install hook are covered by the
configuration tests only.

## 3. The move (T052)

Not run yet. Covered only by fakes and unit tests: the export, the download and hash check, the
launch decision, the preferences import transitions, the old-app wait and the removal script text.
Unobserved: the real elevated install and the administrator prompt, the old app starting the new app,
the database adoption of a real 2.2.1 database, and the timing of SC-007 with a non-technical tester.

## 4. Updates of the new app (T052)

Not run yet. The state machine is tested with a fake source. Unobserved: a real signed update, the
restart after install (`tauri-plugin-updater` 2.14.1 passes `/R` in passive mode per its source), and the
6-hour schedule on a real machine.

## 5. Error reporting and budgets (T052)

Not run yet. The allowlist and scrubbing are tested with SC-005's sample data in both runtimes. Unobserved:
a real event arriving at the error-reporting service (quickstart section 5.1), and the startup-time
budget of SC-006.

## Rollout order

pre-release `v3.0.0` → set `<bridge>/src/bridge/target.ts` (it holds placeholder values and the move offer
stays hidden until they are real) → publish the bridge release with its manual workflow → promote `v3.0.0`.
