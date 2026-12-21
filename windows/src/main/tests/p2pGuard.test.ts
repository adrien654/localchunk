/** Attaques simulées sur un mini réseau P2P local (aucun accès Internet). */
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import * as fsp from 'node:fs/promises';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import DHT from 'hyperdht';
import { rmrf } from '../core/fsSafe';
import { jvmGuard, needsLog4jConfig } from '../core/jvmGuard';
import { Bucket, checkHandshake } from '../p2p/gate';
import { P2PGuest } from '../p2p/guest';
import { P2PHost } from '../p2p/host';
import { P2PService } from '../p2p/service';

interface Testnet {
  createNode(): DHT;
  destroy(): Promise<void>;
}
const HS = Buffer.from([0x10, 0, 0xff, 0x05, 9, ...Buffer.from('localhost'), 0x63, 0xdd, 2]);
const CODE = 'AB12-CD34';
let tn: Testnet;
let echo: net.Server;
let received = 0;
let mcPort = 0;

before(async () => {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  tn = await (require('hyperdht/testnet') as (n: number) => Promise<Testnet>)(4);
  echo = net.createServer((s) => {
    s.on('error', () => undefined);
    s.on('data', (d) => {
      received += d.length;
      s.write(d);
    });
  });
  await new Promise<void>((r) => echo.listen(0, '127.0.0.1', r));
  mcPort = (echo.address() as net.AddressInfo).port;
});
after(async () => {
  echo.close();
  await tn.destroy();
});

function newHost(name: string, extra: { known?: string[]; code?: string } = {}): P2PHost {
  return new P2PHost({ dht: tn.createNode(), keyPair: DHT.keyPair(), code: extra.code ?? CODE, mcPort, serverName: name, banned: new Set(), known: extra.known, log: () => undefined });
}
function newGuest(seed?: Buffer): P2PGuest {
  const g = new P2PGuest('Test', () => undefined, seed);
  (g as unknown as { dht: DHT }).dht = tn.createNode();
  return g;
}
async function closeHost(h: P2PHost): Promise<void> {
  await h.stop();
  await (h as unknown as { o: { dht: DHT } }).o.dht.destroy();
}
/** Envoie des octets dans le tunnel et renvoie ce qui revient (vide si la connexion est coupée). */
function talk(port: number, data: Buffer): Promise<Buffer> {
  return new Promise((resolve) => {
    let got = Buffer.alloc(0);
    const c = net.connect(port, '127.0.0.1', () => c.write(data));
    const end = () => {
      clearTimeout(t);
      c.destroy();
      resolve(got);
    };
    const t = setTimeout(end, 5000);
    c.on('data', (d: Buffer) => {
      got = Buffer.concat([got, d]);
      if (got.length >= data.length) end();
    });
    c.on('close', end);
    c.on('error', end);
  });
}

test('P2P : code seul, un invité malveillant qui imite l\'hôte est détecté ; le lien mène au vrai serveur', async () => {
  const real = newHost('Vrai');
  const fake = newHost('Faux');
  await real.start();
  await fake.start();
  const g = newGuest();
  await assert.rejects(g.join(CODE, null, 0), /Plusieurs serveurs/);
  const v = await g.join(CODE, real.publicKeyHex, 0);
  assert.equal(v.serverName, 'Vrai');
  assert.equal(v.pinned, true);
  await g.destroy();
  await closeHost(fake);
  const g2 = newGuest();
  const v2 = await g2.join(CODE, null, 0);
  assert.equal(v2.serverName, 'Vrai');
  assert.equal(v2.pinned, false);
  await g2.destroy();
  await closeHost(real);
});

test('P2P : seul le protocole Minecraft atteint le serveur de l\'hôte', async () => {
  const h = newHost('S');
  await h.start();
  const g = newGuest();
  const v = await g.join(CODE, h.publicKeyHex, 0);
  await new Promise((r) => setTimeout(r, 300));
  received = 0;
  assert.equal((await talk(v.localPort!, Buffer.from('GET /admin HTTP/1.1\r\nHost: localhost\r\n\r\n'))).length, 0);
  assert.equal(received, 0, 'aucun octet transmis au PC');
  const msg = Buffer.concat([HS, Buffer.alloc(300_000, 7)]);
  assert.deepEqual(await talk(v.localPort!, msg), msg);
  await g.destroy();
  await closeHost(h);
});

test('P2P : un joueur déjà venu passe pendant une attaque, même après un redémarrage de l\'hôte', async () => {
  const seed = Buffer.alloc(32, 9);
  const h = newHost('S');
  let known: string[] = [];
  h.on('known', (k: string[]) => (known = k));
  await h.start();
  const g = newGuest(seed);
  await g.join(CODE, h.publicKeyHex, 0);
  assert.equal(known.length, 1);
  await g.destroy();
  await closeHost(h);

  const h2 = new P2PHost({ dht: tn.createNode(), keyPair: (h as unknown as { o: { keyPair: ReturnType<typeof DHT.keyPair> } }).o.keyPair, code: CODE, mcPort, serverName: 'S', banned: new Set(), known, log: () => undefined });
  await h2.start();
  const x = h2 as unknown as { failed(k: string, why: string): void; known: Set<string> };
  for (let i = 0; i < 600; i++) x.failed(`pirate-${i}`, 'test');
  const stranger = newGuest();
  await assert.rejects(stranger.join(CODE, h2.publicKeyHex, 0));
  const friend = newGuest(seed);
  assert.equal((await friend.join(CODE, h2.publicKeyHex, 0)).state, 'connected');
  h2.setBanned(known[0]!, true);
  assert.equal(x.known.size, 0);
  assert.equal(known.length, 1);
  await friend.destroy();
  await stranger.destroy();
  await closeHost(h2);
});

