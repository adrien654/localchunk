import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import type { ServerConfig } from '../../shared/types';
import { ServerManager } from '../core/manager';
import { rmrf } from '../core/fsSafe';
import { contentSnapshot, diffSnapshot, readOps } from '../core/integrity';

const ID = '0b1c2d3e-0000-4000-8000-0000000000cc';

async function setup() {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-sec-'));
  const dir = path.join(root, 'serveurs', 'srv');
  await fsp.mkdir(path.join(dir, 'plugins'), { recursive: true });
  await fsp.writeFile(path.join(dir, 'server.jar'), 'jar-officiel');
  await fsp.writeFile(path.join(dir, 'plugins', 'a.jar'), 'plugin-a');
  await fsp.writeFile(path.join(dir, 'ops.json'), '[]');
  await fsp.writeFile(path.join(dir, 'server.properties'), 'motd=x\n');
  const cfg: ServerConfig = { id: ID, name: 'S', type: 'paper', mcVersion: '1.21.11', loaderVersion: '1', javaMajor: 21, ramMb: 1024, port: 25597, dir, eulaAcceptedAt: 'x', createdAt: 'x', launch: { kind: 'jar', jar: 'server.jar' }, network: 'localhost', firewall: null };
  await fsp.mkdir(path.join(root, 'data'), { recursive: true });
  await fsp.writeFile(path.join(root, 'data', 'servers.json'), JSON.stringify([cfg]));
  const m = new ServerManager({ dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') }, { trash: rmrf, log: () => undefined });
  await m.load();
  // Références de départ (comme après une installation ou un déploiement).
  await (m as unknown as { refreshReferences(c: ServerConfig): Promise<void> }).refreshReferences(m.get(ID));
  return { m, dir };
}
const check = (m: ServerManager) => (m as unknown as { integrityChecks(c: ServerConfig, l: ServerConfig['launch']): Promise<void> }).integrityChecks(m.get(ID), m.get(ID).launch);

test('empreintes des mods/plugins : ajout et modification détectés', async () => {
  const { dir } = await setup();
  const before = await contentSnapshot(dir);
  await fsp.writeFile(path.join(dir, 'plugins', 'a.jar'), 'plugin-a-PIEGE');
  await fsp.writeFile(path.join(dir, 'plugins', 'b.jar'), 'nouveau');
  const d = diffSnapshot(before, await contentSnapshot(dir));
  assert.deepEqual(d.changed, ['plugins/a.jar']);
  assert.deepEqual(d.added, ['plugins/b.jar']);
});

test('jar du serveur modifié : démarrage bloqué + alerte ; acceptable si c\'est l\'utilisateur', async () => {
  const { m, dir } = await setup();
  await check(m); // tout est conforme
  await fsp.writeFile(path.join(dir, 'server.jar'), 'jar-trafique');
  await assert.rejects(check(m), /modifié depuis son installation/);
  const alert = m.get(ID).securityAlerts!.find((a) => a.kind === 'tampered')!;
  assert.ok(alert);
  await m.resolveSecurityAlert(ID, alert.id, 'trust');
  await check(m); // nouvelle référence acceptée
});

test('plugin modifié en dehors de l\'app : bloqué ; plugin ajouté : bloqué avant acceptation', async () => {
  const { m, dir } = await setup();
  await fsp.writeFile(path.join(dir, 'plugins', 'b.jar'), 'ajout manuel');
  await assert.rejects(check(m), /ajoutés sans vérification/);
  const alert = m.get(ID).securityAlerts!.find((a) => a.kind === 'content-changed' && a.detail.includes('plugins/b.jar'))!;
  assert.ok(alert);
  await m.resolveSecurityAlert(ID, alert.id, 'trust');
  await check(m);
  await fsp.writeFile(path.join(dir, 'plugins', 'a.jar'), 'modifie');
  await assert.rejects(check(m), /modifiés en dehors/);
});

test('nouvel opérateur inconnu : alerte ; « annuler » le retire de ops.json', async () => {
  const { m, dir } = await setup();
  await check(m);
  await fsp.writeFile(path.join(dir, 'ops.json'), JSON.stringify([{ uuid: 'u', name: 'Pirate', level: 4 }]));
  await check(m);
  const alert = m.get(ID).securityAlerts!.find((a) => a.kind === 'new-op')!;
  assert.match(alert.message, /pirate/);
  await m.resolveSecurityAlert(ID, alert.id, 'revert');
  assert.deepEqual(await readOps(dir), []);
  assert.equal(m.get(ID).securityAlerts!.length, 0);
});

test('signaux de prudence avant installation', async () => {
  const { riskSignals } = await import('../core/manager');
  assert.equal(riskSignals({ title: 'Populaire', downloads: 2_000_000, updated: new Date().toISOString(), versionType: 'release' }).length, 0);
  const r = riskSignals({ title: 'Obscur', downloads: 120, updated: '2022-01-01T00:00:00Z', versionType: 'alpha' });
  assert.equal(r.length, 3);
});

test('ports ouverts par un processus : détectés', { skip: process.platform !== 'win32' }, async () => {
  const net = await import('node:net');
  const { listeningPorts } = await import('../core/integrity');
  const srv = net.createServer().listen(0, '0.0.0.0');
  await new Promise((r) => srv.once('listening', r));
  const port = (srv.address() as { port: number }).port;
  const ports = await listeningPorts(process.pid);
  srv.close();
  assert.ok(ports.some((p) => p.proto === 'TCP' && p.port === port), `port ${port} attendu dans ${JSON.stringify(ports)}`);
});
