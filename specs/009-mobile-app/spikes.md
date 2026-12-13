# Mobile integration checks

## Host setup on 14 December 2026

The Apple Silicon host has Xcode 27.2, XcodeGen 2.49.1, OpenJDK 17.0.21 and Rust 1.97.0.
Rustup lists all five targets from the [setup guide](quickstart.md#0-one-time-setup-maintainer-machine-needs-network).

Android initialization used NDK 27.0.12077973 (r27). The internal drive ran out
of space during extraction, so the NDK and Gradle cache live under the ignored
target directory. Run these exports from the repository root on this Mac before
Android commands. They apply to the current shell. Reinstall the NDK if that
directory is cleaned.

```sh
export JAVA_HOME="$(brew --prefix openjdk@17)/libexec/openjdk.jdk/Contents/Home"
export ANDROID_HOME="$HOME/Library/Android/sdk"
export NDK_HOME="$PWD/target/mobile-sdk/ndk/27.0.12077973"
export GRADLE_USER_HOME="$PWD/target/gradle"
```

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

On Android, Tauri generated the project with minimum SDK 29. The frontend bundle
contained TAURI_ENV_PLATFORM set to android. The arm64 Rust debug build generated
libinventory_management.so, including reqwest and rustls dependencies. The Gradle
wrapper reported Gradle 9.9.2 on Java 17.

Both simulator builds produced Sentry, reqwest and rustls libraries. Both mobile
configurations declare only the main window. The Android development command
selected the emulator by AVD name (Inventory009). It displayed the Arabic
first-account screen and created app.db in private app storage.

The Android emulator uses 16 KiB pages. The first build showed a compatibility
warning because NDK r27 linked the app with 4 KiB alignment. After changing the
Android cdylib link arguments, llvm-readelf reported 0x4000 for every LOAD
segment extracted from the rebuilt APK. The APK passed zipalign -c -P 16 4.
The warning did not recur after dismissing the old dialog and cold-starting again.

## S4 — Android back handling

The pinned @tauri-apps/api 2.13.0 app.js implements onBackButtonPress by registering
a back-button listener with the app plugin. In Tauri 2.13.0 AppPlugin.kt,
handleOnBackPressed only calls goBack or the activity default when no listener
exists. With a listener it emits the event instead. The mobile capability now grants
registration and removal of app listeners. The command ACL test requires both.
On the first emulator run, Back returned to sign-up repeatedly. The router now
replaces the history entry for automatic redirects. On the next Android development
launch, one Back press on sign-up returned to the system launcher. Physical device
checks for dialogs, forms and navigation remain open in quickstart section 6.

## Pending device checks

S2 file picking and saving, S3 print CSS, S5 lock snapshots and S6 Android system bar
insets require device observations. No device results have been recorded for these checks.
