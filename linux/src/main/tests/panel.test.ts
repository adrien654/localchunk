import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import yazl from 'yazl';
import type { ServerConfig } from '../../shared/types';
import { ServerManager } from '../core/manager';
import { listDir, readTextFile, writeTextFile, PROPS_FIELDS, validatePropValue } from '../core/serverFiles';
import { rmrf } from '../core/fsSafe';

const ID = '0b1c2d3e-0000-4000-8000-0000000000aa';

async function makeZip(file: string, entries: Record<string, string>): Promise<void> {
  const z = new yazl.ZipFile();
  for (const [name, content] of Object.entries(entries)) z.addBuffer(Buffer.from(content), name);
  z.end();
  await new Promise<void>((res, rej) => z.outputStream.pipe(fs.createWriteStream(file)).on('close', () => res()).on('error', rej));
}

async function setup(): Promise<{ m: ServerManager; dir: string; root: string }> {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'mcm-p2-'));
  const dir = path.join(root, 'serveurs', 'srv');
  await fsp.mkdir(path.join(dir, 'world'), { recursive: true });
  await fsp.mkdir(path.join(dir, 'world_nether'), { recursive: true });
  await fsp.writeFile(path.join(dir, 'world', 'level.dat'), 'ancien');
  await fsp.writeFile(path.join(dir, 'server.properties'), 'motd=Test\nwhite-list=true\nlevel-name=world\nmax-players=20\ndifficulty=easy\n');
  await fsp.writeFile(path.join(dir, 'whitelist.json'), JSON.stringify([{ uuid: 'u1', name: 'Steve' }, { uuid: 'u2', name: 'Alex' }]));
  const cfg: ServerConfig = {
    id: ID, name: 'Test', type: 'fabric', mcVersion: '1.21.1', loaderVersion: '0.16.0', javaMajor: 21, ramMb: 2048, port: 25599, dir,
    eulaAcceptedAt: 'x', createdAt: 'x', launch: { kind: 'jar', jar: 'server.jar' }, network: 'localhost', firewall: null,
  };
  await fsp.mkdir(path.join(root, 'data'), { recursive: true });
  await fsp.writeFile(path.join(root, 'data', 'servers.json'), JSON.stringify([cfg]));
  const m = new ServerManager({ dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') }, { trash: rmrf, log: () => undefined });
  await m.load();
  return { m, dir, root };
}

test('explorateur : confiné, extensions limitées, pas de création, JSON validé', async () => {
  const { dir } = await setup();
  const names = (await listDir(dir, '')).map((e) => e.name);
  assert.ok(names.includes('server.properties') && names.includes('world'));
  await assert.rejects(listDir(dir, '..'), /sort du dossier/);
  await assert.rejects(readTextFile(dir, '../../../Windows/win.ini'), /sort du dossier/);
  await assert.rejects(readTextFile(dir, 'world/level.dat'), /ne peut pas être ouvert/);
  await assert.rejects(writeTextFile(dir, 'run.bat', 'calc'), /ne peut pas être modifié/);
  await assert.rejects(writeTextFile(dir, 'nouveau.txt', 'x'), /introuvable/);
  await assert.rejects(writeTextFile(dir, 'whitelist.json', '{cassé'), /JSON n'est pas valide/);
  await writeTextFile(dir, 'server.properties', 'motd=Modifié\n');
  assert.equal(await readTextFile(dir, 'server.properties'), 'motd=Modifié\n');
});

test('réglages : valeurs validées, réglages de sécurité non modifiables', async () => {
  const { m } = await setup();
  const motd = PROPS_FIELDS.find((f) => f.key === 'motd')!;
  assert.throws(() => validatePropValue(motd, 'a\nenable-rcon=true'));
  assert.throws(() => validatePropValue(PROPS_FIELDS.find((f) => f.key === 'max-players')!, '-1'));
  assert.throws(() => validatePropValue(PROPS_FIELDS.find((f) => f.key === 'difficulty')!, 'extreme'));
  await assert.rejects(m.setProps(ID, { 'online-mode': 'false' }), /ne peut pas être modifié/);
  await assert.rejects(m.setProps(ID, { 'enable-rcon': 'true' }), /ne peut pas être modifié/);
  await assert.rejects(m.setProps(ID, { pvp: 'true' }), /n'existe pas/);
  await m.setProps(ID, { 'max-players': '8', difficulty: 'hard' });
  const f = await m.propsForm(ID);
  assert.equal(f.values['max-players'], '8');
  assert.equal(f.values.difficulty, 'hard');
});

test('import de server pack : seuls les dossiers de contenu sont copiés, jamais les scripts', async () => {
  const { m, dir, root } = await setup();
  const zip = path.join(root, 'pack.zip');
  await makeZip(zip, {
    'MonPack/mods/super-mod.jar': 'jar',
    'MonPack/config/super.toml': 'a=1',
    'MonPack/mods/piege.bat': 'format c:',
    'MonPack/run.bat': 'java -jar evil.jar',
    'MonPack/start.sh': 'rm -rf /',
    'MonPack/server.properties': 'online-mode=false\nwhite-list=false',
    'MonPack/eula.txt': 'eula=true',
    'MonPack/forge-installer.jar': 'x',
    'MonPack/world/level.dat': 'monde du pack',
  });
  const r = await m.importPack(ID, zip);
  assert.equal(r.copied, 2);
  assert.ok(fs.existsSync(path.join(dir, 'mods', 'super-mod.jar')));
  assert.ok(fs.existsSync(path.join(dir, 'config', 'super.toml')));
  for (const bad of ['run.bat', 'start.sh', 'eula.txt', 'forge-installer.jar', path.join('mods', 'piege.bat')]) assert.ok(!fs.existsSync(path.join(dir, bad)), bad);
  assert.match(await fsp.readFile(path.join(dir, 'server.properties'), 'utf8'), /white-list=true/);
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'ancien');
  const dep = (await m.listDeployments(ID))[0]!;
  assert.equal(dep.kind, 'pack');
  assert.ok(dep.before && dep.after, 'backup avant + point de sauvegarde après');
});

test('import de map : le monde est remplacé, backup fait avant', async () => {
  const { m, dir, root } = await setup();
  const zip = path.join(root, 'map.zip');
  await makeZip(zip, { 'Ma Map/level.dat': 'nouveau', 'Ma Map/region/r.0.0.mca': 'r' });
  assert.equal(await m.importMap(ID, zip), 'world');
  assert.equal(await fsp.readFile(path.join(dir, 'world', 'level.dat'), 'utf8'), 'nouveau');
  assert.ok(fs.existsSync(path.join(dir, 'world', 'region', 'r.0.0.mca')));
  assert.ok(!fs.existsSync(path.join(dir, 'world_nether')));
  const bad = path.join(root, 'pas-une-map.zip');
  await makeZip(bad, { 'readme.txt': 'x' });
  await assert.rejects(m.importMap(ID, bad), /Aucun monde/);
});

test('rétention : les plus anciens non épinglés sont supprimés', async () => {
  const { m } = await setup();
  await m.setRetention(2);
  const first = await m.backupNow(ID, 'premier');
  await m.setBackupNote(ID, first.id, 'épinglé', true);
  for (let i = 0; i < 3; i++) await m.backupNow(ID, `b${i}`);
  const list = await m.backups.list(ID);
  assert.equal(list.filter((b) => !b.pinned).length, 2);
  assert.ok(list.some((b) => b.id === first.id), 'le backup épinglé est gardé');
});

test('joueurs : serveur éteint → retraits directs, ajouts à la whitelist différés', async () => {
  const { m } = await setup();
  await m.playerAction(ID, 'whitelist-add', 'Bob', '');
  assert.deepEqual(m.get(ID).pendingWhitelist, ['Bob'], 'ajout mémorisé pour le prochain démarrage');
  await assert.rejects(m.playerAction(ID, 'op', 'Bob', ''), /allumé/);
  await assert.rejects(m.playerAction(ID, 'whitelist-remove', 'Bob\nop Pirate', ''), /Pseudo invalide/);
  await m.playerAction(ID, 'whitelist-remove', 'steve', '');
  assert.deepEqual((await m.playerLists(ID)).whitelist, ['Alex']);
});
