// Prépare une publication : après `npm run dist`, copie les 4 exécutables dans release/upload,
// écrit localchunk-update.json (SHA-512 + tailles) et sa signature Ed25519.
// Usage : node scripts/release.mjs [--notes "texte"]   (clé : variable LOCALCHUNK_SIGNING_KEY,
// sinon « ../_SECRET cle de signature/update-signing-key.pem »).
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';

const pkg = JSON.parse(fs.readFileSync('package.json', 'utf8'));
const v = pkg.version;
const keyFile = process.env.LOCALCHUNK_SIGNING_KEY || path.join('..', '_SECRET cle de signature', 'update-signing-key.pem');
if (!fs.existsSync(keyFile)) {
  console.error(`Clé de signature introuvable : ${keyFile}`);
  process.exit(1);
}
const notesIdx = process.argv.indexOf('--notes');
const notes = notesIdx > 0 ? String(process.argv[notesIdx + 1] ?? '').slice(0, 2000) : '';

const files = {
  'serveur-setup': `release/serveur/LocalChunk-Serveur-Setup-${v}.exe`,
  'serveur-portable': `release/serveur/LocalChunk-Serveur-${v}-portable.exe`,
  'client-setup': `release/client/LocalChunk-Client-Setup-${v}.exe`,
  'client-portable': `release/client/LocalChunk-Client-${v}-portable.exe`,
  // Linux (compilé sous Linux/WSL avec « npm run dist:linux », puis copié ici si besoin).
  'serveur-appimage': `release/serveur/LocalChunk-Serveur-${v}-x86_64.AppImage`,
  'client-appimage': `release/client/LocalChunk-Client-${v}-x86_64.AppImage`,
  'serveur-deb': `release/serveur/localchunk-serveur_${v}_amd64.deb`,
  'client-deb': `release/client/localchunk-client_${v}_amd64.deb`,
};
const out = 'release/upload';
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const manifest = { product: 'localchunk', version: v, date: new Date().toISOString(), notes, files: {} };
for (const [k, f] of Object.entries(files)) {
  if (!fs.existsSync(f)) {
    console.warn(`(absent, ignoré) ${f}`);
    continue;
  }
  const buf = fs.readFileSync(f);
  const name = path.basename(f);
  fs.copyFileSync(f, path.join(out, name));
  manifest.files[k] = { name, sha512: crypto.createHash('sha512').update(buf).digest('hex'), size: buf.length };
}
if (Object.keys(manifest.files).length === 0) {
  console.error('Aucun fichier à publier : lance « npm run dist » (Windows) et/ou « npm run dist:linux » (Linux).');
  process.exit(1);
}
const text = JSON.stringify(manifest, null, 2);
const key = crypto.createPrivateKey(fs.readFileSync(keyFile));
const sig = crypto.sign(null, Buffer.from(text, 'utf8'), key).toString('base64');
fs.writeFileSync(path.join(out, 'localchunk-update.json'), text);
fs.writeFileSync(path.join(out, 'localchunk-update.json.sig'), sig);
// Contrôle : la signature doit être acceptée par la clé publique intégrée à l'app.
const src = fs.readFileSync('src/shared/project.ts', 'utf8');
const pub = /`(-----BEGIN PUBLIC KEY-----[\s\S]+?-----END PUBLIC KEY-----)`/.exec(src)[1];
if (!crypto.verify(null, Buffer.from(text, 'utf8'), pub, Buffer.from(sig, 'base64'))) {
  console.error('La clé privée ne correspond pas à la clé publique de src/shared/project.ts');
  process.exit(1);
}
console.log(`Prêt : ${out}/ (${Object.keys(manifest.files).length + 2} fichiers). Crée une release GitHub « v${v} » (ni brouillon ni pré-version) et dépose-les tous.`);
