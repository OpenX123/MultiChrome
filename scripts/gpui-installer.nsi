Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"

!ifndef PRODUCT_ID
  !define PRODUCT_ID "MultiChrome"
!endif
!ifndef APP_MUTEX
  !define APP_MUTEX "local.chromedesk.desktop-sim"
!endif
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}"

Name "${PRODUCT_ID}"
OutFile "${OUTPUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT_ID}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "MultiChrome"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "MultiChrome Windows installer"
VIAddVersionKey "LegalCopyright" "Copyright (c) MultiChrome contributors"
!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_LICENSE "${PAYLOAD_DIR}\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

; Hold the same named mutex as MultiChrome until setup or uninstall exits.
!macro Initialize
  SetShellVarContext current
  SetRegView 64
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${APP_MUTEX}") p.r0 ?e'
  Pop $1
  ${If} $0 == 0
  ${OrIf} $1 == 183
    MessageBox MB_OK|MB_ICONEXCLAMATION "请退出 MultiChrome 后重试。" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

Function .onInit
  !insertmacro Initialize
FunctionEnd

Function un.onInit
  !insertmacro Initialize
FunctionEnd

Section "Install"
  ClearErrors
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${PAYLOAD_DIR}\LICENSE"
  File "${PAYLOAD_DIR}\third-party-rust.html"
  File /oname=MultiChrome.installing.exe "${PAYLOAD_DIR}\MultiChrome.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  IfErrors install_failed

  ; Replace the executable only after extraction succeeds.
  System::Call 'kernel32::MoveFileExW(w "$INSTDIR\MultiChrome.installing.exe", w "$INSTDIR\MultiChrome.exe", i 9) i.r0'
  ${If} $0 == 0
    Goto install_failed
  ${EndIf}

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${PRODUCT_ID}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" '"$INSTDIR\MultiChrome.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "MultiChrome contributors"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "https://github.com/OpenX123/MultiChrome"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  CreateShortCut "$SMPROGRAMS\${PRODUCT_ID}.lnk" "$INSTDIR\MultiChrome.exe"
  CreateShortCut "$DESKTOP\${PRODUCT_ID}.lnk" "$INSTDIR\MultiChrome.exe"
  IfErrors install_failed
  Goto done

install_failed:
  Delete "$INSTDIR\MultiChrome.installing.exe"
  MessageBox MB_OK|MB_ICONSTOP "MultiChrome 安装未完成。请确认安装目录可写后重试。" /SD IDOK
  SetErrorLevel 2
  Abort

done:
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\MultiChrome.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\third-party-rust.html"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\${PRODUCT_ID}.lnk"
  Delete "$DESKTOP\${PRODUCT_ID}.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
  RMDir "$INSTDIR"
SectionEnd
