; Membrane installer for Windows (NSIS 3). Built by packaging/build.sh windows, which passes:
;   /DVERSION=0.1.0  /DEXE=path\to\membrane.exe  /DLICENSES=path\to\THIRD-PARTY-LICENSES.txt
;   /DOUTFILE=path\to\Membrane-0.1.0-setup-x64.exe
;
; The app's updater runs it as `setup.exe /S /RELAUNCH`: silent, and Membrane is started again
; (with --after-update) once the files are in place.
;
; Per user, no administrator rights: the program goes in %LOCALAPPDATA%\Programs\Membrane and
; everything else under HKCU. Magnet links and .torrent files are registered with the same
; keys the app writes for Settings > General > Use Membrane (src/handlers.rs), so either one
; can set them up and the uninstaller removes both.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "VERSION is not set"
!endif

!define APP "Membrane"
!define EXE_NAME "membrane.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Membrane"
!define APP_KEY "Software\Membrane"
!define CLASSES "Software\Classes"
!define MAGNET_PROGID "Membrane.Magnet"
!define TORRENT_PROGID "Membrane.Torrent"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Membrane"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 xzpy"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "..\..\crates\membrane-app\data\icon\membrane.ico"
!define MUI_UNICON "..\..\crates\membrane-app\data\icon\membrane.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC

!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE_NAME}"
!define MUI_FINISHPAGE_RUN_TEXT "Start Membrane"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!define MUI_COMPONENTSPAGE_TEXT_TOP "Downloaded files are never removed. Tick the box below to also remove your settings and the list of torrents."
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ---- Helpers ----

; Ask a running Membrane to quit (it saves its torrent list first) and wait until it has.
; The copy of the new program in $PLUGINSDIR does the asking, so this also works on a first
; install while a Membrane built elsewhere runs.
!macro QuitRunning EXE
  nsExec::Exec '"${EXE}" --quit'
  Pop $0
!macroend

; The program file may still be held for a moment after the old Membrane let go of its lock:
; wait until it can be written, up to 15 s.
!macro WaitWritable FILE
  StrCpy $1 0
  ${Do}
    ClearErrors
    IfFileExists "${FILE}" 0 +2
    FileOpen $0 "${FILE}" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 > 30
      ${Break}
    ${EndIf}
    Sleep 500
  ${Loop}
!macroend

!macro NotifyShell
  ; SHCNE_ASSOCCHANGED: Explorer re-reads file and link associations.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; ---- Install ----

Section "Membrane" SecApp
  SectionIn RO
  InitPluginsDir
  File "/oname=$PLUGINSDIR\${EXE_NAME}" "${EXE}"
  !insertmacro QuitRunning "$PLUGINSDIR\${EXE_NAME}"
  !insertmacro WaitWritable "$INSTDIR\${EXE_NAME}"

  SetOutPath "$INSTDIR"
  File "/oname=${EXE_NAME}" "${EXE}"
  File "/oname=THIRD-PARTY-LICENSES.txt" "${LICENSES}"
  File "/oname=NOTICE.txt" "..\..\NOTICE"
  File "/oname=LICENSE-MIT.txt" "..\..\LICENSE-MIT"
  File "/oname=LICENSE-APACHE.txt" "..\..\LICENSE-APACHE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"

  ; Apps > Installed apps.
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Membrane contributors"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\${EXE_NAME}",0'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/Nukvah/membrane"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ; Size in KB, for the list of installed apps.
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" "$0"

  ; Membrane in "Open with" and in Settings > Apps > Default apps, as the app's button does.
  ; Whether it becomes the default is the next section.
  WriteRegStr HKCU "${CLASSES}\${MAGNET_PROGID}" "" "Magnet link"
  WriteRegStr HKCU "${CLASSES}\${MAGNET_PROGID}" "URL Protocol" ""
  WriteRegStr HKCU "${CLASSES}\${MAGNET_PROGID}\DefaultIcon" "" '"$INSTDIR\${EXE_NAME}",0'
  WriteRegStr HKCU "${CLASSES}\${MAGNET_PROGID}\shell\open\command" "" '"$INSTDIR\${EXE_NAME}" "%1"'
  WriteRegStr HKCU "${CLASSES}\${TORRENT_PROGID}" "" "Torrent file"
  WriteRegStr HKCU "${CLASSES}\${TORRENT_PROGID}\DefaultIcon" "" '"$INSTDIR\${EXE_NAME}",0'
  WriteRegStr HKCU "${CLASSES}\${TORRENT_PROGID}\shell\open\command" "" '"$INSTDIR\${EXE_NAME}" "%1"'
  WriteRegStr HKCU "${CLASSES}\.torrent\OpenWithProgids" "${TORRENT_PROGID}" ""
  WriteRegStr HKCU "${APP_KEY}\Capabilities" "ApplicationName" "${APP}"
  WriteRegStr HKCU "${APP_KEY}\Capabilities" "ApplicationDescription" "BitTorrent client"
  WriteRegStr HKCU "${APP_KEY}\Capabilities\FileAssociations" ".torrent" "${TORRENT_PROGID}"
  WriteRegStr HKCU "${APP_KEY}\Capabilities\URLAssociations" "magnet" "${MAGNET_PROGID}"
  WriteRegStr HKCU "Software\RegisteredApplications" "${APP}" "${APP_KEY}\Capabilities"

  ; An "Open at login" entry from a Membrane run elsewhere would start the old program.
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APP}"
  ${If} $0 != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APP}" '"$INSTDIR\${EXE_NAME}" --background'
  ${EndIf}
