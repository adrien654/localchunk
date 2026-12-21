// Lanceur portable plus rapide : adapte le modèle NSIS « portable.nsi » d'electron-builder avant la construction.
//
// Modèle d'origine : à CHAQUE lancement, l'app (~320 Mo) est décompressée dans %TEMP% (≈ 8 s, quel que soit
// le disque : c'est la décompression qui coûte), puis effacée à la fermeture. Le lanceur garde aussi son .exe
// ouvert tant que l'app tourne, ce qui empêche de le remplacer lors d'une mise à jour.
//
// Modèle adapté :
//  - décompression UNE fois par version dans %LOCALAPPDATA%\LocalChunk-portable\<app>\<id de build> ;
//    un fichier témoin « .lc-unpacked » n'est écrit qu'à la fin (une copie interrompue est refaite) ;
//  - lancements suivants : chaque fichier est comparé à la liste d'empreintes embarquée dans le lanceur
//    (portable-verify.ps1). Tout est intact : l'app démarre depuis ce dossier. Sinon, elle est décompressée à neuf ;
//  - le lanceur se ferme dès que l'app est lancée (il ne verrouille plus le .exe).
// Les anciennes versions sont supprimées par l'app (cleanOldPortableCaches dans update/updater.ts).
//
// Idempotent : sans effet si le modèle est déjà adapté. Échoue si le modèle d'origine a changé.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const file = path.join(path.dirname(require.resolve('app-builder-lib/package.json')), 'templates', 'nsis', 'portable.nsi');
let s = fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n');
const MARK = '; LocalChunk: lanceur portable avec cache verifie';
const here = path.dirname(fileURLToPath(import.meta.url));
if (s.includes('; LocalChunk: lanceur portable') && !s.includes(MARK)) {
  throw new Error('portable.nsi : adapté par une ancienne version de ce script. Lance « npm ci » puis recommence.');
}
if (s.includes(MARK)) {
  console.log('portable.nsi : déjà adapté');
  process.exit(0);
}

const before = `  StrCpy $INSTDIR "$PLUGINSDIR\\app"
  !ifdef UNPACK_DIR_NAME
    StrCpy $INSTDIR "$TEMP\\\${UNPACK_DIR_NAME}"
  !endif

  RMDir /r $INSTDIR
  SetOutPath $INSTDIR
`;
const after = `  ${MARK}
  StrCpy $INSTDIR "$LOCALAPPDATA\\LocalChunk-portable\\\${APP_FILENAME}\\\${UNPACK_DIR_NAME}"

  !tempfile LC_LIST
  !system 'node "${path.join(here, 'portable-manifest.mjs')}" "\${APP_64}" "\${LC_LIST}"' = 0
  InitPluginsDir
  File "/oname=$PLUGINSDIR\\lc-files.txt" "\${LC_LIST}"
  File "/oname=$PLUGINSDIR\\lc-verify.ps1" "${path.join(here, 'portable-verify.ps1')}"
  !delfile "\${LC_LIST}"

  StrCpy $2 "1"
  \${If} \${FileExists} "$INSTDIR\\.lc-unpacked"
    ; Le lanceur est en 32 bits : Sysnative mene au PowerShell 64 bits.
    StrCpy $3 "$WINDIR\\Sysnative\\WindowsPowerShell\\v1.0\\powershell.exe"
    \${IfNot} \${FileExists} $3
      StrCpy $3 "$SYSDIR\\WindowsPowerShell\\v1.0\\powershell.exe"
    \${EndIf}
    nsExec::Exec '"$3" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\\lc-verify.ps1" -Dir "$INSTDIR" -List "$PLUGINSDIR\\lc-files.txt"'
    Pop $2
  \${EndIf}

  \${If} $2 != "0"
  \${If} \${FileExists} "$INSTDIR\\*.*"
    ClearErrors
    Rename "$INSTDIR" "$INSTDIR.bad"
    \${If} \${Errors}
      ; Dossier utilise (app deja ouverte) : on n'y touche pas, dossier neuf (nettoye plus tard par l'app).
      System::Call 'kernel32::GetTickCount()i .r4'
      StrCpy $INSTDIR "$INSTDIR-$4"
    \${Else}
      RMDir /r "$INSTDIR.bad"
    \${EndIf}
  \${EndIf}
  RMDir /r $INSTDIR
  SetOutPath $INSTDIR
`;
const runBefore = `  System::Call 'Kernel32::SetEnvironmentVariable(t, t)i ("PORTABLE_EXECUTABLE_DIR", "$EXEDIR").r0'`;
const runAfter = `  FileOpen $1 "$INSTDIR\\.lc-unpacked" w
  FileWrite $1 "ok"
  FileClose $1
  \${EndIf}
  SetOutPath $INSTDIR

${runBefore}`;
const execBefore = `\tExecWait "$INSTDIR\\\${APP_EXECUTABLE_FILENAME} $R0" $0
  SetErrorLevel $0

  SetOutPath $EXEDIR
\tRMDir /r $INSTDIR
SectionEnd`;
const execAfter = `  Exec '"$INSTDIR\\\${APP_EXECUTABLE_FILENAME}" $R0'
SectionEnd`;

for (const [a, label] of [[before, 'dossier'], [runBefore, 'variables'], [execBefore, 'lancement']]) {
  if (!s.includes(a)) throw new Error(`portable.nsi : bloc « ${label} » introuvable (electron-builder a changé ?)`);
}
// UNPACK_DIR_NAME doit exister (id unique par build, défini par electron-builder quand unpackDirName n'est pas fixé).
s = s.replace(before, after).replace(runBefore, runAfter).replace(execBefore, execAfter);
fs.writeFileSync(file, s);
console.log('portable.nsi : lanceur avec cache appliqué');
