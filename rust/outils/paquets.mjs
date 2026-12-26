// Fabrique les paquets Windows : installeur et version portable du Serveur et du Client.
// Usage : node outils/paquets.mjs            (paquets/sortie/)
//         node outils/paquets.mjs --essai    (mêmes installeurs sous un autre nom et une autre identité, pour les
//                                             essayer sans toucher au LocalChunk installé sur ce PC ; programmes
//                                             compilés avec --profile essai --features …/essai)
//         --sans-compiler : reprend les programmes déjà compilés
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const has = (o) => process.argv.includes(o);
const essai = has('--essai');
const version = /^version = "([^"]+)"/m.exec(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8'))[1];
const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, stdio: ['ignore', 'inherit', 'inherit'] });
if (!essai && version.includes('-')) console.warn(`Attention : ${version} est une préversion, la mise à jour automatique la refusera.`);

const nsisRoot = path.join(process.env.LOCALAPPDATA, 'electron-builder', 'Cache');
const find = (d, name, depth = 5) => fs.existsSync(d) && depth ? fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? find(path.join(d, e.name), name, depth - 1) ?? [] : e.name === name ? [path.join(d, e.name)] : [])) : [];
const makensis = process.env.MAKENSIS ?? find(nsisRoot, 'makensis.exe')[0];
// Greffon NSIS qui donne son identité Windows à un raccourci.
const plugins = process.env.NSIS_PLUGINS ?? find(nsisRoot, 'WinShell.dll').map(path.dirname).find((d) => d.endsWith('x86-unicode'));
if (!plugins) throw new Error('WinShell.dll introuvable (variable NSIS_PLUGINS)');
if (!makensis) throw new Error('makensis.exe introuvable (variable MAKENSIS)');

// Les textes et les licences doivent être à jour avant de compiler.
run('node', ['outils/langues.mjs']);
if (!essai && !has('--sans-compiler')) {
  run('node', ['outils/licences.mjs']);
  run('cargo', ['build', '--release', '--locked', '-p', 'lc-serveur', '-p', 'lc-client']);
}
const out = path.join(root, 'paquets', essai ? 'essai' : 'sortie');
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });

/** Identifiant de l'entrée de désinstallation, calculé comme le faisait la version 1.x : on prend sa place. */
function guid(id) {
  const h = crypto.createHash('sha1').update(Buffer.from('50e065bc313411e69bab38c9862bdaf3', 'hex')).update(id).digest().subarray(0, 16);
  h[6] = (h[6] & 15) | 0x50;
  h[8] = (h[8] & 63) | 0x80;
  return h.toString('hex').replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, '$1-$2-$3-$4-$5');
}

for (const app of ['Serveur', 'Client']) {
  const low = app.toLowerCase();
  const exe = path.join(root, 'target', essai ? 'essai' : 'release', `lc-${low}.exe`);
  const bytes = fs.readFileSync(exe);
  for (const s of ['LC_SERVEUR_TEST_ROOT', 'LC_CLIENT_TEST_ROOT', 'LC_ANNUAIRE', 'LC_DISCRET']) if (!essai && bytes.includes(s)) throw new Error(`${exe} : version d'essai (${s}), à recompiler`);
  const name = essai ? `LocalChunk Essai ${app}` : `LocalChunk ${app}`;
  const setup = path.join(out, `LocalChunk-${app}-Setup-${version}.exe`);
  const d = { PLUGINS: plugins, AUMID: `local.localchunk.${low}${essai ? '.essai' : ''}`, NAME: name, GUID: guid(`local.localchunk.${low}${essai ? '.essai' : ''}`), VERSION: version.split('-')[0], SRC: exe, OUT: setup, ICON: path.join(root, low, 'icon.ico'), LICENSE: path.join(root, 'LICENSE'), NOTICES: path.join(root, 'THIRD_PARTY_NOTICES.txt'), TEXTS: path.join(root, 'paquets', 'textes.nsh') };
  if (app === 'Client') d.SCHEME = essai ? 'localchunk-essai' : 'localchunk';
  execFileSync(makensis, ['-V2', '-WX', '-INPUTCHARSET', 'UTF8', ...Object.entries(d).map(([k, v]) => `-D${k}=${v}`), path.join(root, 'paquets', 'installeur.nsi')], { stdio: 'inherit' });
  fs.copyFileSync(exe, path.join(out, `LocalChunk-${app}-${version}-portable.exe`));
}
for (const f of fs.readdirSync(out)) console.log(`${(fs.statSync(path.join(out, f)).size / 1048576).toFixed(1).padStart(6)} Mo  ${f}`);