SectionEnd

Section "Start menu shortcut" SecStartMenu
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE_NAME}" "" "$INSTDIR\${EXE_NAME}" 0
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE_NAME}" "" "$INSTDIR\${EXE_NAME}" 0
SectionEnd

Section "Open magnet links and .torrent files with Membrane" SecHandler
  ; The classes Windows falls back to when the user hasn't picked an app. If another app is
  ; the user's choice, Windows keeps it; Settings > General in Membrane then offers to change it.
  WriteRegStr HKCU "${CLASSES}\magnet" "" "URL:Magnet link"
  WriteRegStr HKCU "${CLASSES}\magnet" "URL Protocol" ""
  WriteRegStr HKCU "${CLASSES}\magnet\DefaultIcon" "" '"$INSTDIR\${EXE_NAME}",0'
  WriteRegStr HKCU "${CLASSES}\magnet\shell\open\command" "" '"$INSTDIR\${EXE_NAME}" "%1"'
  WriteRegStr HKCU "${CLASSES}\.torrent" "" "${TORRENT_PROGID}"
  WriteRegStr HKCU "${CLASSES}\.torrent" "Content Type" "application/x-bittorrent"
SectionEnd

Section "-Done"
  !insertmacro NotifyShell
  ; An update from inside the app: open Membrane again.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RELAUNCH" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\${EXE_NAME}" --after-update'
  ${EndIf}
SectionEnd

; ---- Uninstall ----

Section "un.Membrane" UnSecApp
  SectionIn RO
  !insertmacro QuitRunning "$INSTDIR\${EXE_NAME}"

  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  ; The app id the notifications show under (crates/membrane-app/src/notify.rs).
  DeleteRegKey HKCU "${CLASSES}\AppUserModelId\Membrane.Membrane"

  ; Links and files: only what points at this Membrane, so another client's setup stays.
  ReadRegStr $0 HKCU "${CLASSES}\magnet\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\${EXE_NAME}" "%1"'
    DeleteRegKey HKCU "${CLASSES}\magnet"
  ${EndIf}
  ReadRegStr $0 HKCU "${CLASSES}\.torrent" ""
  ${If} $0 == "${TORRENT_PROGID}"
    DeleteRegValue HKCU "${CLASSES}\.torrent" ""
  ${EndIf}
  DeleteRegValue HKCU "${CLASSES}\.torrent\OpenWithProgids" "${TORRENT_PROGID}"
  DeleteRegKey /ifempty HKCU "${CLASSES}\.torrent\OpenWithProgids"
  DeleteRegKey HKCU "${CLASSES}\${MAGNET_PROGID}"
  DeleteRegKey HKCU "${CLASSES}\${TORRENT_PROGID}"
  DeleteRegValue HKCU "Software\RegisteredApplications" "${APP}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APP}"
  DeleteRegKey HKCU "${APP_KEY}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  !insertmacro NotifyShell

  Delete "$INSTDIR\${EXE_NAME}"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\LICENSE-MIT.txt"
  Delete "$INSTDIR\LICENSE-APACHE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

Section /o "un.Settings and torrent list" UnSecState
  ; Settings, the torrent list with its progress, window size and the DHT table.
  ; Downloaded files live elsewhere and are kept.
  RMDir /r "$APPDATA\Membrane"
SectionEnd
