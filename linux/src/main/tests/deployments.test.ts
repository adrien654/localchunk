import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import type { ServerConfig } from '../../shared/types';
import { ServerManager } from '../core/manager';
import { rmrf } from '../core/fsSafe';
import { applyGrimMode, readGrimMode, coreProtectArgs, parseGrimAlert } from '../core/anticheat';
import { suspectsFromLogs } from '../core/content';
import { categorize, worldTops } from '../core/backups';

const ID = '0b1c2d3e-0000-4000-8000-0000000000bb';

async function setup(type: ServerConfig['type'] = 'paper') {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-p3-'));
  const dir = path.join(root, 'serveurs', 'srv');
  for (const d of ['world/region', 'world_nether', 'plugins/Truc', 'config']) await fsp.mkdir(path.join(dir, d), { recursive: true });
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'monde-v1');
  await fsp.writeFile(path.join(dir, 'world_nether', 'level.dat'), 'nether-v1');
  await fsp.writeFile(path.join(dir, 'world', 'paper-world.yml'), '# config\n_version: 33\n');
  await fsp.writeFile(path.join(dir, 'world_nether', 'paper-world.yml'), '# config\n_version: 33\n');
  await fsp.writeFile(path.join(dir, 'plugins', 'truc.jar'), 'jar-v1');
  await fsp.writeFile(path.join(dir, 'plugins', 'Truc', 'config.yml'), 'a: 1');
  await fsp.writeFile(path.join(dir, 'server.properties'), 'motd=v1\nlevel-name=world\nmax-players=20\n');
  await fsp.writeFile(path.join(dir, 'server.jar'), 'jar');
  const cfg: ServerConfig = { id: ID, name: 'T', type, mcVersion: '1.21.11', loaderVersion: '133', javaMajor: 21, ramMb: 2048, port: 25598, dir, eulaAcceptedAt: 'x', createdAt: 'x', launch: { kind: 'jar', jar: 'server.jar' }, network: 'localhost', firewall: null };
  await fsp.mkdir(path.join(root, 'data'), { recursive: true });
  await fsp.writeFile(path.join(root, 'data', 'servers.json'), JSON.stringify([cfg]));
  const m = new ServerManager({ dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') }, { trash: rmrf, log: () => undefined });
  await m.load();
  return { m, dir, root };
}

test('catégories de restauration partielle', () => {
  const w = worldTops(['world/level.dat', 'world_nether/level.dat', 'mods/a.jar']);
  assert.equal(categorize('world/region/r.0.0.mca', w), 'world');
  assert.equal(categorize('world_nether/level.dat', w), 'world');
  assert.equal(categorize('plugins/Truc/config.yml', w), 'mods');
  assert.equal(categorize('server.properties', w), 'configs');
  assert.equal(categorize('config/paper-global.yml', w), 'configs');
  assert.equal(categorize('server.jar', w), 'server');
});

test('déploiement de config : backup avant + après, historique, retour en un clic', async () => {
  const { m, dir } = await setup();
  await m.setProps(ID, { motd: 'v2' });
  const [dep] = await m.listDeployments(ID);
  assert.equal(dep!.kind, 'config');
  assert.equal(dep!.scope, 'configs');
  assert.ok(dep!.before && dep!.after);
  assert.deepEqual(dep!.changes, ['motd : v1 → v2']);
  const before = await m.backups.get(ID, dep!.before!);
  assert.equal(before.scope, 'configs');
  assert.ok(before.fileCount <= 4, 'backup de config léger (pas le monde)');
  await m.rollback(ID, dep!.id);
  assert.match(await fsp.readFile(path.join(dir, 'server.properties'), 'utf8'), /motd=v1/);
  assert.equal((await m.listDeployments(ID))[0]!.status, 'rolled-back');
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'monde-v1', 'le monde n\'est pas touché');
});

