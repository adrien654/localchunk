// Lanceur portable plus rapide : adapte le modèle NSIS « portable.nsi » d'electron-builder avant la construction.
//
// Modèle d'origine : à CHAQUE lancement, l'app (~320 Mo) est décompressée dans %TEMP% (≈ 8 s, quel que soit
// le disque : c'est la décompression qui coûte), puis effacée à la fermeture. Le lanceur garde aussi son .exe
// ouvert tant que l'app tourne, ce qui empêche de le remplacer lors d'une mise à jour.
//
// Modèle adapté :
//  - décompression UNE fois par version dans %LOCALAPPDATA%\LocalChunk-portable\<app>\<id de build> ;
//    un fichier témoin « .lc-unpacked » n'est écrit qu'à la fin (une copie interrompue est refaite) ;
//  - lancements suivants : l'app démarre directement depuis ce dossier ;
//  - le lanceur se ferme dès que l'app est lancée (il ne verrouille plus le .exe).
// Les anciennes versions sont supprimées par l'app (cleanOldPortableCaches dans update/updater.ts).
//
// Idempotent : sans effet si le modèle est déjà adapté. Échoue si le modèle d'origine a changé.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const file = path.join(path.dirname(require.resolve('app-builder-lib/package.json')), 'templates', 'nsis', 'portable.nsi');
let s = fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n');
const MARK = '; LocalChunk: lanceur portable avec cache';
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

  \${IfNot} \${FileExists} "$INSTDIR\\.lc-unpacked"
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
