!include "FileFunc.nsh"
!include "LogicLib.nsh"

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true
Name "meh"
OutFile "${TO}"
Icon "..\icons\meh.ico"
UninstallIcon "..\icons\meh.ico"
InstallDir "$LOCALAPPDATA\Programs\meh"
BrandingText " "
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true

VIProductVersion "${NUMBERS}"
VIAddVersionKey "ProductName" "meh"
VIAddVersionKey "FileDescription" "Installs meh"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\meh"
!define WEBVIEW2 "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define GET_WEBVIEW2 "https://go.microsoft.com/fwlink/p/?LinkId=2124703"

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
    MessageBox MB_RETRYCANCEL|MB_ICONINFORMATION "Quit meh first. If its window is closed, it's in the tray. Your threads keep running." /SD IDCANCEL IDRETRY again
    SetErrorLevel 2
    Quit
  closed:
!macroend

!macro FindWebView2 found
  ReadRegStr ${found} HKLM "${WEBVIEW2}" "pv"
  ${If} ${found} == ""
  ${OrIf} ${found} == "0.0.0.0"
    ReadRegStr ${found} HKCU "${WEBVIEW2}" "pv"
  ${EndIf}
  ${If} ${found} == "0.0.0.0"
    StrCpy ${found} ""
  ${EndIf}
!macroend

Section
  !insertmacro WaitUntilClosed
  SetOutPath "$INSTDIR"
  File "${FROM}\meh.exe"
  File "${FROM}\WebView2Loader.dll"
  Delete "$INSTDIR\mehd-*"
  File "${FROM}\mehd-*"
  RMDir /r "$INSTDIR\speech"
  File /r "${FROM}\speech"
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

Section
  !insertmacro FindWebView2 $0
  ${If} $0 == ""
    DetailPrint "Getting WebView2 from Microsoft"
    InitPluginsDir
    nsExec::Exec '"$SYSDIR\curl.exe" -fsSL --proto-redir =https -o "$PLUGINSDIR\webview2.exe" "${GET_WEBVIEW2}"'
    Pop $0
    ExecWait '"$PLUGINSDIR\webview2.exe" /silent /install'
    !insertmacro FindWebView2 $0
    ${If} $0 == ""
      MessageBox MB_OK|MB_ICONINFORMATION "meh is installed, but it can't show conversations without Microsoft's WebView2. Get it from https://go.microsoft.com/fwlink/p/?LinkId=2124703" /SD IDOK
    ${EndIf}
  ${EndIf}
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
  Delete "$INSTDIR\mehd-*"
  RMDir /r "$INSTDIR\speech"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\meh.lnk"
  ${For} $1 1 20
    RMDir /r "$LOCALAPPDATA\meh\web"
    ${IfNot} ${FileExists} "$LOCALAPPDATA\meh\web\*.*"
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}
  RMDir "$LOCALAPPDATA\meh"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
