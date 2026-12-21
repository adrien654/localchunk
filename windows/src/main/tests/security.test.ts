import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import * as zlib from 'node:zlib';
import { extractZipSafe, checkEntryName } from '../core/zip';
import { resolveConfined, safeFolderName } from '../core/fsSafe';
import { checkUrl, downloadFile } from '../core/download';
import { sanitizeCommand, validatePlayerName } from '../core/validate';
import { Properties, secureDefaults } from '../core/properties';
import { neoforgeToMc, compareVersions } from '../core/versions';
import { INVOKE_CHANNELS, EVENT_CHANNELS } from '../../shared/ipc';

async function tmpDir(): Promise<string> {
  return fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-test-'));
}

/** Construit un zip « brut » (méthode store) avec des noms arbitraires, y compris malveillants. */
function rawZip(entries: { name: string; data: Buffer; mode?: number; deflate?: boolean }[]): Buffer {
  const locals: Buffer[] = [];
  const centrals: Buffer[] = [];
  let offset = 0;
  for (const e of entries) {
    const name = Buffer.from(e.name, 'utf8');
    const body = e.deflate ? zlib.deflateRawSync(e.data, { level: 9 }) : e.data;
    const crc = zlib.crc32(e.data);
    const method = e.deflate ? 8 : 0;
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0);
    lh.writeUInt16LE(20, 4);
    lh.writeUInt16LE(0x0800, 6);
    lh.writeUInt16LE(method, 8);
    lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(body.length, 18);
    lh.writeUInt32LE(e.data.length, 22);
    lh.writeUInt16LE(name.length, 26);
    locals.push(lh, name, body);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0);
    ch.writeUInt16LE(0x031e, 4); // version made by : Unix
    ch.writeUInt16LE(20, 6);
    ch.writeUInt16LE(0x0800, 8);
    ch.writeUInt16LE(method, 10);
    ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(body.length, 20);
    ch.writeUInt32LE(e.data.length, 24);
    ch.writeUInt16LE(name.length, 28);
    ch.writeUInt32LE(((e.mode ?? 0o100644) << 16) >>> 0, 38);
    ch.writeUInt32LE(offset, 42);
    centrals.push(ch, name);
    offset += lh.length + name.length + body.length;
  }
  const cd = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(cd.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

async function zipFile(entries: Parameters<typeof rawZip>[0]): Promise<string> {
  const d = await tmpDir();
  const f = path.join(d, 'a.zip');
  await fsp.writeFile(f, rawZip(entries));
  return f;
}

test('zip : une archive normale est extraite', async () => {
  const z = await zipFile([{ name: 'world/level.dat', data: Buffer.from('ok') }]);
  const dest = path.join(await tmpDir(), 'out');
  const files = await extractZipSafe(z, dest);
  assert.deepEqual(files, ['world/level.dat']);
  assert.equal(await fsp.readFile(path.join(dest, 'world', 'level.dat'), 'utf8'), 'ok');
});

for (const evil of ['../evil.txt', 'a/../../evil.txt', '/abs.txt', 'C:/Windows/evil.txt', 'a\\..\\..\\evil.txt', 'file.txt:stream', 'CON', 'aux.txt']) {
  test(`zip slip refusé : ${evil}`, async () => {
    const z = await zipFile([{ name: evil, data: Buffer.from('x') }]);
    const parent = await tmpDir();
    const dest = path.join(parent, 'out');
    await assert.rejects(extractZipSafe(z, dest));
    assert.equal(fs.existsSync(path.join(parent, 'evil.txt')), false);
  });
}

test('zip : lien symbolique refusé', async () => {
  const z = await zipFile([{ name: 'link', data: Buffer.from('/etc/passwd'), mode: 0o120777 }]);
  await assert.rejects(extractZipSafe(z, path.join(await tmpDir(), 'out')), /lien symbolique/);
});

test('zip bomb : taux de compression anormal refusé', async () => {
  const z = await zipFile([{ name: 'bomb.bin', data: Buffer.alloc(50 * 1024 * 1024), deflate: true }]);
  await assert.rejects(extractZipSafe(z, path.join(await tmpDir(), 'out')), /compression anormal/);
});

test('zip bomb : taille totale limitée', async () => {
  const z = await zipFile([{ name: 'a.bin', data: Buffer.alloc(2000) }, { name: 'b.bin', data: Buffer.alloc(2000) }]);
  await assert.rejects(extractZipSafe(z, path.join(await tmpDir(), 'out'), { maxEntries: 10, maxTotalBytes: 3000, maxRatio: 200 }), /trop volumineuse/);
});

test('zip bomb : nombre de fichiers limité', async () => {
  const z = await zipFile([{ name: 'a', data: Buffer.from('1') }, { name: 'b', data: Buffer.from('2') }, { name: 'c', data: Buffer.from('3') }]);
  await assert.rejects(extractZipSafe(z, path.join(await tmpDir(), 'out'), { maxEntries: 2, maxTotalBytes: 1e9, maxRatio: 200 }), /trop de fichiers/);
});

test('zip : doublons insensibles à la casse refusés', async () => {
  const z = await zipFile([{ name: 'A.txt', data: Buffer.from('1') }, { name: 'a.txt', data: Buffer.from('2') }]);
  await assert.rejects(extractZipSafe(z, path.join(await tmpDir(), 'out')), /double/);
});

test('zip : noms valides acceptés', () => {
  assert.deepEqual(checkEntryName('world/region/r.0.0.mca'), ['world', 'region', 'r.0.0.mca']);
});

test('explorateur : traversée de chemin refusée', async () => {
  const root = await tmpDir();
  await fsp.writeFile(path.join(root, 'server.properties'), 'x');
  assert.equal(await resolveConfined(root, 'server.properties'), path.join(await fsp.realpath(root), 'server.properties'));
  for (const bad of ['../x', '..\\x', 'a/../../x', 'C:\\Windows\\win.ini', '/etc/passwd', 'a:b', '\\\\server\\share']) {
    await assert.rejects(resolveConfined(root, bad), /Chemin/, bad);
  }
});

test('explorateur : jonction / lien symbolique refusé', async () => {
  const root = await tmpDir();
  const outside = await tmpDir();
  await fsp.writeFile(path.join(outside, 'secret.txt'), 'secret');
  await fsp.symlink(outside, path.join(root, 'lien'), 'junction');
  await assert.rejects(resolveConfined(root, 'lien/secret.txt'), /Lien symbolique/);
});

test('nom de dossier sûr', () => {
  assert.equal(safeFolderName('Mon serveur à moi !'), 'Mon-serveur-a-moi');
  assert.equal(safeFolderName('../../..'), 'serveur');
  assert.equal(safeFolderName('CON'), 'serveur');
});

test('téléchargement : HTTP et domaines non officiels refusés', () => {
  assert.throws(() => checkUrl('http://piston-data.mojang.com/x'), /HTTPS/);
  assert.throws(() => checkUrl('https://evil.example.com/x'), /pas une source officielle/);
  assert.throws(() => checkUrl('https://piston-data.mojang.com.evil.com/x'), /pas une source officielle/);
  assert.throws(() => checkUrl('https://user:pw@piston-data.mojang.com/x'), /pas une source officielle/);
  assert.equal(checkUrl('https://piston-data.mojang.com/x').hostname, 'piston-data.mojang.com');
});

test('téléchargement : empreinte fausse → fichier supprimé (réseau)', async (t) => {
  const d = await tmpDir();
  const dest = path.join(d, 'manifest.json');
  try {
    await assert.rejects(
      downloadFile({ url: 'https://piston-meta.mojang.com/mc/game/version_manifest_v2.json', dest, expected: { algo: 'sha256', value: '0'.repeat(64) } }),
      /ne correspond pas/,
    );
  } catch (e) {
    if (/joindre|fetch failed|TimeoutError|Aucune donnée|ENOTFOUND|EAI_AGAIN/.test(String(e) + String((e as { actual?: unknown }).actual) + String((e as { actual?: { cause?: unknown } }).actual?.cause))) return t.skip('pas de réseau');
    throw e;
  }
  assert.equal(fs.existsSync(dest), false);
  assert.equal((await fsp.readdir(d)).length, 0, 'aucun fichier partiel ne doit rester');
});

test('console : une seule commande, pas de retour à la ligne', () => {
  assert.equal(sanitizeCommand('/say bonjour'), 'say bonjour');
  assert.throws(() => sanitizeCommand('say a\nop Pirate'), /interdit/);
  assert.throws(() => sanitizeCommand('say a\rop Pirate'), /interdit/);
  assert.throws(() => sanitizeCommand('say a\u2028op Pirate'), /interdit/);
  assert.throws(() => sanitizeCommand('   '), /vide/);
  assert.equal(validatePlayerName('Steve_01'), 'Steve_01');
  assert.throws(() => validatePlayerName('a b'));
  assert.throws(() => validatePlayerName('Steve\nop'));
});

test('server.properties : réglages de sécurité imposés', () => {
  const p = new Properties('#x\nenable-rcon=true\nrcon.password=abc\nonline-mode=false\n');
  for (const [k, v] of Object.entries(secureDefaults(25570))) p.set(k, v);
  assert.equal(p.get('enable-rcon'), 'false');
  assert.equal(p.get('online-mode'), 'true');
  assert.equal(p.get('enable-query'), 'false');
  assert.equal(p.get('enable-command-block'), 'false');
  assert.equal(p.get('management-server-enabled'), 'false');
  assert.equal(p.get('server-ip'), '127.0.0.1');
  assert.equal(p.get('server-port'), '25570');
  assert.throws(() => p.set('motd', 'a\nenable-rcon=true'));
});

test('versions NeoForge → Minecraft', () => {
  assert.equal(neoforgeToMc('21.1.192'), '1.21.1');
  assert.equal(neoforgeToMc('21.0.167'), '1.21');
  assert.equal(neoforgeToMc('20.4.237'), '1.20.4');
  assert.equal(neoforgeToMc('26.4.0.34-beta'), '26.4');
  assert.equal(neoforgeToMc('26.1.2.122'), '26.1.2');
  assert.equal(neoforgeToMc('0.25w14craftmine.3-beta'), null);
  assert.ok(compareVersions('1.21.11', '1.21.9') > 0);
  assert.ok(compareVersions('26.1', '1.21.11') > 0);
});

test('IPC : listes blanches du preload identiques à celles du main', async () => {
  const src = await fsp.readFile(path.join(__dirname, '..', '..', '..', 'src', 'preload', 'preload.ts'), 'utf8');
  const block = (start: string) => {
    const i = src.indexOf(start);
    const j = src.indexOf(']', i);
    return [...src.slice(i, j).matchAll(/'([a-zA-Z0-9:]+)'/g)].map((m) => m[1]);
  };
  assert.deepEqual(block('const INVOKE'), [...INVOKE_CHANNELS]);
  assert.deepEqual(block('const EVENTS'), [...EVENT_CHANNELS]);
});

test('properties: canonical keys, duplicate definitions, separators and escaped keys', () => {
  const p = new Properties('sample=first\nsample:second\nsam\\u0070le third\nother=kept\n');
  assert.equal(p.get('sample'), 'third');
  p.set('sample', 'safe');
  assert.equal(new Properties(p.toString()).get('sample'), 'safe');
  assert.equal(p.toString().split('\n').filter(l => /^sample[=: ]/.test(l)).length, 1);
  assert.equal(p.get('other'), 'kept');
});
