/**
 * Test du circuit de mise à jour avec un faux GitHub (fetch simulé, mêmes URL et redirections que le vrai) :
 * vérification -> signature -> téléchargement -> SHA-512 -> prêt -> application (mode portable réel).
 * Usage : node dist/main/integration/update-e2e.js <dossier-jetable> <exe-portable-de-remplacement>
 */
import * as fs from 'node:fs';
import * as path from 'node:path';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { Updater } from '../update/updater';

const [root, newExe] = process.argv.slice(2) as [string, string];
fs.rmSync(root, { recursive: true, force: true });
fs.mkdirSync(root, { recursive: true });
const { publicKey, privateKey } = generateKeyPairSync('ed25519');
const pub = publicKey.export({ type: 'spki', format: 'pem' }).toString();

function release(version: string, tamper: 'none' | 'sig' | 'file') {
  const bytes = fs.readFileSync(newExe);
  const name = `LocalChunk-Client-${version}-portable.exe`;
  const manifest = JSON.stringify({ product: 'localchunk', version, date: new Date().toISOString(), notes: 'test', files: { 'client-portable': { name, sha512: createHash('sha512').update(bytes).digest('hex'), size: bytes.length } } });
  const sig = sign(null, Buffer.from(tamper === 'sig' ? manifest.replace('test', 'TEST') : manifest), privateKey).toString('base64');
  const served = tamper === 'file' ? Buffer.concat([bytes.subarray(0, bytes.length - 1), Buffer.from([bytes[bytes.length - 1]! ^ 1])]) : bytes;
  const files: Record<string, Buffer> = { 'localchunk-update.json': Buffer.from(manifest), 'localchunk-update.json.sig': Buffer.from(sig), [name]: served };
  globalThis.fetch = (async (input: string | URL) => {
    const u = new URL(String(input));
    if (u.hostname === 'api.github.com') {
      return new Response(JSON.stringify({ tag_name: `v${version}`, draft: false, prerelease: false, assets: Object.keys(files).map((n) => ({ name: n, size: files[n]!.length, browser_download_url: `https://github.com/t/r/releases/download/v${version}/${n}` })) }), { status: 200 });
    }
    if (u.hostname === 'github.com') return new Response(null, { status: 302, headers: { location: `https://release-assets.githubusercontent.com/x/${path.basename(u.pathname)}` } });
    if (u.hostname === 'release-assets.githubusercontent.com') {
      const f = files[path.basename(u.pathname)];
      return f ? new Response(f, { status: 200, headers: { 'content-length': String(f.length) } }) : new Response('', { status: 404 });
    }
    return new Response('', { status: 404 });
  }) as typeof fetch;
}

async function run(label: string, version: string, tamper: 'none' | 'sig' | 'file', exe: string) {
  release(version, tamper);
  const u = new Updater({ app: 'client', current: '1.0.0', dataDir: path.join(root, 'data'), log: () => undefined, portableExe: exe, repo: 't/r', publicKey: pub });
  const v = await u.check(true);
  console.log(`${label} : statut=${v.status} dispo=${v.available}`);
  return u;
}

async function main() {
  const exe = path.join(root, 'LocalChunk Client.exe');
  fs.writeFileSync(exe, 'ANCIENNE VERSION');
  await run('signature falsifiée', '1.0.1', 'sig', exe);
  await run('fichier modifié en route', '1.0.1', 'file', exe);
  await run('version plus ancienne', '0.9.0', 'none', exe);
  await run('même version', '1.0.0', 'none', exe);
  const ok = await run('mise à jour valide', '1.0.1', 'none', exe);
  if (ok.isReady()) {
    await ok.apply();
    await new Promise((r) => setTimeout(r, 3000));
    const replaced = createHash('sha256').update(fs.readFileSync(exe)).digest('hex') === createHash('sha256').update(fs.readFileSync(newExe)).digest('hex');
    console.log(`application portable : exe remplacé=${replaced}, ancien gardé en .old=${fs.existsSync(`${exe}.old`)}`);
  }
}
main().then(() => setTimeout(() => process.exit(0), 500), (e) => {
  console.error('ÉCHEC', e);
  process.exit(1);
});
