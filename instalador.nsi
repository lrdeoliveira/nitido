; Instalador do Nítido para Windows 10 e 11 (64 bits). Monte com: makensis -DVERSAO=1.1.0 instalador.nsi
; Usa dist/windows/Nitido e dist/windows/vc_redist.x64.exe, criados por empacotar-outros.sh.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"

!ifndef VERSAO
  !define VERSAO "1.1.0"
!endif
!define CHAVE "Software\Microsoft\Windows\CurrentVersion\Uninstall\Nitido"

Name "Nítido"
OutFile "dist/Nitido-${VERSAO}-Windows-instalador.exe"
InstallDir "$PROGRAMFILES64\Nitido"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "Nítido ${VERSAO}"
VIProductVersion "${VERSAO}.0"
VIAddVersionKey /LANG=1046 "ProductName" "Nítido"
VIAddVersionKey /LANG=1046 "FileDescription" "Instalador do Nítido"
VIAddVersionKey /LANG=1046 "FileVersion" "${VERSAO}"
VIAddVersionKey /LANG=1046 "ProductVersion" "${VERSAO}"
VIAddVersionKey /LANG=1046 "LegalCopyright" "Nítido"

!define MUI_ICON "recursos/nitido.ico"
!define MUI_UNICON "recursos/nitido.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Nitido.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o Nítido"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "O Nítido precisa do Windows de 64 bits."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Section "Nítido"
  SetOutPath "$INSTDIR"
  File /r "dist\windows\Nitido\*.*"

  ; A IA precisa do Visual C++ 2015-2022 (14.40 ou mais novo). Instala só se faltar ou for antigo.
  ReadRegDWORD $0 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
  ReadRegDWORD $1 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Minor"
  ${If} $0 != 1
  ${OrIf} $1 < 40
    DetailPrint "Instalando o Visual C++ da Microsoft…"
    SetOutPath "$PLUGINSDIR"
    File "dist\windows\vc_redist.x64.exe"
    ExecWait '"$PLUGINSDIR\vc_redist.x64.exe" /install /quiet /norestart' $2
    DetailPrint "Visual C++: código $2"
    SetOutPath "$INSTDIR"
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\Nítido.lnk" "$INSTDIR\Nitido.exe" "" "$INSTDIR\nitido.ico"
  CreateShortcut "$DESKTOP\Nítido.lnk" "$INSTDIR\Nitido.exe" "" "$INSTDIR\nitido.ico"

  WriteUninstaller "$INSTDIR\Desinstalar.exe"
  WriteRegStr HKLM "${CHAVE}" "DisplayName" "Nítido"
  WriteRegStr HKLM "${CHAVE}" "DisplayVersion" "${VERSAO}"
  WriteRegStr HKLM "${CHAVE}" "DisplayIcon" "$INSTDIR\nitido.ico"
  WriteRegStr HKLM "${CHAVE}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${CHAVE}" "UninstallString" '"$INSTDIR\Desinstalar.exe"'
  WriteRegDWORD HKLM "${CHAVE}" "NoModify" 1
  WriteRegDWORD HKLM "${CHAVE}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetRegView 64
  Delete "$SMPROGRAMS\Nítido.lnk"
  Delete "$DESKTOP\Nítido.lnk"
  ; Apaga só o que o instalador colocou. Preferências e IAs adicionadas (em %APPDATA%\Nitido) ficam.
  Delete "$INSTDIR\Nitido.exe"
  Delete "$INSTDIR\nitido.ico"
  Delete "$INSTDIR\LEIA-ME.txt"
  RMDir /r "$INSTDIR\ia"
  RMDir /r "$INSTDIR\ferramentas"
  RMDir /r "$INSTDIR\licencas"
  Delete "$INSTDIR\Desinstalar.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${CHAVE}"
SectionEnd
