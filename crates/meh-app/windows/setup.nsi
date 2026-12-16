!include "FileFunc.nsh"

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
Name "meh"
OutFile "${TO}"
Icon "..\icons\meh.ico"
UninstallIcon "..\icons\meh.ico"
InstallDir "$LOCALAPPDATA\Programs\meh"
BrandingText " "
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "meh"
VIAddVersionKey "FileDescription" "Installs meh"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\meh"

Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

!macro WaitUntilClosed
  StrCpy $1 0
  again:
    IfFileExists "$INSTDIR\meh.exe" 0 closed
    ClearErrors
    FileOpen $0 "$INSTDIR\meh.exe" a
    IfErrors open
    FileClose $0
    Goto closed
  open:
    IfSilent 0 ask
    IntOp $1 $1 + 1
    IntCmp $1 120 ask 0 ask
    Sleep 500
    Goto again
  ask:
    MessageBox MB_RETRYCANCEL|MB_ICONINFORMATION "Close meh first. Your threads keep running." /SD IDCANCEL IDRETRY again
    SetErrorLevel 2
    Quit
  closed:
!macroend

Section
  !insertmacro WaitUntilClosed
  SetOutPath "$INSTDIR"
  File "${FROM}\meh.exe"
  File "${FROM}\WebView2Loader.dll"
  File "${FROM}\mehd-linux-x64"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\meh.lnk" "$INSTDIR\meh.exe"

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "meh"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\meh.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "meh"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Function .onInstSuccess
  IfSilent 0 show
    ${GetParameters} $R0
    ClearErrors
    ${GetOptions} $R0 "/OPEN" $R1
    IfErrors done
  show:
    Exec '"$INSTDIR\meh.exe"'
  done:
FunctionEnd

Section "Uninstall"
  !insertmacro WaitUntilClosed
  Delete "$INSTDIR\meh.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\mehd-linux-x64"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\meh.lnk"
  RMDir /r "$LOCALAPPDATA\meh\web"
  RMDir "$LOCALAPPDATA\meh"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
