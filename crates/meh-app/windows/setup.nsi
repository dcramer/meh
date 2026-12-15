; The Windows installer. scripts/package.sh builds it, on Linux too:
;
;   makensis -DVERSION=0.1.0 -DFROM=<folder with the files> -DTO=<setup.exe> setup.nsi
;
; It has nothing to ask. It installs meh for you, without administrator rights, and opens
; it. Running a newer one updates meh.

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

; Windows won't replace or remove a program that's open.
!macro WaitUntilClosed
  again:
    IfFileExists "$INSTDIR\meh.exe" 0 closed
    ClearErrors
    FileOpen $0 "$INSTDIR\meh.exe" a
    IfErrors open
    FileClose $0
    Goto closed
  open:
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
  IfSilent +2
  Exec '"$INSTDIR\meh.exe"'
FunctionEnd

; Leaves your settings, and mehd in WSL with your threads.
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
