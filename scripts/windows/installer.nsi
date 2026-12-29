; Novel-Genius Windows 安装器（NSIS，需 makensis）。
; 由 scripts/bundle-windows.ps1 调用：makensis /DROOT=<仓库根> /DBIN=<exe路径> installer.nsi
; 产物：target/NovelGenius-Setup.exe。实机安装/卸载尚待 Windows 验证。

!ifndef ROOT
  !define ROOT "..\.."
!endif
!ifndef BIN
  !define BIN "${ROOT}\target\release\novel-genius.exe"
!endif

!include "MUI2.nsh"

!define MUI_ICON "${ROOT}\crates\app\resources\novel-genius.ico"
!define MUI_UNICON "${ROOT}\crates\app\resources\novel-genius.ico"

Name "Novel-Genius"
OutFile "${ROOT}\target\NovelGenius-Setup.exe"
InstallDir "$PROGRAMFILES64\Novel-Genius"
InstallDirRegKey HKLM "Software\Novel-Genius" "InstallDir"
RequestExecutionLevel admin
Unicode true

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Section "Install"
  SetOutPath "$INSTDIR"
  File "${BIN}"
  ; 卸载器
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; 开始菜单快捷方式
  CreateDirectory "$SMPROGRAMS\Novel-Genius"
  CreateShortcut "$SMPROGRAMS\Novel-Genius\Novel-Genius.lnk" "$INSTDIR\novel-genius.exe"
  CreateShortcut "$SMPROGRAMS\Novel-Genius\卸载.lnk" "$INSTDIR\Uninstall.exe"
  ; 注册安装信息（控制面板卸载项）
  WriteRegStr HKLM "Software\Novel-Genius" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Novel-Genius" "DisplayName" "Novel-Genius"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Novel-Genius" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Novel-Genius" "DisplayIcon" "$INSTDIR\novel-genius.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Novel-Genius" "Publisher" "Novel-Genius contributors"
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\novel-genius.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Novel-Genius\Novel-Genius.lnk"
  Delete "$SMPROGRAMS\Novel-Genius\卸载.lnk"
  RMDir "$SMPROGRAMS\Novel-Genius"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Novel-Genius"
  DeleteRegKey HKLM "Software\Novel-Genius"
SectionEnd
