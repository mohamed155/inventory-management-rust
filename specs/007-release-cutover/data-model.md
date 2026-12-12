# Data model: Release and cutover

No database schema change and no new migration (Constitution I, FR-003). This spec adds a few small
files next to `app.db`, in the current app's user-data folder (`<data folder>`, research R9). Neither
app deletes them automatically, and neither uninstaller removes them (FR-012).

| File | Written by | Read by |
|------|------------|---------|
| `app.db` | both apps (never at the same time) | both apps |
| `app.db.adopted` | new app, spec 1 (adoption marker) | new app (spec 1, R9); bridge release ("you've moved" screen, FR-009a) |
| `preferences-export.json` | bridge release (move step 1) | new app (first launch) |
| `handover-state.json` | new app | new app |

## PreferencesExport (`preferences-export.json`)

Written once by the bridge release, with a temp file and a rename. UTF-8 JSON.

| Field | Type | Rule on import (each field on its own, FR-004) |
|-------|------|------------------------------------------------|
| `formatVersion` | integer | Must be `1`. Any other value, or a missing value, ignores the whole file (edge case "newer or unknown format version"). |
| `exportedAt` | ISO-8601 string | Informational; never validated. |
| `exportedBy` | string | Bridge release version, for example `2.3.0`; informational. |
| `lang` | string | `"en"` or `"ar"`; otherwise the default `"ar"`. |
| `settings.primaryColor` | string | One of `violet`, `blue`, `green`, `orange`, `red`, `zinc`; otherwise `violet`. |
| `settings.currency` | string | One of `EGP`, `USD`, `EUR`, `SAR`, `AED`, `GBP`; otherwise `EGP`. |
| `settings.dateFormat` | string | One of `dd/MM/yyyy`, `MM/dd/yyyy`, `yyyy-MM-dd`; otherwise `dd/MM/yyyy`. |
| `settings.expiryWarningDays` | number | A finite whole number ≥ 0 (spec 6's rule); otherwise `90`. |
| `settings.lowStockThreshold` | number | A finite whole number ≥ 0; otherwise `15`. |
| `settings.purchaseSaleEditMode` | string | `paymentOnly` or `fullEdit`; otherwise `fullEdit`. |
| `activeInventoryId` | string or null | Kept only if an inventory with this id exists in `app.db`; otherwise `null`. |

- A missing `settings` object, or a `settings` value that is not an object, gives the default for
  every setting.
- Unknown fields are ignored. The file MUST never contain the `user` record or any session data; the
  bridge release writes only the fields above (tested in the bridge release).
- The source values come from the current app's `localStorage` records `lang`, `app-settings` and
  `inventory` (`{ state: {…}, version: 0 }`, research R10).

## HandoverState (`handover-state.json`)

Owned by the new app; it is written with a temp file and a rename. A missing file means "nothing done
yet". An unreadable file (present but not valid JSON) is **not** treated as missing. Reading it as
missing would run the import again and overwrite preferences the user changed later (FR-005). In that
case the app skips both the import and the removal offer, reports the problem once (FR-023), and
leaves the file as it is.

| Field | Type | Meaning |
|-------|------|---------|
| `preferencesImport` | object or null | `{ outcome, at }`. `outcome` is one of `imported`, `missing`, `unreadable`, `unsupportedVersion`. Once set, it is never cleared, and no import ever runs again (FR-005). |
| `oldAppRemovalOffer` | object or null | `{ answer, at }`. `answer` is `accepted` (the old app was removed) or `declined`. Once set, the offer is never shown again (US3/AC6). |

### State transitions

**Preferences import** (two phases, research R10):

```text
(none) ──first launch, file missing────────────► missing
(none) ──first launch, file unreadable─────────► unreadable          (reported)
(none) ──first launch, formatVersion ≠ 1───────► unsupportedVersion
(none) ──first launch, file valid──► values returned to the frontend
         ──frontend applies them before first render, then confirms──► imported
         (no confirmation, e.g. the app was closed: nothing recorded; the next launch returns them again)
```

**Old-app removal offer** (FR-010):

```text
(none) ──first successful sign-in, old app installed──► offer shown
  offer ──user declines────────────────────────────► declined
  offer ──user accepts, uninstaller succeeds───────► accepted (shortcuts restored, R2)
  offer ──user accepts, administrator prompt cancelled or uninstall fails──► (none)  (offered again at
         the next sign-in; a translated message says it was not removed)
(none) ──old app not installed──► nothing shown, nothing recorded
```

## UpdateState (new app, in memory only)

```text
idle ──check finds a newer version──► available        → emit update-available
available ──user clicks Download──► downloading
downloading ──bytes downloaded and signature verified──► downloaded   → emit update-downloaded
downloading ──download or verification fails──► available       → emit update-error {stage: download}
downloaded ──user clicks Update now──► installing (the app exits; the installer restarts it)
installing ──install cannot start──► available               → emit update-error {stage: install}
any ──check fails or offline──► unchanged (silent, logged only)
downloading | downloaded ──scheduled check──► skipped
```

## BridgeTarget (bridge release, committed constant `src/bridge/target.ts`)

| Field | Example | Rule |
|-------|---------|------|
| `version` | `3.0.0` | The tested new-app version (rollout step 2); higher than every current-app version (FR-002). |
| `url` | `https://github.com/<owner>/inventory-management-desktop/releases/download/v3.0.0/Inventory.Management_3.0.0_x64-setup.exe` | HTTPS only. |
| `size` | bytes | Downloaded file must match exactly. |
| `sha256` | 64 hex characters | Downloaded file must match exactly (FR-006, research R6). |

## Error report (both runtimes)

Built from an allowlist (research R8): event id, timestamp, level, release, environment, OS name and
version, the tag `error_code`, the exception type, a fixed exception value, and stack frames with the
user-profile path rewritten. Nothing else is ever sent (FR-022, SC-005).
