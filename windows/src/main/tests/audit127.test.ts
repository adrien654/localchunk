import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import type { ServerConfig } from '../../shared/types';
import { ServerManager } from '../core/manager';
import { PlayitService } from '../core/playit';
import { rmrf } from '../core/fsSafe';
import { isJavaPidAlive } from '../core/system';

// Failles de l'audit du 21/12/2026 (M1 à M5) : chacune ne doit plus jamais revenir.
const ID = '0b1c2d3e-0000-4000-8000-0000000000d1';
const ID2 = '0b1c2d3e-0000-4000-8000-0000000000d2';

type Internals = {
  refreshReferences(c: ServerConfig): Promise<void>;
  integrityChecks(c: ServerConfig, l: ServerConfig['launch']): Promise<void>;
  startedOnLan: Map<string, boolean>;
};
const inner = (m: ServerManager) => m as unknown as Internals;
const check = (m: ServerManager) => inner(m).integrityChecks(m.get(ID), m.get(ID).launch);
const alertFor = (m: ServerManager, file: string) => m.get(ID).securityAlerts!.find((a) => a.detail.includes(file))!;

async function setup(extra: Partial<ServerConfig> = {}, files: Record<string, string> = {}, second?: Partial<ServerConfig>) {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-127-'));
  const mk = async (id: string, x: Partial<ServerConfig>): Promise<ServerConfig> => {
    const dir = path.join(root, 'serveurs', id);
    for (const [f, c] of Object.entries({ 'server.jar': 'jar', 'plugins/a.jar': 'plugin-a', 'ops.json': '[]', 'server.properties': 'motd=x\nwhite-list=true\nenforce-whitelist=true\n', ...files })) {
      await fsp.mkdir(path.dirname(path.join(dir, f)), { recursive: true });
      await fsp.writeFile(path.join(dir, f), c);
    }
    return { id, name: 'S', type: 'paper', mcVersion: '1.21.11', loaderVersion: '1', javaMajor: 21, ramMb: 1024, port: 25597, dir, eulaAcceptedAt: 'x', createdAt: 'x', launch: { kind: 'jar', jar: 'server.jar' }, network: 'localhost', firewall: null, ...x };
  };
  await fsp.mkdir(path.join(root, 'data'), { recursive: true });
  const list = [await mk(ID, extra), ...(second ? [await mk(ID2, second)] : [])];
  await fsp.writeFile(path.join(root, 'data', 'servers.json'), JSON.stringify(list));
  const m = new ServerManager({ dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') }, { trash: rmrf, log: () => undefined });
  await m.load();
  await inner(m).refreshReferences(m.get(ID));
  const dir = m.get(ID).dir;
  return { m, dir, root, write: (f: string, c: string) => fsp.mkdir(path.dirname(path.join(dir, f)), { recursive: true }).then(() => fsp.writeFile(path.join(dir, f), c)) };
}

const FABRIC: Partial<ServerConfig> = { type: 'fabric', launch: { kind: 'argsfile', argsFile: 'localchunk-fabric-args.txt' } };
const FABRIC_FILES = { 'libraries/a/a.jar': 'lib-a', 'libraries/b/b.jar': 'lib-b', 'localchunk-fabric-args.txt': '-Dfabric.gameJarPath=server.jar\n-cp\nlibraries/a/a.jar;libraries/b/b.jar\nnet.x.Main\n' };

test('M1 : changer un réglage ne valide pas les fichiers altérés', async () => {
  const { m, write } = await setup();
  await check(m);
  await write('plugins/a.jar', 'PIEGE');
  await write('plugins/b.jar', 'PIEGE-2');
  await write('server.jar', 'PIEGE-3');
  await write('ops.json', JSON.stringify([{ name: 'Pirate' }]));
  await m.setProps(ID, { motd: 'bonjour' });
  await assert.rejects(check(m), /fichier principal/);
  for (const f of ['server.jar', 'plugins/a.jar', 'plugins/b.jar']) assert.ok(alertFor(m, f), f);
  assert.deepEqual(m.get(ID).knownOps, [], 'opérateur ajouté en dehors de l\'app : toujours inconnu');
});

test('M1 : un déploiement accepte ce qu\'il change, pas le reste', async () => {
  const { m, dir, write } = await setup();
  await write('plugins/a.jar', 'PIEGE');
  await m.deploy(ID, 'mod-add', 'ajout', 'full', async () => { await write('plugins/neuf.jar', 'officiel'); return []; });
  await assert.rejects(check(m), /modifiés en dehors/);
  assert.deepEqual(alertFor(m, 'plugins/a.jar').detail, ['plugins/a.jar']);
  // Le fichier altéré est remplacé par l'app (mise à jour) : tout redevient normal.
  await m.deploy(ID, 'mod-update', 'maj', 'full', async () => { await fsp.writeFile(path.join(dir, 'plugins', 'a.jar'), 'plugin-a-v2'); return []; });
  await check(m);
});

test('M1 : désactiver puis réactiver un plugin altéré ne le valide pas', async () => {
  const { m, write } = await setup();
  await m.contentToggle(ID, 'a.jar', false);
  await m.contentToggle(ID, 'a.jar.disabled', true);
  await check(m); // plugin sain : aucun faux positif
  await write('plugins/a.jar', 'PIEGE');
  await m.contentToggle(ID, 'a.jar', false);
  await check(m);
  await m.contentToggle(ID, 'a.jar.disabled', true);
  await assert.rejects(check(m), /modifiés en dehors/);
});

test('M1 : accepter une alerte ne vaut que pour ses fichiers, dans l\'état signalé', async () => {
  const { m, write } = await setup(FABRIC, FABRIC_FILES);
  await write('server.jar', 'PIEGE');
  await write('libraries/a/a.jar', 'PIEGE');
  await assert.rejects(check(m), /fichier principal/);
  await m.resolveSecurityAlert(ID, alertFor(m, 'server.jar').id, 'trust');
  await assert.rejects(check(m), /bibliothèques/);
  await write('libraries/a/a.jar', 'ENCORE-CHANGE');
  await m.resolveSecurityAlert(ID, alertFor(m, 'libraries/a/a.jar').id, 'trust');
  await assert.rejects(check(m), /bibliothèques/, 'fichier changé après l\'alerte : pas accepté');
  await m.resolveSecurityAlert(ID, alertFor(m, 'libraries/a/a.jar').id, 'trust');
  await check(m);
});

test('M1 : un .jar changé pendant une modification de réglage (serveur allumé) n\'est pas accepté', async () => {
  const { m, write } = await setup();
  m.isRunning = () => true;
  await m.deploy(ID, 'config', 'réglage', 'configs', async () => {
    await write('server.jar', 'PIEGE');
    await write('plugins/a.jar', 'PIEGE');
    return [];
  }, { allowRunning: true });
  await assert.rejects(check(m), /fichier principal/);
  assert.ok(alertFor(m, 'plugins/a.jar'));
});

test('M1 : accepter une alerte sur une copie ne change pas le serveur d\'origine', async () => {
  const { m, write } = await setup();
  const copy = await m.duplicate(ID, 'Copie');
  const c = m.get(copy.id);
  await fsp.writeFile(path.join(c.dir, 'plugins', 'a.jar'), 'CHANGE');
  await assert.rejects(inner(m).integrityChecks(c, c.launch), /modifiés en dehors/);
  await m.resolveSecurityAlert(copy.id, c.securityAlerts![0]!.id, 'trust');
  await inner(m).integrityChecks(c, c.launch);
  await write('plugins/a.jar', 'CHANGE');
  await assert.rejects(check(m), /modifiés en dehors/);
});

test('alerte de plus de 30 fichiers : le reste est annoncé, et tout est accepté ensemble', async () => {
  const { m, write } = await setup();
  for (let i = 0; i < 35; i++) await write(`mods/m${i}.jar`, `m${i}`);
  await assert.rejects(check(m), /ajoutés sans vérification/);
  const a = m.get(ID).securityAlerts![0]!;
  assert.equal(a.detail.at(-1), '… +5');
  await m.resolveSecurityAlert(ID, a.id, 'trust');
  await check(m);
});

test('M2 : Fabric, server.jar altéré bloqué', async () => {
  const { m, write } = await setup(FABRIC, FABRIC_FILES);
  await check(m);
  await write('server.jar', 'PIEGE');
  await assert.rejects(check(m), /fichier principal/);
});

test('M2 : serveur Fabric de la 1.2.6, références converties sans faux positif', async () => {
  const { m, write } = await setup(FABRIC, FABRIC_FILES);
  const sha = (s: string) => createHash('sha256').update(s).digest('hex');
  const old = sha(`libraries/a/a.jar=${sha('lib-a')}\nlibraries/b/b.jar=${sha('lib-b')}\n`);
  const cfg = m.get(ID);
  Object.assign(cfg, { launchDeps: undefined, libsSha256: old });
  await check(m);
  Object.assign(cfg, { launchDeps: undefined, libsSha256: old });
  await write('libraries/b/b.jar', 'PIEGE');
  await m.setProps(ID, { motd: 'bonjour' });
  await assert.rejects(check(m), /bibliothèques/);
});

test('M2 : plugins/update contrôlé, y compris renommé dans bukkit.yml', async () => {
  const { m, dir, write } = await setup();
  await write('plugins/update/a.jar', 'NOUVEAU');
  await assert.rejects(check(m), /ajoutés sans vérification/);
  await m.resolveSecurityAlert(ID, alertFor(m, 'plugins/update/a.jar').id, 'trust');
  await check(m);
  // Paper installe le fichier accepté au démarrage : pas de seconde alerte.
  await fsp.rename(path.join(dir, 'plugins', 'update', 'a.jar'), path.join(dir, 'plugins', 'a.jar'));
  await check(m);
  await write('bukkit.yml', 'settings:\n  update-folder: cache\n');
  await write('plugins/cache/a.jar', 'PIEGE');
  await assert.rejects(check(m), /ajoutés sans vérification/);
});

test('hybride : désactivation, le lancement d\'origine reste contrôlé', async () => {
  const { m, write } = await setup(FABRIC, { ...FABRIC_FILES, 'arclight-server.jar': 'hybride' });
  const cfg = m.get(ID);
  cfg.hybrid = { kind: 'arclight', version: '1', sha256: 'x', jar: 'arclight-server.jar', previousLaunch: cfg.launch, previousSha: cfg.launchSha256, previousDeps: cfg.launchDeps };
  Object.assign(cfg, { launch: { kind: 'jar', jar: 'arclight-server.jar' }, launchSha256: undefined, launchDeps: {} });
  await write('server.jar', 'PIEGE');
  await m.disableHybrid(ID);
  await assert.rejects(check(m), /fichier principal/);
});

test('M3 : quitter le mode playit ferme le tunnel tout de suite', async () => {
  const { m, root } = await setup({ network: 'playit', port: 25565 }, {}, { network: 'playit', port: 25566 });
  m.isRunning = () => true;
  const svc = new PlayitService(path.join(root, 'playit'), { load: async () => null, save: async () => undefined, clear: async () => undefined }, () => m.playitPorts(), () => undefined);
  const child = { killed: false, stdin: { write() {}, end() {} }, kill() { this.killed = true; }, once(_e: string, f: () => void) { f(); } };
  const s = svc as unknown as { wanted: boolean; child: unknown; onLifecycle(l: unknown): void };
  s.wanted = true;
  s.child = child;
  m.on('changed', () => { svc.setWanted(m.playitWanted()); svc.checkTunnels(); }); // comme main.ts
  const tunnels = [25565, 25566].map((p) => ({ id: String(p), display_address: `x${p}`, destination: `127.0.0.1:${p}`, is_disabled: false, disabled_reason: null }));
  s.onLifecycle({ state: 'running', data: { version: '', tunnels, pending_tunnels: [], notices: [], account_status: 'verified' } });
  assert.equal(svc.getView().phase, 'running');
  await m.rename(ID, 'Autre nom');
  assert.equal(child.killed, false, 'un changement sans rapport ne coupe rien');
  await m.setNetwork(ID, 'localhost');
  assert.equal(child.killed, true);
  assert.equal(svc.getView().phase, 'blocked');
});

test('M4 : réseau local encore ouvert signalé, whitelist protégée jusqu\'au redémarrage', async () => {
  const { m } = await setup({ network: 'lan' });
  assert.equal(m.view(ID).networkPending, null);
  let running = true;
  m.isRunning = () => running;
  inner(m).startedOnLan.set(ID, true);
  assert.equal(m.view(ID).networkPending, null);
  await m.setNetwork(ID, 'localhost');
  assert.equal(m.view(ID).networkPending, 'lan-open');
  await assert.rejects(m.setWhitelist(ID, false), /encore accessible/);
  running = false;
  assert.equal(m.view(ID).networkPending, null);
  running = true;
  inner(m).startedOnLan.set(ID, false);
  await m.setNetwork(ID, 'lan');
  assert.equal(m.view(ID).networkPending, 'lan-closed');
});

test('M5 : Linux, seul le Java de CE serveur est reconnu', { skip: process.platform === 'win32' }, async () => {
  const root = await fsp.realpath(await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-proc-')));
  const srv = path.join(root, 'srv');
  await fsp.mkdir(srv);
  const fake = async (pid: number, exe: string, cwd: string) => {
    await fsp.mkdir(path.join(root, 'proc', String(pid)), { recursive: true });
    await fsp.symlink(exe, path.join(root, 'proc', String(pid), 'exe'));
    await fsp.symlink(cwd, path.join(root, 'proc', String(pid), 'cwd'));
  };
  await fake(10, '/x/bin/java', srv);
  await fake(11, '/x/bin/java (deleted)', srv);
  await fake(12, '/usr/bin/firefox', srv);
  await fake(13, '/x/bin/java', root);
  const proc = path.join(root, 'proc');
  assert.deepEqual(await Promise.all([10, 11, 12, 13, 14].map((p) => isJavaPidAlive(p, srv, '', proc))), [true, true, false, false, false]);
  assert.equal(await isJavaPidAlive(process.pid, process.cwd()), false, 'ce processus (node) n\'est pas un serveur');
});