test('déploiement : si le backup échoue, rien n\'est modifié', async () => {
  const { m, dir, root } = await setup();
  const blocker = path.join(root, 'pas-un-dossier');
  await fsp.writeFile(blocker, 'x');
  m.backups.setRoot(path.join(blocker, 'backups')); // impossible à créer
  await assert.rejects(m.setProps(ID, { motd: 'v2' }), /annulé/);
  assert.match(await fsp.readFile(path.join(dir, 'server.properties'), 'utf8'), /motd=v1/);
});

test('déploiement : un changement qui échoue est enregistré comme échoué', async () => {
  const { m } = await setup();
  await assert.rejects(m.deploy(ID, 'mod-add', 'Test qui échoue', 'full', async () => { throw new Error('boum'); }));
  const [dep] = await m.listDeployments(ID);
  assert.equal(dep!.status, 'failed');
  assert.ok(dep!.before, 'le backup d\'avant existe pour revenir en arrière');
});

test('restauration partielle : monde seul, plugins intacts', async () => {
  const { m, dir } = await setup();
  const b = await m.backupNow(ID, '');
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'monde-casse');
  await fsp.writeFile(path.join(dir, 'world', 'region', 'intrus.mca'), 'x');
  await fsp.writeFile(path.join(dir, 'plugins', 'truc.jar'), 'jar-v2');
  await m.restorePartial(ID, b.id, ['world']);
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'monde-v1');
  assert.ok(!fs.existsSync(path.join(dir, 'world', 'region', 'intrus.mca')));
  assert.equal(await fsp.readFile(path.join(dir, 'plugins', 'truc.jar'), 'utf8'), 'jar-v2', 'plugins non touchés');
  await m.restorePartial(ID, b.id, ['mods']);
  assert.equal(await fsp.readFile(path.join(dir, 'plugins', 'truc.jar'), 'utf8'), 'jar-v1');
});

test('anti-xray : config officielle écrite, relue, et « en attente de redémarrage » (jamais affichée active sans vérification)', async () => {
  const { m, dir } = await setup();
  await m.setAntiXray(ID, 1);
  const txt = await fsp.readFile(path.join(dir, 'world', 'paper-world.yml'), 'utf8');
  assert.match(txt, /# config/, 'commentaires conservés');
  assert.match(txt, /diamond_ore/);
  assert.match(await fsp.readFile(path.join(dir, 'world_nether', 'paper-world.yml'), 'utf8'), /ancient_debris/);
  const st = await m.antiCheatStatus(ID);
  assert.equal(st.xray.overworld, 1);
  assert.equal(st.xray.nether, 1);
  assert.equal(st.xray.active, false);
  assert.equal(st.xray.pendingRestart, true);
});

test('anti-xray : refusé sur un serveur moddé', async () => {
  const { m } = await setup('fabric');
  await assert.rejects(m.setAntiXray(ID, 1), /Paper et Purpur/);
  assert.equal((await m.antiCheatStatus(ID)).supported, false);
});

test('GrimAC : sanctions réécrites (alerte seule par défaut, jamais de ban sans choix)', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-grim-'));
  await fsp.mkdir(path.join(dir, 'plugins', 'GrimAC'), { recursive: true });
  const f = path.join(dir, 'plugins', 'GrimAC', 'punishments.yml');
  await fsp.writeFile(f, '# Grim\nPunishments:\n  Simulation:\n    remove-violations-after: 300\n    checks:\n      - "Simulation"\n    commands:\n      - "100:40 [alert]"\n      - "100:100 [webhook]"\n      - "500:0 ban %player%"\n  Knockback:\n    checks:\n      - "Knockback"\n    commands:\n      - "5:5 [alert]"\n      - "20:0 kick %player%"\n');
  assert.equal(await readGrimMode(dir), 'ban');
  await applyGrimMode(dir, 'alert', 50);
  assert.equal(await readGrimMode(dir), 'alert');
  const txt = await fsp.readFile(f, 'utf8');
  assert.match(txt, /\[alert\]/);
  assert.doesNotMatch(txt, /ban %player%|kick %player%/);
  await applyGrimMode(dir, 'kick', 30);
  assert.equal(await readGrimMode(dir), 'kick');
  await assert.rejects(applyGrimMode(dir, 'ban', 2), /seuil/);
});

