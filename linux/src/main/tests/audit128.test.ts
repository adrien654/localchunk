import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import DHT from 'hyperdht';
import { parseGrimAlert } from '../core/anticheat';
import { JavaManager } from '../core/java';
import { isProgram } from '../core/manager';
import { PLAYER_JOINED, PLAYER_LEFT } from '../core/process';
import { P2PGuest } from '../p2p/guest';
import { P2PHost } from '../p2p/host';
import { P2PService } from '../p2p/service';
import { assertNotOlder } from '../update/updater';

// Points faibles de l'audit du 21/12/2026 (F1 à F9).
interface Testnet { createNode(): DHT; destroy(): Promise<void> }
let tn: Testnet;
let mc: net.Server;
before(async () => {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  tn = await (require('hyperdht/testnet') as (n: number) => Promise<Testnet>)(4);
  mc = net.createServer((s) => { s.on('error', () => undefined); s.resume(); });
  await new Promise<void>((r) => mc.listen(0, '127.0.0.1', r));
});
after(async () => {
  mc.close();
  await tn.destroy();
});
const tmp = (p: string) => fsp.mkdtemp(path.join(os.tmpdir(), p));

test('F1 : le chat ne peut pas imiter une arrivée, un départ ou une alerte anti-triche', () => {
  const H = '[12:00:00] [Server thread/INFO]: ';
  for (const chat of ['<Pirate> ]: Notch joined the game', '<Pirate> [x]: Notch joined the game', '[Not Secure] <Pirate> [a] [b]: Notch joined the game', '* Pirate ]: Notch joined the game', 'Pirate: ]: Notch joined the game']) {
    assert.equal(PLAYER_JOINED.exec(H + chat), null, chat);
    assert.equal(PLAYER_LEFT.exec(H + chat.replace('joined', 'left')), null, chat);
  }
  assert.equal(PLAYER_JOINED.exec('[12:00:00 INFO]: Steve joined the game')?.[1], 'Steve');
  assert.equal(PLAYER_LEFT.exec(`${H}Steve left the game`)?.[1], 'Steve');
  for (const chat of ['<Pirate> grim Notch failed Reach', '<Grim> Notch failed Reach', 'Pirate: [GrimAC] Notch failed Reach (x3)']) assert.equal(parseGrimAlert(H + chat), null, chat);
  assert.deepEqual(parseGrimAlert('[12:00:00 INFO]: Grim » Steve failed Reach (x3) 3.2'), { player: 'Steve', check: 'Reach' });
  assert.deepEqual(parseGrimAlert('[12:00:00 INFO]: [GrimAC] Steve failed Timer (x5)'), { player: 'Steve', check: 'Timer' });
});

test('F2 : « ne plus accepter de nouveaux joueurs » survit au redémarrage', async () => {
  const dir = await tmp('lc-acc-');
  const mk = () => new P2PService(dir, { encrypt: (s) => Buffer.from(s), decrypt: (b) => b.toString() }, () => undefined);
  await mk().setAccepting('srv', false);
  assert.equal((await mk().info('srv', 'S')).accepting, false);
  const s = mk();
  (s as unknown as { dht: DHT }).dht = tn.createNode();
  await s.start('srv', 1, 'S');
  assert.equal((s as unknown as { hosts: Map<string, P2PHost> }).hosts.get('srv')!.accepting, false);
  await s.stopAll();
  await mk().prune(new Set());
  assert.deepEqual(await fsp.readdir(dir), [], 'réglage effacé avec le serveur');
});

const host = (extra: { code?: string; known?: string[]; accepting?: boolean } = {}, keyPair = DHT.keyPair()) =>
  new P2PHost({ dht: tn.createNode(), keyPair, code: extra.code ?? 'AB12-CD34', mcPort: (mc.address() as net.AddressInfo).port, serverName: 'S', banned: new Set(), known: extra.known, accepting: extra.accepting, log: () => undefined });
const guest = (seed?: Buffer) => {
  const g = new P2PGuest('T', () => undefined, seed);
  (g as unknown as { dht: DHT }).dht = tn.createNode();
  return g;
};
const close = async (h: P2PHost) => {
  await h.stop();
  await (h as unknown as { o: { dht: DHT } }).o.dht.destroy();
};

test('F2 : fermé aux nouveaux, un appareil déjà venu passe, un inconnu non', async () => {
  const kp = DHT.keyPair();
  const seed = Buffer.alloc(32, 5);
  const h = host({}, kp);
  let known: string[] = [];
  h.on('known', (k: string[]) => (known = k));
  await h.start();
  const a = guest(seed);
  await a.join('AB12-CD34', h.publicKeyHex, 0);
  await a.destroy();
  await close(h);
  const h2 = host({ known, accepting: false }, kp);
  await h2.start();
  const friend = guest(seed);
  assert.equal((await friend.join('AB12-CD34', h2.publicKeyHex, 0)).state, 'connected');
  const stranger = guest();
  await assert.rejects(stranger.join('AB12-CD34', h2.publicKeyHex, 0));
  await friend.destroy();
  await stranger.destroy();
  await close(h2);
});

