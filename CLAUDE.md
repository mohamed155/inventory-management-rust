# Inventory Management (Tauri)

This repository rewrites the current Electron app at `/Volumes/external/inventory-management` as a Tauri 2 app while keeping its React frontend. Follow [.specify/memory/constitution.md](.specify/memory/constitution.md).

## Source layout

- `src-tauri/src/`:
  - `lib.rs`: plugins, startup thread and the `collect_commands!` list.
  - `startup/`: database folder, backups, migrations, startup log and error dialog.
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
- `src-tauri/src/dashboard/`: read-only dashboard and report figures (`sql.rs` shared expressions,
  `figures.rs` SQL figures, `dates.rs` local-date figures, `commands.rs` IPC).
- `src/`: React frontend copied from the current app; backend calls pass through `src/services/*` and `src/lib/backend.ts`.
- `tests/`: frontend tests; `scripts/`: repository tooling and fixture generation.

## Commands

- Run the app: `bun run tauri dev` (uses `./dev.db`).
- Regenerate `src/lib/bindings.ts`: `cargo test --manifest-path src-tauri/Cargo.toml --test bindings`.
- Regenerate the golden fixtures: `bun run scripts/make-fixtures.ts`. It runs the current app's own code and overwrites the committed fixtures, so do it only on purpose.
- Regenerate the customers/providers fixtures: `bun run scripts/make-contacts-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-contacts.db` and `contacts-golden.json`; run it only on purpose.
- Regenerate the products/batches fixtures: `bun run scripts/make-products-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-products.db` and `products-golden.json`; run it only on purpose.
- Regenerate the purchases fixtures: `bun run scripts/make-purchases-fixtures.ts`. It runs the current app's own actions and overwrites only `electron-purchases.db` and `purchases-golden.json`; run it only on purpose.
- Regenerate the sales fixtures: `bun run scripts/make-sales-fixtures.ts`. It runs the current app's own actions and
  overwrites only `electron-sales.db` and `sales-golden.json`; run it only on purpose.
- Regenerate the dashboard fixtures: `bun run scripts/make-dashboard-fixtures.ts`. It runs the current app's own actions and
  overwrites only `electron-dashboard.db` and `dashboard-golden.json`; run it only on purpose.
- A new command needs three entries: `collect_commands!` in `lib.rs`, `AppManifest` in `build.rs` and `allow-<command>` in `capabilities/main.json` (`tests/commands_acl.rs` checks this).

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