test('CoreProtect : paramètres validés (pas d\'injection)', () => {
  assert.equal(coreProtectArgs({ user: 'Steve', time: '2h' }), 'u:Steve t:2h r:#global');
  assert.throws(() => coreProtectArgs({ user: 'a b', time: '2h' }));
  assert.throws(() => coreProtectArgs({ time: '2h; op Pirate' }));
  assert.throws(() => coreProtectArgs({ time: '1d', radius: '10 #silent' }));
});

test('alertes GrimAC et diagnostic de crash', () => {
  assert.deepEqual(parseGrimAlert('[12:00:00 INFO]: [GrimAC] Steve failed Timer (x5) 1.2'), { player: 'Steve', check: 'Timer' });
  assert.equal(parseGrimAlert('[12:00:00 INFO]: Steve joined the game'), null);
  const sus = suspectsFromLogs(
    ['[12:00 INFO]: Loading mods', '[12:00 ERROR]: Mod super_mod failed to load: requires fabric-api', 'Caused by: java.lang.NoClassDefFoundError'],
    [{ file: 'super-mod-1.0.jar', enabled: true, size: 1, sha1: '', modId: 'super_mod', name: 'Super Mod', projectId: null, title: null, versionNumber: null, side: 'unknown', update: null }, { file: 'autre.jar', enabled: true, size: 1, sha1: '', modId: 'autre', name: 'Autre', projectId: null, title: null, versionNumber: null, side: 'unknown', update: null }],
  );
  assert.deepEqual(sus.map((s) => s.file), ['super-mod-1.0.jar']);
});

test('planning : backup programmé exécuté à l\'heure, redémarrage ignoré serveur éteint', async () => {
  const { m } = await setup();
  await m.setSchedule(ID, [
    { id: 'aaaaaaaa', kind: 'backup', days: [0, 1, 2, 3, 4, 5, 6], time: '03:00', enabled: true },
    { id: 'bbbbbbbb', kind: 'restart', days: [0, 1, 2, 3, 4, 5, 6], time: '03:00', enabled: true },
  ]);
  await assert.rejects(m.setSchedule(ID, [{ id: 'x', kind: 'backup', days: [], time: '25:00', enabled: true }]), /invalide/);
  const at = new Date(2026, 11, 17, 3, 0, 10);
  await m.schedulerTick(at);
  await m.schedulerTick(at); // pas deux fois la même minute
  await new Promise((r) => setTimeout(r, 1500));
  const list = await m.backups.list(ID);
  assert.equal(list.filter((b) => b.kind === 'scheduled').length, 1);
  const tasks = m.get(ID).schedule!;
  assert.match(tasks.find((t) => t.kind === 'restart')!.lastResult!, /éteint/);
});

test('configuration de l\'app sauvegardée avant mise à jour, sans la clé playit', async () => {
  const { backupAppConfigIfUpgraded } = await import('../core/appConfig');
  const yauzl = (await import('yauzl')).default;
  const data = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-app-'));
  const backups = path.join(data, 'b');
  await fsp.writeFile(path.join(data, 'servers.json'), '[]');
  await fsp.mkdir(path.join(data, 'playit'), { recursive: true });
  await fsp.writeFile(path.join(data, 'playit', 'secret.bin'), 'SECRET');
  assert.equal(await backupAppConfigIfUpgraded(data, backups, '0.5.0'), null, 'première installation : rien à sauvegarder');
  assert.equal(await backupAppConfigIfUpgraded(data, backups, '0.5.0'), null, 'même version : rien');
  const file = await backupAppConfigIfUpgraded(data, backups, '0.6.0');
  assert.ok(file && fs.existsSync(file));
  const names = await new Promise<string[]>((res, rej) => yauzl.open(file!, { lazyEntries: true }, (e, z) => {
    if (e || !z) return rej(e);
    const n: string[] = [];
    z.on('entry', (en: { fileName: string }) => { n.push(en.fileName); z.readEntry(); });
    z.on('end', () => res(n));
    z.readEntry();
  }));
  assert.deepEqual(names, ['servers.json']);
});
