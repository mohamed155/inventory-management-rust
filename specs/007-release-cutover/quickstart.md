# Quickstart: Release and cutover

How to prove this spec works. Shapes and rules are in [data-model.md](./data-model.md),
[contracts/ipc-commands.md](./contracts/ipc-commands.md) and
[contracts/bridge-release.md](./contracts/bridge-release.md). Record every result in
`specs/007-release-cutover/validation.md`.

Never run either app against the developer's own `dev.db` or `app.db.adopted`. Use scratch copies or
test machines.

## 0. Automated checks (any machine)

```sh
cargo test --manifest-path src-tauri/Cargo.toml            # preferences, hand-over state, folder choice,
                                                           # tasklist/reg parsing, update states, report allowlist
bun run test                                               # sidebar update error, adapter, beforeSend, import, removal dialog
```

Run every required gate from `CLAUDE.md`. In the bridge release's worktree run
`DATABASE_URL=file:<scratch>.db bun run db:generate` once (the generated Prisma client is not committed),
then `bun run test` and `bunx tsc -b`. `bun run lint` cannot run there: at v2.2.1 `typescript-eslint`
does not support the TypeScript 7 the lockfile installs, and FR-003 forbids changing it in the bridge
release.

Expected:

- Every gate passes.
- The SC-005 allowlist test sends sample data and finds 0 matches in the produced event. The sample
  data is a name, a phone number, an address, a username, a password, the amount `1234.56`, and
  `C:\Users\Sample Person\AppData\…`.
- `is_reported` covers every `ErrorCode`.

## 1. Maintainer set-up (once, before the first release)

1. Create the new public repository (proposed `inventory-management-desktop`, research R11). Push
   this repository to it.
