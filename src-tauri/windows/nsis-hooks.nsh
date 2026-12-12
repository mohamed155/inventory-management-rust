; Spec 007, research R1 and R12.
;
; The current (Electron) app's uninstaller deletes its whole install folder (`RMDir /r $INSTDIR`).
; Both apps stay installed until the user accepts the removal offer (FR-010), so the new app must not
; share the current app's folder: removing the old app would delete the new one with it.
;
; The current app's uninstaller is "Uninstall Inventory Management.exe" (the new app's is
; "uninstall.exe"), so its presence in the chosen folder means the folder is occupied.
; This hook runs after SetOutPath and before any file is copied.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${FileExists} "$INSTDIR\Uninstall Inventory Management.exe"
    StrCpy $INSTDIR "$INSTDIR App"
    SetOutPath $INSTDIR
  ${EndIf}
!macroend
