import { afterEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import type { ScheduleTask, ServerConfig } from '../../shared/types';
import { setLang } from '../../shared/i18n';
import { writeFileAtomic } from '../core/fsSafe';
import { ServerManager } from '../core/manager';
import { ServerProcess } from '../core/process';
import { P2PHost } from '../p2p/host';
import { P2PService } from '../p2p/service';

// Défauts trouvés pendant les tests réels du 24/12/2026 (serveurs lancés pour de vrai, app pilotée à la souris).
const ID = '0b1c2d3e-0000-4000-8000-0000000000e1';

/** Faux serveur Minecraft : mêmes messages que le vrai pour le démarrage, la sauvegarde et l'arrêt. */
const FAKE = `
const say = (t) => console.log('[12:00:00] [Server thread/INFO]: ' + t);
setTimeout(() => say('Done (1.0s)! For help, type "help"'), 50);
require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
  if (l === 'stop') process.exit(0);
  if (l === 'mourir') process.exit(3);
  if (l.startsWith('save-all')) return setTimeout(() => say('Saved the game'), 100);
  if (l.startsWith('co ')) return say('Steve a cassé un bloc');
  if (l.startsWith('remplir')) for (let i = 0; i < 3200; i++) say('ligne ' + i);
  say('[Server] ' + l);
});`;

let running: ServerManager[] = [];
const realStart = ServerProcess.prototype.start;
let spawned = 0;
ServerProcess.prototype.start = function (_exe, args, cwd) {
  spawned++;
  this.launchArgs = args;
  realStart.call(this, process.execPath, [path.join(cwd, 'faux.cjs')], cwd);
};
declare module '../core/process' {
  interface ServerProcess { launchArgs?: string[] }
}
afterEach(async () => {
  await Promise.all(running.map((m) => m.stopAll()));
  running = [];
  setLang('fr');
});

let port = 25620;
async function setup(extra: Partial<ServerConfig> = {}, trash: (p: string) => Promise<void> = async (p) => fsp.rm(p, { recursive: true })) {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-129-'));
  const dir = path.join(root, 'serveurs', 'srv');
  for (const [f, c] of Object.entries({ 'server.jar': 'jar', 'faux.cjs': FAKE, 'ops.json': '[]', 'world/level.dat': 'monde', 'server.properties': 'motd=x\nwhite-list=true\nenforce-whitelist=true\n' })) {
    await fsp.mkdir(path.dirname(path.join(dir, f)), { recursive: true });
    await fsp.writeFile(path.join(dir, f), c);
  }
  await fsp.mkdir(path.join(root, 'data'), { recursive: true });
  const cfg: ServerConfig = { id: ID, name: 'S', type: 'paper', mcVersion: '26.4.1', loaderVersion: '1', javaMajor: 25, ramMb: 1024, port: port++, dir, eulaAcceptedAt: 'x', createdAt: 'x', launch: { kind: 'jar', jar: 'server.jar' }, network: 'localhost', firewall: null, ...extra };
  await fsp.writeFile(path.join(root, 'data', 'servers.json'), JSON.stringify([cfg]));
  const mk = async () => {
    const m = new ServerManager({ dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') }, { trash, log: () => undefined });
    m.java.ensure = async () => process.execPath;
    await m.load();
    running.push(m);
    return m;
  };
  return { m: await mk(), mk, dir, root };
}
const until = async (ok: () => boolean) => {
  for (let i = 0; i < 200 && !ok(); i++) await new Promise((r) => setTimeout(r, 25));
  assert.ok(ok(), 'délai dépassé');
};
const online = async (m: ServerManager) => {
  assert.deepEqual(await m.start(ID), { ok: true });
  await until(() => m.view(ID).status === 'running');
};
const texts = (m: ServerManager) => m.getLogs(ID).map((l) => l.text);

test('backup à chaud : l\'accès P2P reste ouvert, les joueurs ne sont pas coupés', async () => {
  const { m } = await setup({ network: 'p2p' });
  assert.equal(m.wantsP2P(ID), false, 'éteint');
  await online(m);
  const seen: string[] = [];
  m.on('changed', () => seen.push(`${m.view(ID).status}:${m.wantsP2P(ID)}`));
  await m.backupNow(ID, '');
  assert.ok(seen.includes('backing-up:true'), seen.join(' '));
  assert.ok(!seen.some((s) => s.endsWith('false')), seen.join(' '));
  await m.stop(ID);
  assert.equal(m.wantsP2P(ID), false, 'arrêté');
});

test('P2P : la ligne de démarrage n\'annonce pas playit.gg', async () => {
  const { m } = await setup({ network: 'p2p' });
  await online(m);
  assert.match(texts(m)[0]!, /P2P/);
  assert.doesNotMatch(texts(m)[0]!, /playit/);
});

test('console : accents et émojis envoyés en UTF-8, quelle que soit la version de Java', async () => {
  const { m } = await setup();
  await online(m);
  const p = (m as unknown as { procs: Map<string, ServerProcess> }).procs.get(ID)!;
  assert.ok(p.launchArgs!.includes('-Dstdin.encoding=UTF-8'));
});

test('double clic sur Démarrer : un seul serveur lancé', async () => {
  const { m } = await setup();
  spawned = 0;
  assert.deepEqual(await Promise.all([m.start(ID), m.start(ID)]), [{ ok: true }, { ok: true }]);
  assert.equal(spawned, 1);
});

test('Arrêter pendant la préparation (Java en téléchargement) : le serveur ne se lance pas ensuite', async () => {
  const { m } = await setup();
  let release!: (exe: string) => void;
  m.java.ensure = () => new Promise((r) => (release = r));
  spawned = 0;
  const s = m.start(ID);
  await until(() => m.view(ID).status === 'starting' && !!release);
  await assert.rejects(m.backupNow(ID, ''), /en cours/, 'pas de backup pendant le lancement');
  await m.stop(ID);
  release(process.execPath);
  await s;
  assert.equal(spawned, 0);
  assert.equal(m.view(ID).status, 'stopped');
});

test('écriture atomique : fichier gardé ouvert par le serveur (Paper), sans fichier temporaire oublié', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-ouvert-'));
  const f = path.join(dir, 'server.properties');
  await fsp.writeFile(f, 'white-list=false');
  const held = fs.openSync(f, 'r');
  try {
    await writeFileAtomic(f, 'white-list=true');
    assert.equal(await fsp.readFile(f, 'utf8'), 'white-list=true');
    assert.deepEqual(await fsp.readdir(dir), ['server.properties']);
  } finally {
    fs.closeSync(held);
  }
  await assert.rejects(writeFileAtomic(path.join(dir, 'dossier', '..'), 'x'));
  assert.deepEqual(await fsp.readdir(dir), ['server.properties'], 'échec : rien ne traîne');
});

test('suppression impossible (fichier ouvert) : le serveur reste utilisable', async () => {
  const { m } = await setup({}, async () => { throw new Error('Failed to move item to trash'); });
  await assert.rejects(m.remove(ID), (e: Error & { hint?: string }) => !!e.hint);
  assert.equal(m.view(ID).status, 'stopped');
});

test('anti-cheat : une alerte n\'efface pas le journal des sessions précédentes', async () => {
  const { m, root } = await setup();
  const file = path.join(root, 'data', 'anticheat', `${ID}.json`);
  await fsp.mkdir(path.dirname(file), { recursive: true });
  await fsp.writeFile(file, JSON.stringify([{ at: '2026-12-01T00:00:00.000Z', player: 'Ancien', check: 'Reach' }]));
  await (m as unknown as { recordAlert(id: string, a: object): Promise<void> | void }).recordAlert(ID, { player: 'Nouveau', check: 'Fly' });
  await until(() => fs.readFileSync(file, 'utf8').includes('Nouveau'));
  assert.deepEqual((await m.antiCheatStatus(ID)).alerts.map((a) => a.player), ['Nouveau', 'Ancien']);
  assert.match(await fsp.readFile(file, 'utf8'), /Ancien/);
});

test('CoreProtect : réponse affichée même quand la console a dépassé 3000 lignes', async () => {
  const { m } = await setup();
  await online(m);
  m.sendCommand(ID, 'remplir');
  await until(() => m.getLogs(ID).length >= 3000);
  assert.ok((await m.coreProtect(ID, 'lookup', { user: 'Steve', time: '1h' })).some((l) => l.includes('Steve a cassé')));
});

test('restauration : l\'état hybride revient avec le reste', async () => {
  const { m } = await setup();
  const before = await m.backupNow(ID, '');
  const cfg = m.get(ID);
  cfg.hybrid = { kind: 'youer', version: '1', sha256: 'a'.repeat(64), jar: 'youer-server.jar', previousLaunch: cfg.launch, previousSha: null };
  await m.restore(ID, before.id);
  assert.equal(m.view(ID).hybrid ?? null, null);
});

test('copie d\'un serveur : pas de « dernier backup » hérité', async () => {
  const { m } = await setup();
  await m.backupNow(ID, '');
  m.get(ID).pendingWhitelist = ['Steve'];
  const c = await m.duplicate(ID, 'Copie');
  assert.equal(c.lastBackupAt, undefined);
  assert.deepEqual(c.pendingWhitelist, ['Steve']);
  assert.ok(m.view(ID).lastBackupAt);
});

test('planning : la dernière exécution est notée à la date locale', async () => {
  const tz = process.env.TZ;
  process.env.TZ = 'Europe/Paris';
  try {
    const task: ScheduleTask = { id: 'aabbccdd', kind: 'restart', days: [0, 1, 2, 3, 4, 5, 6], time: '00:30', enabled: true };
    const { m } = await setup({ schedule: [task] });
    await m.schedulerTick(new Date('2026-12-24T23:30:00Z'));
    assert.equal(m.get(ID).schedule![0]!.lastRun, '2026-12-25 00:30');
  } finally {
    if (tz === undefined) delete process.env.TZ;
    else process.env.TZ = tz;
  }
});

test('déploiements : le retour en arrière n\'est proposé que si son backup existe encore', async () => {
  const { m } = await setup();
  await m.setRetention(3);
  for (const n of ['a', 'b', 'c']) await m.deploy(ID, 'config', n, 'full', async () => []);
  const l = await m.listDeployments(ID);
  assert.deepEqual(l.map((d) => [d.summary, d.canRollback]), [['c', true], ['b', false], ['a', false]]);
});

test('textes : résumés et messages aux joueurs dans la langue de l\'app', async () => {
  const { m } = await setup();
  setLang('en');
  await m.deploy(ID, 'config', 'X', 'configs', async () => []);
  assert.ok((await m.backups.list(ID)).every((b) => !/Avant|Après/.test(b.label)), (await m.backups.list(ID)).map((b) => b.label).join());
});

test('serveur mort sans prévenir : une commande envoyée à ce moment-là ne fait pas planter l\'app', async () => {
  const { m } = await setup();
  await online(m);
  m.sendCommand(ID, 'mourir');
  const end = Date.now() + 1500;
  while (Date.now() < end && m.isRunning(ID)) {
    try {
      m.sendCommand(ID, 'say x');
    } catch {
      break;
    }
    await new Promise((r) => setImmediate(r));
  }
  await until(() => m.view(ID).status === 'crashed');
});

test('P2P : l\'avertissement de connexion disparaît quand la connexion réussit', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-warn-'));
  const s = new P2PService(dir, { encrypt: (x) => Buffer.from(x), decrypt: (b) => b.toString() }, () => undefined);
  const real = P2PHost.prototype.start;
  (s as unknown as { node(): Promise<unknown> }).node = async () => ({ destroy: async () => undefined });
  try {
    P2PHost.prototype.start = async () => { throw new Error('hors ligne'); };
    await s.start('srv', 1, 'S');
    assert.ok((await s.info('srv', 'S')).warning);
    P2PHost.prototype.start = async () => undefined;
    await s.start('srv', 1, 'S');
    assert.equal((await s.info('srv', 'S')).warning, null);
  } finally {
    P2PHost.prototype.start = real;
  }
});

/** Faux Modrinth : JEI → MezzConfig → Fabric API, et un projet dont le fichier garde le même nom à chaque version. */
async function withModrinth(fn: (jar: (v: string) => Buffer) => Promise<void>): Promise<void> {
  const jar = (v: string) => Buffer.from(`contenu ${v}`);
  const hash = (a: string, b: Buffer) => createHash(a).update(b).digest('hex');
  const version = (p: string, v: string, filename: string, deps: string[] = []) => ({
    id: `${p}${v}`, project_id: p, name: v, version_number: v, version_type: 'release', game_versions: ['26.4.1'], loaders: ['paper'],
    dependencies: deps.map((d) => ({ project_id: d, version_id: null, dependency_type: 'required' })),
    files: [{ url: `https://cdn.modrinth.com/${p}/${v}`, filename, primary: true, size: jar(v).length, hashes: { sha1: hash('sha1', jar(v)), sha512: hash('sha512', jar(v)) } }],
  });
  const latest: Record<string, ReturnType<typeof version>> = { GEYSER: version('GEYSER', '2', 'Geyser.jar'), JEI: version('JEI', '9', 'jei.jar', ['MEZZ']), MEZZ: version('MEZZ', '8', 'mezz.jar', ['FAPI', 'JEI']), FAPI: version('FAPI', '7', 'fapi.jar') };
  const real = globalThis.fetch;
  globalThis.fetch = (async (input: string | URL, init?: RequestInit) => {
    const u = new URL(String(input));
    if (u.hostname === 'cdn.modrinth.com') return new Response(new Uint8Array(jar(u.pathname.split('/')[2]!)));
    const known = [version('GEYSER', '1', 'Geyser.jar'), ...Object.values(latest)];
    const hashes = init?.body ? (JSON.parse(String(init.body)) as { hashes: string[] }).hashes : [];
    const by = (f: (v: (typeof known)[0]) => unknown) => Object.fromEntries(known.filter((v) => hashes.includes(v.files[0]!.hashes.sha1)).map((v) => [v.files[0]!.hashes.sha1, f(v)]));
    if (u.pathname.endsWith('/version_files')) return Response.json(by((v) => v));
    if (u.pathname.endsWith('/version_files/update')) return Response.json(by((v) => latest[v.project_id]));
    if (u.pathname.endsWith('/projects')) return Response.json((JSON.parse(u.searchParams.get('ids')!) as string[]).map((id) => ({ id, title: id })));
    const id = u.pathname.split('/')[3]!;
    return Response.json(u.pathname.endsWith('/version') ? [latest[id]] : { id, slug: id, title: id });
  }) as typeof fetch;
  try {
    await fn(jar);
  } finally {
    globalThis.fetch = real;
  }
}

test('installation : dépendances des dépendances comprises, et jamais deux versions du même projet', async () => {
  const { m, dir } = await setup();
  await withModrinth(async () => {
    assert.deepEqual((await m.contentPlan(ID, 'JEI')).deps.map((d) => d.title), ['MEZZ', 'FAPI']);
    await m.contentInstall(ID, 'JEI');
    assert.deepEqual((await fsp.readdir(path.join(dir, 'plugins'))).sort(), ['fapi.jar', 'jei.jar', 'mezz.jar']);
    await assert.rejects(m.contentInstall(ID, 'JEI'), /déjà installé/);
  });
});

test('mise à jour : même nom de fichier d\'une version à l\'autre, et un plugin désactivé le reste', async () => {
  const { m, dir } = await setup();
  await withModrinth(async (jar) => {
    const f = path.join(dir, 'plugins', 'Geyser.jar');
    await fsp.mkdir(path.dirname(f), { recursive: true });
    await fsp.writeFile(f, jar('1'));
    await m.contentUpdate(ID, 'Geyser.jar');
    assert.deepEqual(await fsp.readFile(f), jar('2'));
    await fsp.writeFile(`${f}.disabled`, jar('1'));
    await fsp.rm(f);
    await m.contentUpdate(ID, 'Geyser.jar.disabled');
    assert.deepEqual(await fsp.readdir(path.dirname(f)), ['Geyser.jar.disabled']);
    assert.deepEqual(await fsp.readFile(`${f}.disabled`), jar('2'));
  });
});
