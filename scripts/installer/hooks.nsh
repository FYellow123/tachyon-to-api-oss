; Both apps' Windows installers, in what they share a folder for (Tauri's installer hooks).
;
; Tachyon to API and Knowledge MCP have an installer each, and both go into one folder:
;
;   Tachyon to API\
;     tachyon-to-api.exe        uninstall.exe                      the one
;     knowledge-mcp.exe     uninstall-knowledge-mcp.exe    the other
;     knowledge_library-<version>.dll                                  both: one file while they are of
;                                                                  one version, else one each
;
; scripts/installer.mjs includes this file after defining
;   OWN_PRODUCT, OWN_UNINSTALLER, OTHER_PRODUCT, SHARED_FOLDER, SHARED_DATA, LIBRARY_SOURCE.
; Tauri's template writes every uninstaller as uninstall.exe, which is Tachyon to API's: the other
; app's is renamed, and a copy of Tachyon to API's kept meanwhile.

!define APPS_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define KEPT_UNINSTALLER "uninstall.kept"
!define DEFAULT_UNINSTALLER "uninstall.exe"

; A first install goes where the other app is, else into the shared folder. One that is installed
; already, or a folder given with /D, stays.
!macro UseSharedFolder
  Push $R9
  ReadRegStr $R9 HKCU "${APPS_KEY}\${OWN_PRODUCT}" "InstallLocation"
  ${If} $R9 == ""
  ${AndIf} $INSTDIR == "$LOCALAPPDATA\${OWN_PRODUCT}"
    ReadRegStr $R9 HKCU "${APPS_KEY}\${OTHER_PRODUCT}" "InstallLocation"
    ${If} $R9 == ""
      StrCpy $INSTDIR "$LOCALAPPDATA\${SHARED_FOLDER}"
    ${Else}
      Push $R8
      StrCpy $R8 $R9 1
      ${If} $R8 == '"' ; the template writes it in quotes
        StrCpy $R9 $R9 -1 1
      ${EndIf}
      Pop $R8
      StrCpy $INSTDIR $R9
    ${EndIf}
  ${EndIf}
  Pop $R9
!macroend

; With pages: before the first one, which shows the folder.
!define MUI_CUSTOMFUNCTION_GUIINIT UseSharedFolderInPages
Function UseSharedFolderInPages
  !insertmacro UseSharedFolder
FunctionEnd

; Delete the libraries neither app needs. KEEP: a version that stays ("": none).
!macro DeleteOldLibraries KEEP
  Push $R7
  Push $R8
  Push $R9
  ReadRegStr $R9 HKCU "${APPS_KEY}\${OTHER_PRODUCT}" "DisplayVersion"
  FindFirst $R7 $R8 "$INSTDIR\knowledge_library-*.dll"
  ${DoWhile} $R8 != ""
    ${If} $R8 != "knowledge_library-${KEEP}.dll"
    ${AndIf} $R8 != "knowledge_library-$R9.dll"
      Delete "$INSTDIR\$R8"
    ${EndIf}
    FindNext $R7 $R8
  ${Loop}
  FindClose $R7
  Pop $R9
  Pop $R8
  Pop $R7
!macroend

; Before the template writes or deletes uninstall.exe. A copy: when the user cancels after this,
; nothing is missing. (No uninstall.exe but a copy: an uninstaller ran in place just before, see
; PutBackOtherUninstaller.)
!macro KeepOtherUninstaller
  !if "${OWN_UNINSTALLER}" != "${DEFAULT_UNINSTALLER}"
    ${If} ${FileExists} "$INSTDIR\${DEFAULT_UNINSTALLER}"
      CopyFiles /SILENT /FILESONLY "$INSTDIR\${DEFAULT_UNINSTALLER}" "$INSTDIR\${KEPT_UNINSTALLER}"
    ${EndIf}
  !endif
!macroend

