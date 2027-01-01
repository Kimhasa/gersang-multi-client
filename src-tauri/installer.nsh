; What the app has put down in its folder and elsewhere goes with it. Its data goes with the
; checkbox of the uninstaller.

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\update.exe"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; A newer version that takes the place of this one goes on using them.
  ${If} $UpdateMode <> 1
    ; The start with Windows, see `startup.rs`.
    nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /F /TN "${PRODUCTNAME}"'
    Pop $0
    ; The name over its notifications, see `toast.rs`.
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\${BUNDLEID}"
  ${EndIf}
!macroend