2. Generate the update key: `bunx tauri signer generate -w <offline path>`.
   - Store the private key and its password as CI secrets `TAURI_SIGNING_PRIVATE_KEY` and
     `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
   - Keep an **offline backup** of both (FR-018).
   - Put the public key in `tauri.conf.json`.
3. Add `SENTRY_DSN` (backend) and `VITE_SENTRY_DSN` (frontend) as CI secrets. Never commit them.
4. **Confirm the database folder (FR-011)**:
   - On a Windows machine with a real 2.2.1 installation that has data, look in `%APPDATA%` and note
     which folder holds `app.db`: `inventory-management` or `Inventory Management`.
   - If it is not `inventory-management`, change research R9's order and the code before release.
   - Correct spec 1's FR text in the same change.
5. **Invoice printing must be validated first (spec 008)**: do not publish the bridge release until
   `specs/008-invoice-printing/validation.md` records spec 008's tasks T032 (Windows printing checks)
   and T033 (comparison with the Electron invoices) as passed.

## 2. Installer (US5, FR-019, FR-020)

1. Push tag `v3.0.0`. Expected: the release workflow runs every gate, builds, signs, and publishes a
   **pre-release** with the setup exe, its `.sig` and `latest.json`.
2. Remove the secret `TAURI_SIGNING_PRIVATE_KEY` from a test fork, or make one gate fail, then push a
   tag. Expected: nothing is published (US7/AC2).
3. On a clean Windows 11 machine with 2.2.1 installed in the default folder, run the setup exe.
   Expected:
   - The new app is in `C:\Program Files\Inventory Management App\`, and the current app's folder is
     unchanged.
   - Add/Remove Programs shows both apps.
   - The desktop and Start-menu "Inventory Management" shortcuts open the new app.
4. On a clean Windows 10 machine without 2.2.1, the new app goes to `C:\Program Files\Inventory
   Management\`.
5. On a machine without WebView2: the installer installs it, or explains what is needed.
6. Size: the setup exe is ≤ 20 MB.
7. Downloaded with a browser: SmartScreen shows "Windows protected your PC". "More info" → "Run anyway"
   works.

## 3. The move (US1–US3, SC-001, SC-002, SC-003, SC-007)

Preparation:

- Publish `v3.0.0` as a pre-release.
- In the bridge worktree, set `src/bridge/target.ts` to that setup exe's version, URL, size and
  SHA-256.
- Build the bridge release `2.3.0`. Publish it from the current app's repository with the manual
  workflow, on a test fork first.

Before starting, record on each machine:

- row counts of every table (a read-only `sqlite3` query on a **copy** of `app.db`);
- the language, every setting, and the active inventory.

| # | Scenario | Expected |
|---|----------|----------|
| 1 | 2.2.1 with data. Update from the sidebar, open the bridge release, then "Move now". | Progress, then an administrator prompt ("Unknown publisher"), the installer, and the new app opening on the sign-in screen. The "close the old app" dialog never appears: the bridge release exits within the new app's 5-second wait. Sign in with the old password: row counts, language, settings and active inventory match (US1/AC1, SC-001). |
| 2 | Same, in Arabic. | Every screen is in Arabic and right-to-left. |
| 3 | An older version (for example 2.1.8) updates. | It is offered the bridge release (US1/AC8, SC-003), and then scenario 1 holds. |
| 4 | "Later". | The app works normally. The offer returns at the next launch (US1/AC2). |
| 5 | Unplug the network during the download. | "The move did not finish", the data is unchanged, and "Try again" works (US1/AC3). |
| 6 | Change `target.ts`'s hash in a test build. | Verification fails, and nothing is started. |
| 7 | Cancel the administrator prompt. | The current app re-opens with "the move did not finish" (SC-002). |
| 8 | Close the installer midway (if passive mode allows it), or kill it. | Same as 7. |
| 9 | Kill the new app during its first launch, then start it again. | Adoption completes as spec 1 says; preferences are imported once. |
| 10 | Delete `preferences-export.json` before the first launch. | Default preferences, and the database is adopted (US1/AC4). |
| 11 | Put `"lang": "fr"` and `"lowStockThreshold": -3` in the file. | Only those two fall back to their defaults (US1/AC5). |
| 12 | After the move, change the language, then restart. | The change is kept, and nothing is imported again (US1/AC7). |
| 13 | Start the current app, then start the new app. | After about 5 s, the bilingual "close the old app" dialog. Retry works once the old app is closed (US3/AC1–AC2). |
| 14 | Start the new app twice. | The window comes to the front (US3/AC3). |
| 15 | After the move, open the old app. | "Inventory Management has moved"; the database is not opened (US3/AC7). "Use the old app anyway" while the new app runs: blocked; after closing it: works (US3/AC8). |
| 16 | First sign-in after the move. | The removal offer appears. "Keep it": never shown again. On another machine, "Remove": an administrator prompt, the old app gone, the shortcuts still open the new app, and `app.db`, the backups and the preferences file still there (US3/AC4–AC6). |
| 16a | After "Remove": pin the new app to the taskbar before removing, and check it afterwards. Also run the removal with Defender real-time protection on. | The pin still opens the new app (the old uninstaller clears pins for its own app ID). Defender does not block the hidden PowerShell steps. |
| 16b | Corrupt `handover-state.json` (invalid JSON), then start the new app. | No import and no removal offer; one report; the file is left as is. |
| 17 | A second Windows user who used the old app opens the new app. | Their own database is adopted, with default preferences. |
| 18 | A non-technical tester does scenario 1 without help. | It is done in under 5 minutes (SC-007). |
| 19 | Publish `v3.0.1` as a normal release, then start an old 2.1.x copy that was offline. | It still finds the bridge release (SC-003). |

## 4. Updates of the new app (US4, SC-004)

1. Install `v3.0.0`. Publish `v3.0.1` and promote it. Expected:
   - "Download update" appears at startup, or within 6 hours.
   - Nothing downloads until it is clicked.
   - Then "Update now": an administrator prompt, the update installs, and the app restarts on version
     `3.0.1`.
2. Replace `v3.0.1`'s setup exe on a test release with a changed file, but keep the old `.sig`.
   Expected: "Update failed", the button returns to "Download update", and nothing is installed
   (US4/AC3, AC5).
3. Go offline at startup. Expected: nothing is shown.
4. Leave the app open for more than 6 hours. Expected: at most one check every 6 hours (check the
   log).

## 5. Error reporting and budgets (US6, SC-005, SC-006)

1. Make a **release** build for testing only (debug builds never report, and this build is never shipped):
   - set `SENTRY_DSN` and `VITE_SENTRY_DSN` to a test project's addresses, and `VITE_REPORT_TEST=1`;
   - build the backend with `--features fault-injection`;
   - run the built app with `INVENTORY_REPORT_TEST=1` in its environment.

   At startup the backend raises one `Internal` error and one panic, and the frontend throws one error.
   All three carry the sample data of §0. Expected: the reports arrive with the version, OS and code only;
   searching for each sample value finds 0 matches. The release workflow sets none of these switches
   (`tests/unit/lib/release-workflow.test.ts` checks this).
2. Trigger a phone conflict and an insufficient-stock error. Expected: no report.
3. Block the reporting host with a firewall rule. Expected: no slowdown.
4. On one Windows 10 machine, measure against 2.2.1:
   - installer size;
   - cold start to the interactive sign-in screen, which must be ≤ 2 s;
   - idle memory after 2 minutes.
5. Review the Arabic texts of both apps.
