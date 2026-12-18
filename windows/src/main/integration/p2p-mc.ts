/**
 * Test réel : serveur Minecraft (créé par le test d'intégration) en mode P2P + invité, puis
 * requête de statut Minecraft (protocole officiel « Server List Ping ») À TRAVERS le tunnel P2P.
 * Usage : node dist/main/integration/p2p-mc.js <dossier-jetable-du-test-run>
 */
import * as net from 'node:net';
import * as path from 'node:path';
import DHT from 'hyperdht';
import { ServerManager } from '../core/manager';
import { rmrf } from '../core/fsSafe';
import { P2PHost } from '../p2p/host';
import { P2PGuest } from '../p2p/guest';
import { generateCode } from '../p2p/protocol';

const varint = (n: number) => {
  const b: number[] = [];
  do {
    let x = n & 0x7f;
    n >>>= 7;
    if (n) x |= 0x80;
    b.push(x);
  } while (n);
  return Buffer.from(b);
};
const packet = (id: number, body: Buffer) => {
  const d = Buffer.concat([varint(id), body]);
  return Buffer.concat([varint(d.length), d]);
};

function statusPing(port: number, host = '127.0.0.1'): Promise<string> {
  return new Promise((resolve, reject) => {
    const s = net.connect(port, host, () => {
      const host = Buffer.from('localhost');
      const hs = Buffer.concat([varint(767), varint(host.length), host, Buffer.from([port >> 8, port & 0xff]), varint(1)]);
      s.write(packet(0, hs));
      s.write(packet(0, Buffer.alloc(0)));
    });
    let buf = Buffer.alloc(0);
    s.on('data', (d) => {
      buf = Buffer.concat([buf, d as Buffer]);
      const i = buf.indexOf('{');
      const j = buf.lastIndexOf('}');
      if (i >= 0 && j > i) {
        try {
          const json = JSON.parse(buf.subarray(i, j + 1).toString('utf8')) as { version?: { name?: string }; players?: { max?: number } };
          s.destroy();
          resolve(`version=${json.version?.name} max=${json.players?.max}`);
        } catch {
          /* incomplet */
        }
      }
    });
    s.on('error', reject);
    setTimeout(() => reject(new Error('timeout ping')), 30_000);
  });
}

async function main(): Promise<void> {
  const root = process.argv[2]!;
  const m = new ServerManager(
    { dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') },
    { trash: (p) => rmrf(p), log: () => undefined },
  );
  await m.load();
  const srv = m.list().find((s) => s.type === 'purpur') ?? m.list()[0]!;
  await m.setNetwork(srv.id, 'p2p');
  await m.start(srv.id, true);
  for (let i = 0; i < 600 && m.view(srv.id).status !== 'running'; i++) await new Promise((r) => setTimeout(r, 500));
  console.log(`serveur ${srv.type} ${srv.mcVersion} : ${m.view(srv.id).status}, port ${srv.port}`);
  const props = await import('node:fs/promises').then((f) => f.readFile(path.join(srv.dir, 'server.properties'), 'utf8'));
  console.log('server-ip=127.0.0.1 (pas exposé sur le Wi-Fi) :', props.includes('server-ip=127.0.0.1') ? 'OK' : 'KO');

  const dht = new DHT();
  const code = generateCode();
  const host = new P2PHost({ dht, keyPair: DHT.keyPair(), code, mcPort: srv.port, serverName: srv.name, banned: new Set(), log: () => undefined });
  await host.start();
  const g = new P2PGuest('Testeur', () => undefined);
  const v = await g.join(code, null, 25565);
  console.log(`invité connecté par code, port local ${v.localPort}`);
  console.log('ping Minecraft via P2P :', await statusPing(v.localPort!));
  console.log('ping 2 via ::1 (IPv6) :', await statusPing(v.localPort!, '::1'));
  console.log('test intégré du client :', JSON.stringify(await g.probe()));
  await new Promise((r) => setTimeout(r, 1500));
  console.log('état affiché 1,5 s après :', JSON.stringify(g.getView().mc));
  await g.destroy();
  await host.stop();
  await dht.destroy();
  await m.stop(srv.id);
  for (let i = 0; i < 120 && m.view(srv.id).status !== 'stopped'; i++) await new Promise((r) => setTimeout(r, 500));
  console.log('serveur arrêté :', m.view(srv.id).status);
}
main().then(() => process.exit(0), (e) => {
  console.error('ÉCHEC', e);
  process.exit(1);
});