; After it. An installer that uninstalls the version before runs that one's uninstaller in place
; and then deletes uninstall.exe, whosever it is: the copy stays for that installer then.
!macro PutBackOtherUninstaller
  !if "${OWN_UNINSTALLER}" != "${DEFAULT_UNINSTALLER}"
    Push $R9
    ReadRegStr $R9 HKCU "${APPS_KEY}\${OTHER_PRODUCT}" "DisplayVersion"
    ${If} $R9 != ""
    ${AndIf} ${FileExists} "$INSTDIR\${KEPT_UNINSTALLER}"
      CopyFiles /SILENT /FILESONLY "$INSTDIR\${KEPT_UNINSTALLER}" "$INSTDIR\${DEFAULT_UNINSTALLER}"
    ${EndIf}
    ${If} $EXEDIR != $INSTDIR
    ${OrIf} $R9 == ""
      Delete "$INSTDIR\${KEPT_UNINSTALLER}"
    ${EndIf}
    Pop $R9
  !else
    Delete "$INSTDIR\${KEPT_UNINSTALLER}"
  !endif
!macroend

; The installer's window closes, also when the user cancels after the version before was
; uninstalled: put right what that left.
!if "${OWN_UNINSTALLER}" != "${DEFAULT_UNINSTALLER}"
  Function .onGUIEnd
    Push $R9
    ${If} ${FileExists} "$INSTDIR\${KEPT_UNINSTALLER}"
      ReadRegStr $R9 HKCU "${APPS_KEY}\${OTHER_PRODUCT}" "DisplayVersion"
      ${If} $R9 != ""
      ${AndIfNot} ${FileExists} "$INSTDIR\${DEFAULT_UNINSTALLER}"
        Rename "$INSTDIR\${KEPT_UNINSTALLER}" "$INSTDIR\${DEFAULT_UNINSTALLER}"
      ${EndIf}
      Delete "$INSTDIR\${KEPT_UNINSTALLER}"
    ${EndIf}
    ReadRegStr $R9 HKCU "${APPS_KEY}\${OWN_PRODUCT}" "DisplayVersion"
    ${If} $R9 == ""
      Delete "$INSTDIR\${OWN_UNINSTALLER}"
    ${EndIf}
    Pop $R9
  FunctionEnd
!endif

!macro NSIS_HOOK_PREINSTALL
  ${If} ${Silent} ; no pages: the folder was not chosen yet
    Push $R0
    StrCpy $R0 $INSTDIR
    !insertmacro UseSharedFolder
    ${If} $INSTDIR != $R0
      SetOutPath $INSTDIR
      RMDir $R0 ; the template has made it; only an empty one goes
    ${EndIf}
    Pop $R0
  ${EndIf}
  !insertmacro KeepOtherUninstaller
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Here, not before: the template has ended this app by now, which has the file open.
  ; The other app may run with the file of this version: it is the same one then, and stays.
  SetOverwrite try
  File "/oname=knowledge_library-${VERSION}.dll" "${LIBRARY_SOURCE}"
  SetOverwrite on
  !if "${OWN_UNINSTALLER}" != "${DEFAULT_UNINSTALLER}"
    Delete "$INSTDIR\${OWN_UNINSTALLER}"
    Rename "$INSTDIR\${DEFAULT_UNINSTALLER}" "$INSTDIR\${OWN_UNINSTALLER}"
    WriteRegStr HKCU "${APPS_KEY}\${OWN_PRODUCT}" "UninstallString" "$\"$INSTDIR\${OWN_UNINSTALLER}$\""
  !endif
  !insertmacro PutBackOtherUninstaller
  !insertmacro DeleteOldLibraries "${VERSION}"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro KeepOtherUninstaller
  ; "Delete the application data" would take the settings and tokens from the other app too: while
  ; that is installed, they stay.
  Push $R9
  ReadRegStr $R9 HKCU "${APPS_KEY}\${OTHER_PRODUCT}" "DisplayVersion"
  ${If} $R9 != ""
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
  Pop $R9
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !if "${OWN_UNINSTALLER}" != "${DEFAULT_UNINSTALLER}"
    Delete "$INSTDIR\${OWN_UNINSTALLER}"
  !endif
  !insertmacro PutBackOtherUninstaller
  !insertmacro DeleteOldLibraries ""
  RMDir "$INSTDIR" ; stays while the other app is in it
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$APPDATA\${SHARED_DATA}"
    RmDir /r "$LOCALAPPDATA\${SHARED_DATA}"
  ${EndIf}
!macroend
