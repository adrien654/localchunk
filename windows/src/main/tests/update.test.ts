import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import { generateKeyPairSync, sign, createHash } from 'node:crypto';
import { newer, verifyManifest } from '../update/updater';
import { UPDATE_PUBLIC_KEY } from '../../shared/project';

const { publicKey, privateKey } = generateKeyPairSync('ed25519');
const pub = publicKey.export({ type: 'spki', format: 'pem' }).toString();
const file = { name: 'LocalChunk-Client-Setup-1.0.1.exe', sha512: createHash('sha512').update('x').digest('hex'), size: 10 };
const manifest = (o: object = {}) => JSON.stringify({ product: 'localchunk', version: '1.0.1', date: '2026-12-18', files: { 'client-setup': file }, ...o });
const sig = (t: string, k = privateKey) => sign(null, Buffer.from(t), k).toString('base64');

test('Mises à jour : manifeste signé accepté', () => {
  const t = manifest();
  assert.equal(verifyManifest(t, sig(t), pub).version, '1.0.1');
});

test('Mises à jour : signature absente, fausse ou d\'une autre clé refusée', () => {
  const t = manifest();
  const other = generateKeyPairSync('ed25519').privateKey;
  assert.throws(() => verifyManifest(t, '', pub));
  assert.throws(() => verifyManifest(t, sig(t, other), pub));
  assert.throws(() => verifyManifest(manifest({ version: '9.9.9' }), sig(t), pub), 'contenu modifié après signature');
  // La vraie clé publique du projet ne valide pas une signature de test.
  assert.throws(() => verifyManifest(t, sig(t), UPDATE_PUBLIC_KEY));
});

test('Mises à jour : contenu signé mais dangereux refusé', () => {
  for (const bad of [
    manifest({ product: 'autre' }),
    manifest({ version: '1.0.1-evil' }),
    manifest({ files: { 'client-setup': { ...file, name: '..\\..\\evil.exe' } } }),
    manifest({ files: { 'client-setup': { ...file, name: 'x.bat' } } }),
    manifest({ files: { 'client-setup': { ...file, sha512: 'abc' } } }),
    manifest({ files: { 'client-setup': { ...file, size: -1 } } }),
  ]) assert.throws(() => verifyManifest(bad, sig(bad), pub), bad);
});

test('Mises à jour : uniquement vers une version plus récente', () => {
  assert.ok(newer('1.0.1', '1.0.0'));
  assert.ok(newer('3.10.0', '3.9.9'));
  assert.ok(!newer('1.0.0', '1.0.0'));
  assert.ok(!newer('0.9.9', '1.0.0'), 'pas de retour en arrière');
});


test('update: altered file is rejected at apply time', async () => {
  const fs = await import('node:fs/promises');
  const os = await import('node:os');
  const path = await import('node:path');
  const crypto = await import('node:crypto');
  const { assertUpdateFile } = await import('../update/updater');
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'lc-update-test-'));
  try {
    const file = path.join(root, 'update.bin');
    const content = Buffer.from('trusted content');
    const expected = { size: content.length, sha512: crypto.createHash('sha512').update(content).digest('hex') };
    await fs.writeFile(file, content);
    await assertUpdateFile(file, expected);
    await fs.writeFile(file, Buffer.alloc(content.length, 1));
    await assert.rejects(assertUpdateFile(file, expected));
  } finally { await fs.rm(root, { recursive: true, force: true }); }
});
