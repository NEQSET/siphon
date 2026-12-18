; Extra steps for Siphon's Windows installer (bundle > windows > nsis >
; installerHooks in tauri.conf.json).
;
; Uninstalling Siphon removes everything it put on the PC:
;   - the program itself and its shortcuts (the installer's own work);
;   - the helper programs it downloaded (yt-dlp, ffmpeg and Deno, about
;     450 MB) and their caches, in %LOCALAPPDATA%\Siphon;
;   - the folders that updates left in the temporary directory;
;   - the settings and the saved download list in %APPDATA%\Siphon, the
;     window's stored data, and the hidden ".siphon-partial" folders with
;     unfinished downloads. These three stay when the box "Keep my settings
;     and download list" is ticked.
; Downloaded videos and stats files are the user's own and are never touched.
;
; Nothing at all is removed
;   - during an update from inside the app (/UPDATE), and
;   - when a newer installer removes the old copy first ("uninstall before
;     installing"): that runs the uninstaller in place, from the install
;     folder, where a real uninstall runs from a temporary copy of itself.

!if "${PRODUCTNAME}" == ""
  !error "PRODUCTNAME is empty: the clean-up below would point at the wrong folders"
!endif

; 1 while the user's settings, list and unfinished downloads are to stay.
Var SiphonKeepData

; The box on the uninstaller's first page reads "Keep my settings and
; download list" (windows/English.nsh). The installer's own code reads the
; same box as "delete the application data", so its state is turned round
; here, before that code runs.
!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $SiphonKeepData 1
  ${If} $UpdateMode <> 1
  ${AndIf} $EXEDIR != $INSTDIR
    ; A real uninstall: everything goes unless the box was ticked. Without a
    ; window (silent or passive) there is no box, and everything goes.
    ${If} $DeleteAppDataCheckboxState = 1
      StrCpy $DeleteAppDataCheckboxState 0
    ${Else}
      StrCpy $SiphonKeepData 0
      StrCpy $DeleteAppDataCheckboxState 1
    ${EndIf}
  ${Else}
    ; An update, or a newer installer replacing this copy.
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
!macroend

; The folders updates downloaded their installer into:
; %TEMP%\<Product>-<version>-updater-<random letters>.
!macro SiphonRemoveUpdateFolders
  ClearErrors
  FindFirst $R0 $R1 "$TEMP\${PRODUCTNAME}-*-updater-*"
  ${DoUntil} ${Errors}
    ${If} $R1 != ""
    ${AndIf} ${FileExists} "$TEMP\$R1\*.*"
      RMDir /r "$TEMP\$R1"
    ${EndIf}
    ClearErrors
    FindNext $R0 $R1
  ${Loop}
  FindClose $R0
  ClearErrors
!macroend

; The work folders with unfinished downloads. Siphon writes each one it uses
; to work-folders.txt (UTF-16, one to a line; see src/leftovers.rs). A line
; is acted on only when it names a folder called exactly ".siphon-partial"
; by its full path, so nothing else can ever be removed through this list.
!macro SiphonRemoveWorkFolders
  ClearErrors
  FileOpen $R0 "$APPDATA\${PRODUCTNAME}\work-folders.txt" r
  ${IfNot} ${Errors}
    ${Do}
      ClearErrors
      FileReadUTF16LE $R0 $R1
      ${If} ${Errors}
        ${ExitDo}
      ${EndIf}
      ; Take the line ending off.
      ${Do}
        StrCpy $R2 $R1 1 -1
        ${If} $R2 == "$\r"
        ${OrIf} $R2 == "$\n"
          StrCpy $R1 $R1 -1
        ${Else}
          ${ExitDo}
        ${EndIf}
      ${Loop}
      StrCpy $R2 $R1 "" -16 ; the last sixteen letters
      StrCpy $R3 $R1 1 1    ; the second letter: the colon of "C:\..."
      StrCpy $R4 $R1 2      ; the first two: the "\\" of a network folder
      ${If} $R2 == "\.siphon-partial"
        ${If} $R3 == ":"
        ${OrIf} $R4 == "\\"
          RMDir /r "$R1"
        ${EndIf}
      ${EndIf}
    ${Loop}
    FileClose $R0
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} $EXEDIR != $INSTDIR
    SetShellVarContext current
    ; Program files, not the user's: these always go.
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\bin"
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\cache"
    !insertmacro SiphonRemoveUpdateFolders

    ${If} $SiphonKeepData <> 1
      ; The list of work folders is in the settings folder, so it is read first.
      !insertmacro SiphonRemoveWorkFolders
      RMDir /r "$APPDATA\${PRODUCTNAME}"
    ${EndIf}

    ; Only goes when nothing else is left in it.
    RMDir "$LOCALAPPDATA\${PRODUCTNAME}"
  ${EndIf}
!macroend
