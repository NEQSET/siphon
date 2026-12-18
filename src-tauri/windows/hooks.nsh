; Extra steps for Siphon's Windows installer (bundle > windows > nsis >
; installerHooks in tauri.conf.json).
;
; Siphon downloads its helper programs (yt-dlp, ffmpeg and Deno, about
; 450 MB) into %LOCALAPPDATA%\Siphon\bin when it first runs. The installer
; did not put them there, so the uninstaller would leave them behind.
;
; They are removed when Siphon is really uninstalled, and kept
;  - during an update from inside the app (/UPDATE), and
;  - when a newer installer removes the old copy first ("uninstall before
;    installing"): that runs the uninstaller in place, from the install
;    folder, where a real uninstall runs from a temporary copy of itself.

!if "${PRODUCTNAME}" == ""
  !error "PRODUCTNAME is empty: the clean-up below would point at the wrong folder"
!endif

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} $EXEDIR != $INSTDIR
    SetShellVarContext current
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\bin"
    ; Only goes when nothing else is left in it.
    RMDir "$LOCALAPPDATA\${PRODUCTNAME}"

    ; "Delete the application data" also clears the settings and the saved
    ; download list. Tauri itself only clears the folders named after the
    ; app's identifier; Siphon keeps these two under its own name.
    ${If} $DeleteAppDataCheckboxState = 1
      RMDir /r "$APPDATA\${PRODUCTNAME}"
    ${EndIf}
  ${EndIf}
!macroend
