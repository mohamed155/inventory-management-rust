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

## Mobile project checks

- The unsigned Xcode build launched on an iPhone 17 simulator running iOS 27.0.
  The first-account form rendered in Arabic with its heading clear of the status bar.
- Parsed the Android source manifests and checked the backup flags, adjustResize,
  release INTERNET removal and all nine domain exclusions for each of cloud backup
  and device transfer. Gradle's merged release manifest retained the backup flags
  and adjustResize and contained no INTERNET permission.
- Android arm64 debug APK and development builds launched on the 16 KiB test
  emulator. Verified private app.db creation, Arabic sign-up, APK alignment and
  first-screen Back. See [spikes.md](spikes.md) for the initial failures and fixes.

## Accepted Windows changes

On 15 December 2026 the maintainer accepted the Windows layout changes listed in
[spec.md](spec.md) Context: the Arabic dialog close button and header alignment, the dialog height cap
with scrolling, invoice cell wrapping, and the logical left/right style change (T125).

The translated Confirm and Cancel buttons (T124) also change what Arabic Windows users see. They are
listed in [spec.md](spec.md) Context and are not yet confirmed by the maintainer.

**Windows evidence for these changes is still outstanding.** Windows has not been run against them.
The checks that depend on it are US2/AC7, US7/AC3 and SC-006 in [spec.md](spec.md).

## Outstanding validation

The Windows baseline, signed release workflow, offline signing backup and physical device
checks in [quickstart.md](quickstart.md) are unverified. No performance measurements,
backup round trips, interrupted restores or print previews have been recorded.

The iOS signing names in `.github/workflows/mobile-release.yml` were checked against the strings in the
installed Tauri 2.13 CLI and against the iOS code signing page in the `tauri-apps/tauri-docs`
repository. The workflow has not been run: it needs a `workflow_dispatch` run with the repository
secrets, which this checkout cannot provide.
