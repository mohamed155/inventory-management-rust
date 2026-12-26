# Inventory Management (Tauri)

This repository rewrites the current Electron app at `/Volumes/external/inventory-management` as a Tauri 2 app while keeping its React frontend. Follow [.specify/memory/constitution.md](.specify/memory/constitution.md).

## Source layout

- `src-tauri/src/`:
  - `lib.rs`: plugins, startup thread and the `collect_commands!` list.
  - `startup/`: database folder, backups, migrations, startup log and error dialog.
  - `backup/`: encrypted backup and safety-copy commands; `smoke.rs`: mobile business-flow smoke test.
  - `users/`, `inventories/`, `products/`: `repo.rs` (SQL and rules) and `commands.rs` (IPC).
  - `shell.rs` (window commands), `db.rs`, `error.rs`, `time.rs`.
- `src-tauri/migrations/`: byte-identical copies of the current app's migrations (`CHECKSUMS` pins them).
- `src-tauri/tests/`: backend parity tests and golden fixtures from the current app, including
  `fixtures/electron-contacts.db` and `fixtures/contacts-golden.json` for customers/providers, and
  `fixtures/electron-products.db` and `fixtures/products-golden.json` for products/batches, and
  `fixtures/electron-purchases.db` and `fixtures/purchases-golden.json` for purchases, and
  `fixtures/electron-sales.db` and `fixtures/sales-golden.json` for sales, and
  `fixtures/electron-dashboard.db` and `fixtures/dashboard-golden.json` for the dashboard and reports.
- `src-tauri/src/contacts.rs`, `customers/`, `providers/`: shared customer/provider rules and their
  domain repositories and commands.
- `src-tauri/src/purchases/`: purchases (`list.rs` reads, `write.rs` transactions, `commands.rs` IPC).
- `src-tauri/src/sales/`: sales, same layout; `write.rs` also allocates stock across batches.
- `src-tauri/src/ledger/`: stock movements and payment records (spec 010). `mod.rs` (types, acting user,
  admin check), `movements.rs` (`record_movement`), `payments.rs` (`to_cents`, `record_payment`).
  Only this module writes `StockMovement`, `Payment` and `DataIssue`, and no code sets
  `ProductBatch.quantity` or a paid amount directly: the database triggers keep those as sums of the
  records. `src-tauri/tests/single_writer.rs` fails if any other file breaks this rule, so new stock or
  payment writes go through the ledger. The one exception is `src-tauri/src/sync/`, whose replay
  stores the results of logged changes.
- `src-tauri/src/sync/`: change log, merging and conflicts (spec 011). `transaction.rs`
  (`LoggedTransaction`), `capture.rs` and `compose.rs` (captured rows to one change), `format.rs` and
  `validate.rs` (change format and its checks), `clock.rs`, `actor.rs`, `identity.rs` (device and dataset
  IDs), `start.rs` (starting changes of an upgraded database), `receive.rs` (exchange), `replay/`
  (business data from the log), `conflicts.rs` (conflict IDs and rows; its older `resolve` is for tests
  only, do not call it from the app), `resolve.rs` (preview and save of one decision), `validate_v2.rs`
  and `diagnostics.rs`. Release builds can resolve conflicts but cannot send, receive or exchange changes (`src-tauri/tests/sync_not_exposed.rs`).
- `src-tauri/src/conflicts/`: listing and resolving conflicts (spec 012). `view.rs` and `history.rs`
  (reads), `choices.rs` (what can be chosen), `effects.rs` (what a choice writes), `commands.rs` (IPC).
- `src/components/conflicts/`: the popup, list, dialog, review marks and history entries; the page is
  `src/pages/conflicts.tsx`.
- `src-tauri/src/dashboard/`: read-only dashboard and report figures (`sql.rs` shared expressions,
  `figures.rs` SQL figures, `dates.rs` local-date figures, `commands.rs` IPC).
- `src-tauri/src/reporting.rs` (Sentry, allowlist `before_send`), `updater.rs` (update state machine),
  `handover/` (`preferences.rs` import once, `old_app.rs` close-the-old-app wait and removal offer,
  `mod.rs` `handover-state.json`) and `win.rs` (`tasklist`, `reg` and elevated PowerShell helpers; no `unsafe`).
