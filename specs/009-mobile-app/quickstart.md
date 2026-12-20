# Quickstart and validation guide: Mobile app (spec 009)

Record every result in `specs/009-mobile-app/validation.md`. Only real results go there. Never run
anything against the repository's `dev.db` or `app.db.adopted`.

## 0. One-time setup (maintainer machine; needs network)

- Install Java 17 and the Android NDK through the SDK manager. Then set `JAVA_HOME`, `ANDROID_HOME`
  (`~/Library/Android/sdk`) and `NDK_HOME`.
- Install the Rust targets:

  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  ```

- Xcode 27.2 is present. Sign in with the Apple developer team in Xcode for device builds.
- Done once, then committed: `bun run tauri android init` and `bun run tauri ios init`. Then apply the
  manifest and Info.plist edits listed in plan.md.

## 1. Development builds (FR-032)

| Platform | Command | Expected |
|----------|---------|----------|
| Android (device or emulator) | `bun run android:dev` | The app opens on sign-up, with its database in private storage. |
| iOS (device or simulator) | `bun run ios:dev` | The same. |
| Windows | `bun run tauri dev` on the Windows machine only | Unchanged. It uses `./dev.db` there, and is never run against this repository's `dev.db` from this Mac. |

## 2. Automated gates (Windows and host)

Run the gates in CLAUDE.md. The new tests cover:

- the backup format round trip;
- each error code: wrong password, damaged file (a flipped byte in the body, a truncated tail),
  too-new format and unknown migrations;
- KDF bounds;
- restore steps that stop between steps and leave either the old or the new data (fault-injection
  feature);
- safety-copy replacement;
- the `NOT_ADMIN` check and the empty-user-table restore exception;
- the `smoke::run()` host test;
- the frontend:
  - the arithmetic parser, including Arabic digits, `٫`, `× ÷ −`, `5/0` and `12*`;
  - `ArithmeticInput` reporting the value on each keystroke, showing an error without restoring the old
    value, and Save while focused;
  - the back-button order;
  - the lock state machine (clarification 4);
  - the unsaved guard;
  - the day-change refetch;
  - `WindowFrame` hiding on mobile;
  - card mode in `data-table`;
- `commands_acl` against both capability files.

## 3. Mobile smoke test (SC-002)

- Build with `--features mobile-smoke` on each platform:
  - `bun run tauri android dev -- --features mobile-smoke`;
  - `bun run tauri ios dev -- --features mobile-smoke`.
- Expected: `SMOKE PASS` in logcat (`adb logcat | grep SMOKE`) or in the Xcode console.

## 4. Devices (SC-001)

| Device | Model and OS | Result |
|--------|--------------|--------|
| Android phone | real device, Android 10 or later | |
| iPhone | real device, iOS 16.4 or later | |
| Android tablet | real device | |
| iPad | real device | |

On each device, in airplane mode, from a release build:

1. Sign up.
2. Record a purchase and a sale.
3. Install a newer build over it, and check that the data is kept (US1).

## 5. Small-screen check (SC-003)

- Phone 360 px wide (or an emulator at 360 dp), portrait and landscape, English and Arabic, keyboard
  open.
- Pages: dashboard, inventory, purchases, sales, customers, providers, reports, settings, login,
  sign-up.
- Dialogs: every dialog in `src/components/dialogs/`, plus the user dialogs, the product picker and the
  lock screen.
- For each one, check:
  - it scrolls, with Save and the focused field reachable;
  - there is no sideways scrolling;
  - targets are at least 44 pt;
  - nothing is hidden by the notch or gesture bar.
- Acceptance US2-1: in Arabic, a sale with 3 products and a new customer.

## 6. Phone behavior (US4, US5)

- **Android back**: from a dialog it closes the dialog, from a page it goes to the previous page, and
  from the first page it leaves the app.
- **Unsaved changes**: close a changed form by button, by back, and by swipe; the app asks each time.
- **Interrupted save**: start a save and kill the app from the task switcher, 10 times (SC-007). After
  each restart, the record is either fully present or absent.
- **New day**: background the app before midnight and return after it. Today's figures, overdue
  payments and expiry warnings change.
- **Lock**:
  - set 1 minute and background for 70 s; the password is asked;
  - the same user unlocks and the form is kept;
  - a different user signs in and the form is gone; the lock screen first said a form was unfinished;
  - force-kill while backgrounded and reopen after the lock time; the password is asked.

## 7. Backup and restore (US6, SC-004)

1. On Windows: export with password P. On a new phone: restore from sign-up. Compare these values with
   the manifest counts and with Windows:
   - sign-in;
   - row counts;
   - stock per batch;
   - the dashboard totals and the reports for the same dates.
2. Do the same from a phone to Windows.
3. Restore with a wrong password, a truncated file, and a file from a newer build. Each shows its
   translated message, and the data is unchanged.
4. Restore over existing data: the app asks for confirmation, then creates a safety copy. Restore the
   safety copy, and the original data is back. Delete it.
5. Kill the app during a restore, 10 times (SC-007). Each time the data is fully old or fully new.

## 8. Print or share an invoice (US7)

- On each phone, in Arabic and English, print a long sale invoice to "Save as PDF" or Share.
- Compare with spec 008's checks: running header, page numbers, repeated table header, only the
  invoice on paper.

## 9. Release (US8, FR-033–FR-035)

- Push a test tag on a fork, or use `workflow_dispatch`. The mobile workflow builds signed AAB, APK and
  IPA files. A forced mobile failure leaves the Windows release job green.
- Check that no key file is tracked: `git ls-files | grep -E '\.(jks|keystore|p12|p8|mobileprovision)$'`
  prints nothing.
- Check that the keys' offline backup location is recorded (outside the repository).

## 10. Measurements (SC-005, SC-009)

- **SC-005 database**: a copy of the largest real shop database, padded with
  `scripts/pad-db.ts --products 2000 --sales 20000 --purchases 5000` if smaller.
- Restore it on a mid-range Android phone through the backup.
- Measure cold start (process start to an interactive sign-in) 5 times. The median must be 3 s or less.
- Scroll the sales list; there must be no visible stutter.
- Record the download size (Play Console and App Store Connect) and the idle memory (`dumpsys meminfo`
  and the Xcode gauge) as the SC-009 budget.

## 11. Windows screenshots (SC-006)

- Compare the post-change screenshots at 1400×800 with `specs/009-mobile-app/baseline/` (research R19).
- The only allowed differences are the backup section in Settings and number-field error messages.
