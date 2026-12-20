; LocalChunk : page de fin de l'installeur.
; Le modèle d'electron-builder lance l'app avec ExecShellAsUser (passage par l'Explorateur, prévu pour les
; installeurs administrateur). L'installeur LocalChunk n'est jamais administrateur : ce détour bloquait la
; fenêtre plusieurs secondes (« Ne répond pas ») après « Terminer ». Lancement direct à la place.
!macro customFinishPage
  Function LcStartApp
    ${if} ${isUpdated}
      Exec '"$INSTDIR\${APP_EXECUTABLE_FILENAME}" --updated'
    ${else}
      Exec '"$INSTDIR\${APP_EXECUTABLE_FILENAME}"'
    ${endif}
  FunctionEnd

  !define MUI_FINISHPAGE_RUN
  !define MUI_FINISHPAGE_RUN_FUNCTION "LcStartApp"
  !insertmacro MUI_PAGE_FINISH
!macroend
