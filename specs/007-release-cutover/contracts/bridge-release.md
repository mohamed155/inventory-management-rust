# Contract: Bridge release (current app 2.3.0)

The bridge release is built on branch `bridge-release` of the current app's repository, in a separate
`git worktree` created from tag `v2.2.1` (research R11). Nothing else in that repository is touched,
and nothing is pushed. It changes nothing but the items below (FR-003).

## Launch decision (main process, `src/electron.ts`)

| Condition at launch | What the app does |
|---------------------|-------------------|
| `<userData>\app.db.adopted` exists (the new app has adopted the database) | Opens the window with `?screen=moved` **without** opening the database (FR-009a). |
| Launched with `?move=failed` by itself after a failed install | Opens normally, with the database, and shows the "move did not finish" message. |
| Otherwise | Opens normally, with the database, and shows the move screen over the first screen. It is offered at every launch until the move is done (US1/AC2). |

## IPC added to the preload bridge (`window.electronAPI`)

| Method | Direction | Behavior |
|--------|-----------|----------|
| `startMove(preferences)` | renderer → main | `preferences` is `{ lang, settings, activeInventoryId }`, read from `localStorage` (`lang`, `app-settings`, `inventory`; never `user`). It runs the move steps in research R5 and emits progress. |
| `onMoveProgress(cb)` | main → renderer | `cb({ step: "export" \| "download" \| "verify" \| "close" \| "install", percent?: number })` |
| `onMoveFailed(cb)` | main → renderer | `cb({ step, reason: "network" \| "disk" \| "verification" \| "cancelled" \| "failed" })`; the app stays usable. |
| `openNewApp()` | renderer → main | From the "moved" screen. Starts the new app from its install location (registry key `HKLM\Software\Inventory Management`, default value, or the uninstall entry's `InstallLocation`), then quits. |
| `useOldAppAnyway()` | renderer → main | Checks for `inventory-management.exe` for this user (R3). Returns `{ ok: false }` while the new app is running. Otherwise it opens the database, returns `{ ok: true }`, and the app continues normally. |

The renderer never reads or writes files itself.

## Files written

- `<userData>\preferences-export.json`: format in data-model.md (`PreferencesExport`, `formatVersion: 1`).
- `%TEMP%\inventory-management-move\<installer name>`: the downloaded installer. It is deleted after
  a failed verification and left for Windows to clean otherwise.

## Installer run

`elevate.exe "<installer>" /P /R` from `process.resourcesPath`; the main process waits for it to
exit. Success means `HKLM\…\Uninstall\Inventory Management` reports `DisplayVersion ==
BridgeTarget.version` (32- and 64-bit registry views). On success the app quits. Otherwise it reloads
its window with `?move=failed`.

## Screens and texts (en and ar, right-to-left in Arabic, FR-008, FR-027)

| Screen | Content (English; Arabic to be added with the same keys) |
|--------|-----------------------------------------------------------|
| Move offer | Title "Inventory Management is moving to a new version". Body: all data is kept, and nothing is deleted; you will sign in once with your usual username and password; Windows will ask for permission to install; if Windows shows "Windows protected your PC", choose "More info" and then "Run anyway". Buttons "Move now", "Later". |
| Progress | "Downloading the new version… {percent}%", "Checking the download…", "Starting the installer…" |
| Move failed | "The move did not finish. Your data has not changed. You can try again." Reasons: no connection; not enough disk space; the download was damaged; the installation was cancelled (an administrator must approve it); the installation failed. Button "Try again". |
| Moved | Title "Inventory Management has moved". Body "Your data is now in the new app." Main button "Open the new app"; smaller choice "Use the old app anyway". |
| Use anyway blocked | "Close the new app first, then try again." |

## Error reporting in the bridge release

The existing reporting is kept. Failed move steps are reported with a fixed message
`MOVE_<STEP>_<REASON>`, with no paths and no data (FR-022).

## Publishing

- `package.json` version is `2.3.0`.
- `.github/workflows/publish.yml` runs on `workflow_dispatch` only, so a merge to `master` publishes
  nothing (FR-013). The maintainer runs it once for the bridge release.
- `README.md` points to the new app's download.
