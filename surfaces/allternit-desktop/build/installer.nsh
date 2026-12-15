; ─────────────────────────────────────────────────────────────────────────────
; Allternit Desktop — Custom NSIS Installer Script
;
; Injected via electron-builder nsis.include.
; Customises Welcome, Directory, Installing, and Finish pages.
; ─────────────────────────────────────────────────────────────────────────────

; ── Colours ───────────────────────────────────────────────────────────────────
; Background and text colours for the inner (non-sidebar) panel area.
; NSIS uses BBGGRR hex format.
!define MUI_BGCOLOR          "1A140A"   ; deep dark (matches sidebar gradient end)
!define MUI_TEXTCOLOR        "8CB0D4"   ; muted gold (D4B08C → reversed)

; Header and sidebar images are defined by electron-builder via package.json installerHeader, installerSidebar properties

; ── Abort confirmation ────────────────────────────────────────────────────────
!define MUI_ABORTWARNING
!define MUI_ABORTWARNING_TEXT          "Are you sure you want to quit the Allternit installer?"
!define MUI_ABORTWARNING_CANCEL_DEFAULT

; ── Welcome page ──────────────────────────────────────────────────────────────
!define MUI_WELCOMEPAGE_TITLE          "Welcome to Allternit  |  A://"
!define MUI_WELCOMEPAGE_TEXT           "This wizard will guide you through the installation of Allternit Desktop.$\r$\n$\r$\nAllternit Desktop runs your bots, chats, projects and code on this computer, paired with your Allternit account.$\r$\n$\r$\nClick Next to continue."

; ── Directory page ────────────────────────────────────────────────────────────
!define MUI_DIRECTORYPAGE_TEXT_TOP     "Choose where to install Allternit Desktop."
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "Installation Folder"

; ── Finish page ───────────────────────────────────────────────────────────────
!define MUI_FINISHPAGE_TITLE           "Allternit Installed  |  A://"
!define MUI_FINISHPAGE_TEXT            "Allternit Desktop has been installed on your computer.$\r$\n$\r$\nType A:// in any supported browser or launcher to open your platform.$\r$\n$\r$\nClick Finish to close this wizard."
; MUI_FINISHPAGE_RUN defined by electron-builder
!define MUI_FINISHPAGE_RUN_TEXT        "Launch Allternit"
!define MUI_FINISHPAGE_LINK            "Visit allternit.com"
!define MUI_FINISHPAGE_LINK_LOCATION   "https://allternit.com"
; MUI_FINISHPAGE_SHOWREADME defined by electron-builder
; MUI_FINISHPAGE_NOREBOOTSUPPORT defined by electron-builder

; ── Uninstaller finish page ───────────────────────────────────────────────────
!define MUI_UNFINISHPAGE_NOAUTOCLOSE

; ── Progress bar ──────────────────────────────────────────────────────────────
; Use smooth progress bar so it feels like a modern installer
!define MUI_INSTFILESPAGE_PROGRESSBAR  "smooth"

; ── Uninstall: remove the gizzi CLI shim ─────────────────────────────────────
; The app writes %LOCALAPPDATA%\Allternit\bin\gizzi.cmd on first run
; (src/main/windows-gizzi-path.ts). The PATH entry stays; an empty folder on
; PATH is harmless and a reinstall reuses it.
!macro customUnInstall
  Delete "$LOCALAPPDATA\Allternit\bin\gizzi.cmd"
  RMDir "$LOCALAPPDATA\Allternit\bin"
!macroend

; ── Uninstall: remove the Files drive sync roots ─────────────────────────────
; The Files drive helper (native/files-win, resources\files-win) registers one
; Cloud Files sync root per computer ("Allternit · <computer>" in Explorer).
; Unregister them while the exe still exists: customUnInstall runs after
; $INSTDIR is deleted, so this goes in un.onInit. Skipped on updates (the old
; uninstaller runs with --updated), so an update keeps every sync root.
; Files the user opened stay on disk as normal files; cloud-only placeholders go.
!macro customUnInit
  ${ifNot} ${isUpdated}
    ${If} ${FileExists} "$INSTDIR\resources\files-win\allternit-files-win.exe"
      nsExec::Exec 'taskkill /F /IM allternit-files-win.exe'
      Pop $0
      nsExec::Exec '"$INSTDIR\resources\files-win\allternit-files-win.exe" unregister-all'
      Pop $0
    ${EndIf}
    ; Device Access host (native/device-win): stop it, remove its sparse
    ; identity package and its Run-at-login entry. Its state file
    ; (%LOCALAPPDATA%\Allternit\device-host.json) stays, like other settings.
    ${If} ${FileExists} "$INSTDIR\resources\device-win\AllternitDeviceHost.exe"
      nsExec::Exec 'taskkill /F /IM AllternitDeviceHost.exe'
      Pop $0
      nsExec::Exec '"$INSTDIR\resources\device-win\AllternitDeviceHost.exe" --unregister'
      Pop $0
      DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AllternitDeviceHost" ; = LOGIN_ITEM_NAME in win-host-service.ts
    ${EndIf}
  ${endIf}
!macroend
