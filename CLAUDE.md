# Inventory Management (Tauri)

This repository rewrites the current Electron app at `/Volumes/external/inventory-management` as a Tauri 2 app while keeping its React frontend. Follow [.specify/memory/constitution.md](.specify/memory/constitution.md).

## Source layout

- `src-tauri/`: Rust backend, Tauri shell, embedded migrations, and backend parity tests.
- `src/`: React frontend copied from the current app; backend calls pass through `src/services/*` and `src/lib/backend.ts`.
- `tests/`: frontend tests; `scripts/`: repository tooling and fixture generation.

Only `src/lib/backend.ts` may import `@tauri-apps/api` or `src/lib/bindings.ts`.
Treat `/Volumes/external/inventory-management` as read-only reference code and data.

## Required gates

Run these before merging (commands from the repository root):

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
git diff --exit-code src/lib/bindings.ts
bun run lint
bun run db:types && bun run typecheck
bun run test
```