test('F4 : des connexions muettes n\'empêchent pas un nouvel ami d\'entrer', async () => {
  const h = host();
  await h.start();
  const node = tn.createNode();
  const mute = Array.from({ length: 40 }, () => {
    const s = node.connect(Buffer.from(h.publicKeyHex, 'hex'), { keyPair: DHT.keyPair() });
    s.on('error', () => undefined);
    return s;
  });
  const x = h as unknown as { strangers: Set<unknown>; pausedUntil: number };
  for (let i = 0; i < 100 && x.strangers.size < 32; i++) await new Promise((r) => setTimeout(r, 50));
  assert.equal(x.strangers.size, 32, 'toutes les places d\'inconnus sont prises');
  const g = guest();
  assert.equal((await g.join('AB12-CD34', h.publicKeyHex, 0)).state, 'connected');
  assert.equal(x.pausedUntil, 0, 'des connexions coupées ne sont pas des mauvais codes');
  for (const s of mute) s.destroy();
  await g.destroy();
  await node.destroy();
  await close(h);
});

test('F4 : réserve pleine, la plus ancienne connexion inutilisée laisse sa place', () => {
  const h = host() as unknown as { streams: Map<string, Set<unknown>>; idle: Set<unknown>; streamsFull(): boolean };
  const mk = () => ({ destroyed: false, destroy() { this.destroyed = true; } });
  const all = Array.from({ length: 64 }, mk);
  h.streams.set('x', new Set(all));
  assert.equal(h.streamsFull(), true, 'toutes en jeu : refus');
  h.idle.add(all[3]);
  h.idle.add(all[7]);
  assert.equal(h.streamsFull(), false);
  assert.deepEqual([all[3]!.destroyed, all[7]!.destroyed], [true, false]);
});

test('F8 : Java, tout fichier modifié ou ajouté déclenche une réinstallation', async () => {
  const root = await tmp('lc-java-');
  const dir = path.join(root, 'java-21');
  const exe = path.join('jre', 'bin', 'java.exe');
  const sha = (s: string) => createHash('sha256').update(s).digest('hex');
  const reset = async (full: boolean) => {
    await fsp.rm(dir, { recursive: true, force: true });
    for (const [f, c] of Object.entries({ [exe]: 'java', 'jre/lib/net.dll': 'net', 'jre/lib/modules': 'mod' })) {
      await fsp.mkdir(path.dirname(path.join(dir, f)), { recursive: true });
      await fsp.writeFile(path.join(dir, f), c);
    }
    await fsp.writeFile(path.join(dir, 'runtime.json'), JSON.stringify({ requested: 21, major: 21, release: 'x', sha256: 'x', javaExe: exe, files: { 'jre/bin/java.exe': sha('java'), ...(full ? { 'jre/lib/net.dll': sha('net'), 'jre/lib/modules': sha('mod') } : {}) }, ...(full ? { full } : {}) }));
  };
  let alerts = 0;
  const j = new JavaManager(root, () => alerts++);
  await reset(false); // installé par une ancienne version : liste complétée, pas de fausse alerte
  assert.ok(await j.installedPath(21));
  assert.equal(Object.keys((JSON.parse(await fsp.readFile(path.join(dir, 'runtime.json'), 'utf8')) as { files: object }).files).length, 3);
  assert.ok(await j.installedPath(21));
  await fsp.writeFile(path.join(dir, 'jre', 'lib', 'net.dll'), 'PIEGE');
  assert.equal(await j.installedPath(21), null);
  await reset(true);
  await fsp.writeFile(path.join(dir, 'jre', 'bin', 'version.dll'), 'PIEGE');
  assert.equal(await j.installedPath(21), null);
  assert.equal(alerts, 2);
  assert.ok(!fs.existsSync(dir));
});

test('F8 : mise à jour, une publication plus ancienne que la dernière vue est refusée', () => {
  assert.equal(assertNotOlder(null, '1.2.8'), '1.2.8');
  assert.equal(assertNotOlder('1.2.8', '1.2.8'), '1.2.8');
  assert.equal(assertNotOlder('1.2.8', '1.3.0'), '1.3.0');
  assert.equal(assertNotOlder('illisible', '1.2.8'), '1.2.8');
  assert.throws(() => assertNotOlder('1.2.8', '1.2.7'));
});

test('F9 : programmes reconnus à leur contenu', async () => {
  const dir = await tmp('lc-prog-');
  const is = async (b: Buffer | string) => {
    const f = path.join(dir, 'x');
    await fsp.writeFile(f, b);
    return isProgram(f);
  };
  for (const bad of [Buffer.from('\x7fELF\x02', 'latin1'), 'MZ\x90\0', '#!/bin/sh\n']) assert.equal(await is(bad), true);
  for (const ok of ['PK\x03\x04', '{"a":1}', '# config\n', '', 'x', Buffer.from([0xca, 0xfe, 0xba, 0xbe])]) assert.equal(await is(ok), false);
});
