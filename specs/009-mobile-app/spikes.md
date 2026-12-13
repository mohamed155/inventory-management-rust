# Mobile integration checks

## Host setup on 14 December 2026

The Apple Silicon host has Xcode 27.2, XcodeGen 2.49.1, OpenJDK 17.0.21 and Rust 1.97.0.
Rustup lists all five targets from the [setup guide](quickstart.md#0-one-time-setup-maintainer-machine-needs-network).

## S1 — Project and build checks

Tauri generated the Xcode project with deployment target 16.4. The Swift plugin passed
typechecking against the iOS SDK and the locally installed Tauri 2.13.0 API.
Cargo check passed for aarch64-apple-ios-sim. The frontend bundle from the unsigned
simulator build contained TAURI_ENV_PLATFORM set to ios. The archive step requested
simulator 27.2. This host has runtimes 27.0 and 18.6.

The development launch booted an iPhone 17 running iOS 27.0 and started Vite, but
the Tauri CLI still requested 27.2. Building the generated scheme with xcodebuild
against the booted simulator ID succeeded without signing. After simctl install and
launch, the app created app.db in its private Application Support directory and
displayed the Arabic first-account form. The original heading overlapped the status
bar. A fresh launch after the safe-area and scrolling fix showed the full heading
below the status bar. This checks startup only.

## S4 — Android back handling

The pinned @tauri-apps/api 2.13.0 app.js implements onBackButtonPress by registering
a back-button listener with the app plugin. In Tauri 2.13.0 AppPlugin.kt,
handleOnBackPressed only calls goBack or the activity default when no listener
exists. With a listener it emits the event instead. The mobile capability now grants
registration and removal of app listeners. The command ACL test requires both.
No custom native callback is needed. Physical back-button behavior still needs the
checks in quickstart section 6.

## Pending device checks

S2 file picking and saving, S3 print CSS, S5 lock snapshots and S6 Android system bar
insets require device observations. No device results have been recorded for these checks.
