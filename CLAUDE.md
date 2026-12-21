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
  payment writes go through the ledger.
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

Only `src/lib/backend.ts` may import `@tauri-apps/api` or `src/lib/bindings.ts`.
Treat `/Volumes/external/inventory-management` as read-only reference code and data.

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
