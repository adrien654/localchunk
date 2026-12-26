// Réunit les 8 paquets, écrit localchunk-update.json (SHA-512, tailles), le signe et calcule les empreintes du site.
// Usage : node outils/signer.mjs --notes "texte court" [--sans-signer]      Résultat : paquets/publier/
// Clé Ed25519 : variable LOCALCHUNK_SIGNING_KEY. Jamais dans ce dossier.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const v = /^version = "([^"]+)"/m.exec(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8'))[1];
if (!/^\d+\.\d+\.\d+$/.test(v)) throw new Error(`${v} : seule une version stable est acceptée par la mise à jour automatique`);
const arg = (n) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : undefined; };
const win = path.join(root, 'paquets/sortie');
const lin = path.join(root, 'paquets/sortie-linux');
const FILES = {
  'serveur-setup': [win, `LocalChunk-Serveur-Setup-${v}.exe`],
  'serveur-portable': [win, `LocalChunk-Serveur-${v}-portable.exe`],
  'client-setup': [win, `LocalChunk-Client-Setup-${v}.exe`],
  'client-portable': [win, `LocalChunk-Client-${v}-portable.exe`],
  'serveur-appimage': [lin, `LocalChunk-Serveur-${v}-x86_64.AppImage`],
  'client-appimage': [lin, `LocalChunk-Client-${v}-x86_64.AppImage`],
  'serveur-deb': [lin, `localchunk-serveur_${v}_amd64.deb`],
  'client-deb': [lin, `localchunk-client_${v}_amd64.deb`],
};
const out = path.join(root, 'paquets/publier');
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const manifest = { product: 'localchunk', version: v, date: new Date().toISOString(), notes: (arg('--notes') ?? '').slice(0, 2000), files: {} };
const sums = [];
for (const [k, [dir, name]] of Object.entries(FILES)) {
  const buf = fs.readFileSync(path.join(dir, name));
  fs.writeFileSync(path.join(out, name), buf);
  manifest.files[k] = { name, sha512: crypto.createHash('sha512').update(buf).digest('hex'), size: buf.length };
  sums.push(`${crypto.createHash('sha256').update(buf).digest('hex')}  ${name}`);
}
fs.writeFileSync(path.join(root, 'paquets', `checksums-${v}.txt`), sums.join('\n') + '\n');
if (!process.argv.includes('--sans-signer')) {
  const text = JSON.stringify(manifest, null, 2);
  const sig = crypto.sign(null, Buffer.from(text), crypto.createPrivateKey(fs.readFileSync(process.env.LOCALCHUNK_SIGNING_KEY))).toString('base64');
  // La signature doit être acceptée par la clé publique intégrée aux applications.
  const pub = /const KEY: &str = "([^"]+)"/.exec(fs.readFileSync(path.join(root, 'coeur/src/update.rs'), 'utf8'))[1];
  const key = crypto.createPublicKey({ key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), Buffer.from(pub, 'base64')]), format: 'der', type: 'spki' });
  if (!crypto.verify(null, Buffer.from(text), key, Buffer.from(sig, 'base64'))) throw new Error('La clé privée ne correspond pas à la clé publique des applications');
  fs.writeFileSync(path.join(out, 'localchunk-update.json'), text);
  fs.writeFileSync(path.join(out, 'localchunk-update.json.sig'), sig);
}
console.log(`${out}\n${sums.join('\n')}`);
