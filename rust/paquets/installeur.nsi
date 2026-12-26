; Installeur Windows de LocalChunk (Serveur ou Client). Lancé par outils/paquets.mjs.
; Sans droits administrateur. Même emplacement et même entrée de désinstallation que la version 1.x, dont il prend
; la place ; accepte les options de sa mise à jour automatique : /S --updated --force-run.
Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
ManifestDPIAware true

!addplugindir /x86-unicode "${PLUGINS}"
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "Software\${GUID}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Adrien654, GPL-3.0-or-later"

!define EXE "${NAME}.exe"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${GUID}"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"

!insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; La langue de Windows est choisie toute seule ; anglais si elle manque.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "Italian"
!insertmacro MUI_LANGUAGE "Polish"
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "Turkish"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "Hindi"
!insertmacro MUI_LANGUAGE "Arabic"
!include "${TEXTS}"

Var Updated
Var Run

!macro Closed un
; Attend que l'application soit fermée : un programme en marche ne peut pas être remplacé.
Function ${un}WaitClosed
  StrCpy $R1 0
  ; 30 secondes pour une mise à jour silencieuse, 3 secondes avant de poser la question sinon.
  StrCpy $R3 60
  IfSilent +2
  StrCpy $R3 6
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\${EXE}"
      Return
    ${EndIf}
    ClearErrors
    FileOpen $R2 "$INSTDIR\${EXE}" a
    ${IfNot} ${Errors}
      FileClose $R2
      Return
    ${EndIf}
    IntOp $R1 $R1 + 1
    Sleep 500
    ${If} $R1 >= $R3
      IfSilent quit
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(running)" IDRETRY again
      quit:
      SetErrorLevel 2
      Quit
      again:
      StrCpy $R1 0
    ${EndIf}
  ${Loop}
FunctionEnd
!macroend
!insertmacro Closed ""
!insertmacro Closed "un."

Function .onInit
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  ${IfNot} ${Errors}
    StrCpy $Updated 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "--force-run" $R1
  ${IfNot} ${Errors}
    StrCpy $Run 1
  ${EndIf}
FunctionEnd

Section
  Call WaitClosed
  SetOutPath "$INSTDIR"

  ; Fichiers de la version 1.x (Electron) : liste fermée, l'utilisateur a pu choisir un dossier qui contient autre chose.
  ${If} ${FileExists} "$INSTDIR\resources\app.asar"
    RMDir /r "$INSTDIR\resources"
    RMDir /r "$INSTDIR\locales"
    Delete "$INSTDIR\LICENSE.electron.txt"
    Delete "$INSTDIR\LICENSES.chromium.html"
    Delete "$INSTDIR\${NAME}_wer.dll"
    Delete "$INSTDIR\chrome_100_percent.pak"
    Delete "$INSTDIR\chrome_200_percent.pak"
    Delete "$INSTDIR\resources.pak"
    Delete "$INSTDIR\d3dcompiler_47.dll"
    Delete "$INSTDIR\dxcompiler.dll"
    Delete "$INSTDIR\dxil.dll"
    Delete "$INSTDIR\ffmpeg.dll"
    Delete "$INSTDIR\libEGL.dll"
    Delete "$INSTDIR\libGLESv2.dll"
    Delete "$INSTDIR\vk_swiftshader.dll"
    Delete "$INSTDIR\vk_swiftshader_icd.json"
    Delete "$INSTDIR\vulkan-1.dll"
    Delete "$INSTDIR\icudtl.dat"
    Delete "$INSTDIR\snapshot_blob.bin"
    Delete "$INSTDIR\v8_context_snapshot.bin"
    Delete "$INSTDIR\uninstallerIcon.ico"
  ${EndIf}

  ClearErrors
  File "/oname=${EXE}" "${SRC}"
  ${If} ${Errors}
    SetErrorLevel 2
    Abort
  ${EndIf}
  File "/oname=LICENSE.txt" "${LICENSE}"
  File "/oname=THIRD_PARTY_NOTICES.txt" "${NOTICES}"
  WriteUninstaller "$INSTDIR\Uninstall ${NAME}.exe"

  ; Raccourcis : à la première installation seulement. Une mise à jour ne remet pas celui qu'on a supprimé.
  ReadRegStr $R3 HKCU "${UNKEY}" "UninstallString"
  ${If} $R3 == ""
  ${OrIf} ${FileExists} "$DESKTOP\${NAME}.lnk"
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${EXE}"
    WinShell::SetLnkAUMI "$DESKTOP\${NAME}.lnk" "${AUMID}"
  ${EndIf}
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}"
  ; Même identité que l'application : sans elle, Windows peut montrer une autre icône ou un second bouton.
  WinShell::SetLnkAUMI "$SMPROGRAMS\${NAME}.lnk" "${AUMID}"

  WriteRegStr HKCU "Software\${GUID}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\${GUID}" "ShortcutName" "${NAME}"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "${NAME} ${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNKEY}" "Publisher" "Adrien654"
  WriteRegStr HKCU "${UNKEY}" "URLInfoAbout" "https://localchunk.com"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall ${NAME}.exe" /currentuser'
  WriteRegStr HKCU "${UNKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall ${NAME}.exe" /currentuser /S'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $R4 $R5 $R6
  WriteRegDWORD HKCU "${UNKEY}" "EstimatedSize" $R4

!ifdef SCHEME
  WriteRegStr HKCU "Software\Classes\${SCHEME}" "" "URL:LocalChunk"
  WriteRegStr HKCU "Software\Classes\${SCHEME}" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\${SCHEME}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
!endif

  ${If} $Run == 1
  ${AndIf} ${Silent}
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

Section "Uninstall"
  Call un.WaitClosed
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.txt"
  Delete "$INSTDIR\Uninstall ${NAME}.exe"
  ; Vide seulement : rien d'autre n'est jamais effacé. Les serveurs, backups et réglages restent.
  RMDir "$INSTDIR"
  WinShell::UninstAppUserModelId "${AUMID}"
  Delete "$DESKTOP\${NAME}.lnk"
  Delete "$SMPROGRAMS\${NAME}.lnk"
!ifdef SCHEME
  ReadRegStr $R0 HKCU "Software\Classes\${SCHEME}\shell\open\command" ""
  ${If} $R0 == '"$INSTDIR\${EXE}" "%1"'
    DeleteRegKey HKCU "Software\Classes\${SCHEME}"
  ${EndIf}
!endif
  DeleteRegKey HKCU "${UNKEY}"
  DeleteRegKey HKCU "Software\${GUID}"
SectionEnd