- `src-tauri/windows/nsis-hooks.nsh`: installer hooks. The main binary is `inventory-management.exe`.
- `.github/workflows/release.yml`: a `v*` tag runs the gates, builds, signs and publishes a pre-release.
- `.github/workflows/mobile-release.yml`: independent signed Android and iOS artifact builds.
- `src-tauri/plugins/native-shell/`: platform-native print, share and app-shell behavior.
- `src-tauri/gen/android/`, `src-tauri/gen/apple/`: committed Android and iOS projects.
- `src-tauri/tauri.android.conf.json`, `src-tauri/tauri.ios.conf.json`: platform-specific Tauri settings.
- `src/`: React frontend copied from the current app; backend calls pass through `src/services/*` and `src/lib/backend.ts`.
- Invoice printing (spec 008): `src/lib/invoice.ts` builds the invoice view model (grouping, amounts,
  dates; totals only from the backend, including the purchase row's `netTotal`); `src/components/invoice/`
  renders it for both the dialog and the paper; `src/lib/print.ts` (`printInvoice`) is the single print
  entry point, which the mobile spec replaces; `src/styles/print.css` holds the print rules.
- `tests/`: frontend tests; `scripts/`: repository tooling and fixture generation.

## Commands

- Run the app: `bun run tauri dev` (uses `./dev.db`).
- Android development build: `bun run android:dev`; iOS: `bun run ios:dev`. Both require the matching
  Tauri mobile toolchain, platform SDK and device/simulator setup.
- Regenerate `src/lib/bindings.ts`: `cargo test --manifest-path src-tauri/Cargo.toml --test bindings`.
- Upgrade check on real databases (spec 010; ignored by default): `IM_REAL_DB_DIR=~/im-real-dbs cargo test --manifest-path src-tauri/Cargo.toml --test upgrade_real -- --ignored --nocapture`. Real databases stay outside the repository (it is public); the folder is read, copied to a temp folder, and never written.
- Regenerate the golden fixtures: `bun run scripts/make-fixtures.ts`. It runs the current app's own code and overwrites the committed fixtures, so do it only on purpose.
- Regenerate the customers/providers fixtures: `bun run scripts/make-contacts-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-contacts.db` and `contacts-golden.json`; run it only on purpose.
- Regenerate the products/batches fixtures: `bun run scripts/make-products-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-products.db` and `products-golden.json`; run it only on purpose.
- Regenerate the purchases fixtures: `bun run scripts/make-purchases-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-purchases.db` and `purchases-golden.json`; run it only on purpose.
- Regenerate the sales fixtures: `bun run scripts/make-sales-fixtures.ts`. It runs the current app's own actions and
  overwrites only `electron-sales.db` and `sales-golden.json`; run it only on purpose.
- Regenerate the dashboard fixtures: `bun run scripts/make-dashboard-fixtures.ts`. It runs the current app's own actions and
  overwrites only `electron-dashboard.db` and `dashboard-golden.json`; run it only on purpose.
- A new command needs entries in `collect_commands!` in `lib.rs`, `AppManifest` in `build.rs` and
  `allow-<command>` in BOTH `capabilities/main.json` and `capabilities/mobile.json`.

## Release and the bridge release (spec 007)

- Secrets come only from CI secrets: `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`,
  `SENTRY_DSN` (backend), `VITE_SENTRY_DSN` (frontend), Android signing (`ANDROID_KEYSTORE_B64`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`) and iOS signing
  (`APP_STORE_CONNECT_API_KEY_B64`, `APP_STORE_CONNECT_API_KEY_ID`, `APP_STORE_CONNECT_ISSUER_ID`,
  `IOS_DISTRIBUTION_CERTIFICATE_B64`, `IOS_DISTRIBUTION_CERTIFICATE_PASSWORD`,
  `IOS_PROVISIONING_PROFILE_B64`, `APPLE_TEAM_ID`). Never commit secrets or signing files; keep offline
  backups of signing keys.
- The bridge release (the current app's last release, 2.3.0) is built only in the git worktree
  `/Volumes/external/inventory-management-bridge`, on branch `bridge-release` (from tag `v2.2.1`).
  Never edit, switch or stash anything in `/Volumes/external/inventory-management` itself. Never push.
  In the worktree run `DATABASE_URL=file:<scratch>.db bun run db:generate` once before `bun run test`.
  `bun run lint` there is already broken at v2.2.1 (typescript-eslint does not support TS 7).

## Change log and merging (spec 011)

Formats and tables: `specs/011-change-log-merge/contracts/change-format.md` and `data-model.md`.

- **`sync::LoggedTransaction` is the only way to write business data**: `begin(connection, actor)`,
  write, `commit()`. One user action is one change. A write outside it fails with `UNLOGGED_WRITE`
  (capture triggers), and `single_writer.rs` lists every place that may start a transaction.
- **Later migrations**: the capture triggers also fire while migrations run. A migration that changes
  business data must log it through a Rust step (it sets `SyncState.mode` to `apply` for those
  statements, or startup fails with `DB_MIGRATION_FAILED`). One that rebuilds a table must create its
  capture triggers again.
- **Change format version 1 is frozen.** Stored and exchanged payloads are kept byte for byte, and every
  device must reach the same result from them. A new or changed check, operation or field needs a new
  body version `v`; never edit what version 1 accepts. The field lists, enum values and limits are
  written out in `sync/validate.rs`, not read from the tables. Version 2's checks are in
  `sync/validate_v2.rs`.
- **`Change.payload` is stored compressed** (zlib). Read it with `Change::from_stored` or
  `sync::format::stored_bytes` (both bounded), and set `resolves` on every insert. Exchange, comparisons
  and size limits use the uncompressed bytes.
- **`sync-testing`** (Cargo feature, never in a release build) gates the exchange example
  `cargo run --manifest-path src-tauri/Cargo.toml --features sync-testing --example exchange_changes -- a.db b.db`,
  the `DataChanged` sender (`receive_and_notify`) and the phone benchmark (which also needs
  `mobile-smoke`). No other feature, workflow, `package.json` script or `tauri*.json` may enable it.
- **Currency belongs to the inventory** (`Inventory.currency`), not to the device. Pages read it through
  `useCurrency()`; "Reset settings" does not change it. An upgraded database takes the device's old
  setting once, through `adopt_device_currency`.
- A dialog that edits a stored record uses `src/hooks/use-record-changed.ts` and calls `canSave()`
  before saving, so a received change is not overwritten without a warning.

Only `src/lib/backend.ts` may import `@tauri-apps/api` or `src/lib/bindings.ts`.
Treat `/Volumes/external/inventory-management` as read-only reference code and data.

## Resolving conflicts (spec 012)

Formats and tables: `specs/012-resolve-conflicts/contracts/resolution-format.md`, `ipc-and-ui.md` and
`data-model.md`.

- **`sync::resolve::run` is the only path that resolves in the app.** A choice runs the normal write
  functions where one exists, and a preview runs the same steps as a save, then rolls the database
  back. Do not work out the figures of a preview separately. Only `src/conflicts/` calls it from outside `sync/`.
- **Body version 2 is for resolutions only**: exactly one `resolve` operation. Every other change keeps
  `v: 1`. Version 1 stays frozen; the one difference is that a resolution its user was not allowed to
  make now has no effect.
- **Who may decide** follows from the conflict's type, record type and field
  (`sync/replay/permission.rs`), checked on the device and again in replay. For a dispute, the original
  conflict counts.
- **`purpose` and `conflictId`** mark the stock movements and payments a resolution makes, and are null
  for normal work. Stock: `handed_over`, `other_batch`, `recount`. Payments: `removed` (with
  `removesId`) and `returned`. New entries of these go through `ledger/`.
- **Dialogs do not replace each other**: `ConfirmProvider` queues a second question behind the first.
  `DialogContent` (`ui/dialog.tsx`) counts itself in `src/store/dialogs.store.ts`, and the conflict popup
  waits until the count is 0. A page that holds typed, unsaved text, or a dialog built without
  `DialogContent`, reports itself with `useHoldNotices`.

## Required gates

Run these before merging (commands from the repository root):

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --all-features
git diff --exit-code src/lib/bindings.ts
bun run lint
bun run db:types && bun run typecheck
bun run test
```