test('P2P : trop de connexions ouvertes par le même invité', () => {
  const h = new P2PHost({ log: () => undefined } as unknown as ConstructorParameters<typeof P2PHost>[0]) as unknown as { tooManyOpens(k: string): boolean };
  for (let i = 0; i < 60; i++) assert.equal(h.tooManyOpens('a'), false);
  assert.equal(h.tooManyOpens('a'), true);
  assert.equal(h.tooManyOpens('b'), false);
});

test('P2P : appareils connus effacés avec un nouveau code, un bannissement ou la suppression du serveur', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-p2p-'));
  try {
    const s = new P2PService(dir, { encrypt: (x) => Buffer.from(x), decrypt: (b) => b.toString() }, () => undefined);
    const file = path.join(dir, 'srv.known.json');
    const [a, b] = ['a'.repeat(64), 'b'.repeat(64)];
    await fsp.writeFile(file, JSON.stringify([a, b]));
    await s.ban('srv', a!, true);
    assert.deepEqual(JSON.parse(await fsp.readFile(file, 'utf8')), [b]);
    await s.regenerate('srv', 1, 'x');
    await assert.rejects(fsp.stat(file));
    await fsp.writeFile(file, JSON.stringify([b]));
    await s.prune(new Set());
    assert.deepEqual(await fsp.readdir(dir), []);
  } finally {
    await rmrf(dir);
  }
});

test('Filtre Minecraft : paquets valides, incomplets, et tout le reste', () => {
  assert.equal(checkHandshake(HS), 'ok');
  for (let i = 0; i < HS.length; i++) assert.equal(checkHandshake(HS.subarray(0, i)), 'more', String(i));
  assert.equal(checkHandshake(Buffer.concat([HS, Buffer.from('suite')])), 'ok');
  assert.equal(checkHandshake(Buffer.from([0xfe, 1])), 'ok');
  // Forge ajoute un marqueur à l'adresse.
  const forge = Buffer.from('localhost\0FML3\0');
  const body = Buffer.concat([Buffer.from([0, 0xff, 0x05, forge.length]), forge, Buffer.from([0x63, 0xdd, 2])]);
  assert.equal(checkHandshake(Buffer.concat([Buffer.from([body.length]), body])), 'ok');
  for (const bad of ['GET / HTTP/1.1\r\n\r\n', 'SSH-2.0-OpenSSH_9.6\r\n', '\x16\x03\x01\x02\x00\x01', '\x00\x00\x00\x00', '\xff\xff\xff\xff\xff\xff']) {
    assert.equal(checkHandshake(Buffer.from(bad, 'latin1')), 'bad', JSON.stringify(bad));
  }
});

test('Débit : normal sans attente, excès ralenti', () => {
  const b = new Bucket(1000, 5000);
  const now = Date.now();
  assert.equal(b.take(4000, now), 0);
  assert.equal(b.take(3000, now), 2000);
  assert.equal(b.take(1000, now + 10_000), 0);
});

test('Java : protections contre Log4Shell selon la version de Minecraft', async () => {
  assert.equal(needsLog4jConfig('vanilla', '1.16.5'), 'nolookups');
  assert.equal(needsLog4jConfig('fabric', '1.14'), 'nolookups');
  assert.equal(needsLog4jConfig('vanilla', '1.7.10'), 'filter');
  for (const [t, v] of [['vanilla', '1.17'], ['vanilla', '1.21.4'], ['vanilla', '26.1'], ['vanilla', '1.6.4'], ['paper', '1.16.5']] as const) assert.equal(needsLog4jConfig(t, v), null, `${t} ${v}`);
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc guard-'));
  try {
    const a = await jvmGuard('vanilla', '1.16.5', dir);
    assert.ok(a.includes('-Djdk.jndi.object.factoriesFilter=!*'));
    const conf = a.find((x) => x.startsWith('-Dlog4j.configurationFile=file:///'))!;
    assert.ok(conf && !conf.includes(' '));
    assert.match(await fsp.readFile(path.join(dir, 'log4j2-nolookups.xml'), 'utf8'), /%msg\{nolookups\}/);
    await jvmGuard('vanilla', '1.8.9', dir);
    assert.match(await fsp.readFile(path.join(dir, 'log4j2-filter.xml'), 'utf8'), /regex="\(\?s\)\.\*\\\$\\\{\[\^\}\]\*\\\}\.\*"/);
  } finally {
    await rmrf(dir);
  }
});
