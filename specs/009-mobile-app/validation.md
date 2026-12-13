# Mobile validation

## Host checks on 14 December 2026

The following checks ran on Apple Silicon with Rust 1.97.0. They cover the host build.
Mobile build observations are tracked in [spikes.md](spikes.md).

| Check | Result |
| --- | --- |
| Cargo formatting | Passed |
| Clippy for all targets with warnings denied | Passed with default and all features |
| Cargo tests | Passed with default and all features. The opt-in timing comparison remained ignored. |
| Bindings integration test and Git diff | Passed. Regeneration left src/lib/bindings.ts unchanged. |
| ESLint, Prisma generation and TypeScript build | Passed |
| Vitest | 429 passed across 68 files. A concurrent run under load had three timeouts and two subsequent duplicate-dialog failures. The full rerun with two workers passed with unchanged timeouts. |
| Signing file check | Git listed no JKS, keystore, P12, P8 or mobile provisioning files. |

## Outstanding validation

The Windows baseline, signed release workflow, offline signing backup and physical device
checks in [quickstart.md](quickstart.md) are unverified. No performance measurements,
backup round trips, interrupted restores or print previews have been recorded.
