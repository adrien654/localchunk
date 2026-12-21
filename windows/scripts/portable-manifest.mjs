// Appelé par makensis pendant la fabrication du portable (voir patch-portable-template.mjs) :
// liste l'empreinte SHA-256 de chaque fichier de l'archive de l'app. La liste est embarquée dans le lanceur,
// qui s'en sert pour vérifier l'app déjà décompressée avant de la relancer.
// Usage : node portable-manifest.mjs <archive .7z> <fichier liste à écrire>
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';

const [archive, out] = process.argv.slice(2);
const { getPath7za } = createRequire(import.meta.url)('app-builder-lib/out/toolsets/7zip');
const exe = await getPath7za();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'lc-manifest-'));
try {
  execFileSync(exe, ['x', '-y', `-o${tmp}`, archive], { stdio: 'ignore' });
  const lines = fs.readdirSync(tmp, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => path.join(e.parentPath, e.name))
    .sort()
    .map((f) => `${createHash('sha256').update(fs.readFileSync(f)).digest('hex')} ${path.relative(tmp, f)}`);
  if (lines.length < 10) throw new Error('archive de l\'app inattendue');
  fs.writeFileSync(out, lines.join('\r\n') + '\r\n');
  console.log(`liste du portable : ${lines.length} fichiers`);
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
