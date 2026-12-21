import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import type { ServerConfig } from '../../shared/types';
import { BackupStore, isExcluded, MANIFEST_PATH } from '../core/backups';
import { readZipEntryText } from '../core/zip';

async function setup() {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-bk-'));
  const dir = path.join(root, 'serveurs', 'test-srv');
  await fsp.mkdir(path.join(dir, 'world', 'region'), { recursive: true });
  await fsp.mkdir(path.join(dir, 'world_nether'), { recursive: true });
  await fsp.mkdir(path.join(dir, 'logs'), { recursive: true });
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'niveau-original');
  await fsp.writeFile(path.join(dir, 'world', 'region', 'r.0.0.mca'), Buffer.alloc(100_000, 7));
  await fsp.writeFile(path.join(dir, 'world_nether', 'level.dat'), 'nether');
  await fsp.writeFile(path.join(dir, 'world', 'session.lock'), 'lock');
  await fsp.writeFile(path.join(dir, 'logs', 'latest.log'), 'log');
  await fsp.writeFile(path.join(dir, 'playit.toml'), 'secret_key = "NE-DOIT-PAS-ETRE-SAUVEGARDE"');
  await fsp.writeFile(path.join(dir, 'server.properties'), 'motd=original\n');
  const cfg: ServerConfig = {
    id: '0b1c2d3e-0000-4000-8000-000000000001',
    name: 'Test',
    type: 'paper',
    mcVersion: '1.21.11',
    loaderVersion: '133',
    javaMajor: 21,
    ramMb: 2048,
    port: 25565,
    dir,
    eulaAcceptedAt: 'x',
    createdAt: 'x',
    launch: { kind: 'jar', jar: 'server.jar' },
    network: 'localhost',
    firewall: null,
  };
  const store = new BackupStore(path.join(root, 'backups'), path.join(root, 'serveurs', '.travail'));
  return { root, dir, cfg, store };
}

test('exclusions : logs, session.lock et secrets ne sont jamais sauvegardés', () => {
  assert.ok(isExcluded('logs', true));
  assert.ok(isExcluded('world/session.lock', false));
  assert.ok(isExcluded('playit.toml', false));
  assert.ok(!isExcluded('world/level.dat', false));
});

test('backup → modification → restauration : l\'état d\'origine revient exactement', async () => {
  const { dir, cfg, store } = await setup();
  const meta = await store.create(cfg, { kind: 'manual', label: 'Test', proc: null });
  assert.equal(meta.fileCount, 4); // level.dat x2, r.0.0.mca, server.properties
  assert.equal((await store.verify(meta)).ok, true);

  // On « casse » le serveur : modification, suppression, ajout.
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'niveau-modifie');
  await fsp.rm(path.join(dir, 'world_nether'), { recursive: true });
  await fsp.writeFile(path.join(dir, 'griefer.txt'), 'x');

  const restoredCfg = await store.restore(meta, dir);
  assert.equal(restoredCfg.mcVersion, '1.21.11');
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'niveau-original');
  assert.equal(await fsp.readFile(path.join(dir, 'world_nether', 'level.dat'), 'utf8'), 'nether');
  assert.deepEqual(await fsp.readFile(path.join(dir, 'world', 'region', 'r.0.0.mca')), Buffer.alloc(100_000, 7));
  await assert.rejects(fsp.access(path.join(dir, 'griefer.txt')));
  // Le secret n'a jamais été mis dans le backup.
  await assert.rejects(fsp.access(path.join(dir, 'playit.toml')));
  // Aucun dossier de travail ne traîne.
  const parent = await fsp.readdir(path.dirname(dir));
  assert.deepEqual(parent.filter((x) => x.includes('avant-restauration')), []);
});

test('backup altéré : vérification en échec et restauration refusée sans toucher au serveur', async () => {
  const { dir, cfg, store, root } = await setup();
  const meta = await store.create(cfg, { kind: 'manual', label: 'Test', proc: null });
  const zip = path.join(root, 'backups', cfg.id, meta.file);
  const buf = await fsp.readFile(zip);
  buf[200] = buf[200]! ^ 0xff; // un octet modifié
  await fsp.writeFile(zip, buf);
  const v = await store.verify(meta);
  assert.equal(v.ok, false);
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'etat-actuel');
  await assert.rejects(store.restore(meta, dir), /abîmée|modifiée/);
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'etat-actuel');
});

test('backup épinglé : suppression refusée', async () => {
  const { cfg, store } = await setup();
  const meta = await store.create(cfg, { kind: 'manual', label: 'Test', proc: null });
  meta.pinned = true;
  await store.update(meta);
  await assert.rejects(store.remove(meta), /épinglé/);
  meta.pinned = false;
  await store.remove(meta);
  assert.equal((await store.list(cfg.id)).length, 0);
});

test('backup d\'un autre serveur refusé à la restauration', async () => {
  const { cfg, store, dir } = await setup();
  const meta = await store.create(cfg, { kind: 'manual', label: 'Test', proc: null });
  const forged = { ...meta, serverId: '0b1c2d3e-0000-4000-8000-000000000002' };
  await assert.rejects(store.restore(forged, dir));
});

test('backup: credentials never reach the manifest', async () => {
  const { cfg, store, root } = await setup();
  try {
    cfg.discord = { url: 'AUDIT_FAKE_TOKEN', players: true, status: true };
    const meta = await store.create(cfg, { kind: 'manual', label: 'Test', proc: null });
    const text = await readZipEntryText(path.join(root, 'backups', cfg.id, meta.file), MANIFEST_PATH);
    assert.ok(text && !text.includes('AUDIT_FAKE_TOKEN'));
    assert.equal(JSON.parse(text!).config.discord, undefined);
  } finally { await fsp.rm(root, { recursive: true, force: true }); }
});
