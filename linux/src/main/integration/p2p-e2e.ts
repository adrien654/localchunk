/** Test réel P2P (DHT public) : hôte + invité sur ce PC. Usage : node dist/main/integration/p2p-e2e.js */
import * as net from 'node:net';
import DHT from 'hyperdht';
import { P2PHost } from '../p2p/host';
import { P2PGuest } from '../p2p/guest';
import { generateCode, makeLink, parseInvite } from '../p2p/protocol';

/** Premier paquet Minecraft (« handshake », état 2) : exigé par l'hôte avant de relier au serveur. */
const HS = Buffer.from([0x10, 0, 0xff, 0x05, 9, ...Buffer.from('localhost'), 0x63, 0xdd, 2]).toString('latin1');

async function roundtrip(port: number, text: string): Promise<string> {
  const msg = HS + text;
  return new Promise((resolve, reject) => {
    const c = net.connect(port, '127.0.0.1', () => c.write(msg, 'latin1'));
    let got = '';
    c.on('data', (d) => {
      got += d.toString('latin1');
      if (got.length >= msg.length) {
        c.end();
        resolve(got.slice(HS.length));
      }
    });
    c.on('error', reject);
    setTimeout(() => reject(new Error('timeout echo')), 30_000);
  });
}

async function main(): Promise<void> {
  const echo = net.createServer((s) => s.pipe(s)).listen(0, '127.0.0.1');
  await new Promise((r) => echo.once('listening', r));
  const mcPort = (echo.address() as net.AddressInfo).port;
  const dht = new DHT();
  await dht.ready();
  const code = generateCode();
  const host = new P2PHost({ dht, keyPair: DHT.keyPair(), code, mcPort, serverName: 'Test', banned: new Set(), log: (m) => console.log('[host]', m) });
  let t = Date.now();
  await host.start();
  console.log(`hôte prêt en ${Date.now() - t} ms, code ${code}`);
  const log = (m: string) => console.log('[guest]', m);

  // 1) mauvais code
  const bad = new P2PGuest('Bad', log);
  const wrong = code[0] === 'A' ? `B${code.slice(1)}` : `A${code.slice(1)}`;
  await bad.join(wrong, host.publicKeyHex, 0).then(() => console.log('ÉCHEC: mauvais code accepté'), (e) => console.log('OK mauvais code refusé :', e.message));
  await bad.destroy();

  // 2) par lien (clé épinglée)
  const inv = parseInvite(makeLink(host.publicKeyHex, code, 'Test'))!;
  const g = new P2PGuest('Alice', log);
  t = Date.now();
  const v = await g.join(inv.code, inv.serverKey, 0);
  console.log(`OK lien : connecté en ${Date.now() - t} ms, port ${v.localPort}, nom ${v.serverName}`);
  t = Date.now();
  console.log('echo 1 :', (await roundtrip(v.localPort!, 'hello-minecraft')) === 'hello-minecraft' ? 'OK' : 'KO', `${Date.now() - t} ms`);
  await new Promise((r) => setTimeout(r, 1500));
  t = Date.now();
  console.log('echo 2 (réserve) :', (await roundtrip(v.localPort!, 'x'.repeat(200000))).length === 200000 ? 'OK' : 'KO', `${Date.now() - t} ms`);
  console.log('pairs vus par l\'hôte :', JSON.stringify(host.peers().map((p) => [p.short, p.name, p.streams])));
  await g.destroy();

  // 3) par code seul (recherche DHT)
  const g2 = new P2PGuest('Bob', log);
  t = Date.now();
  const v2 = await g2.join(code, null, 0);
  console.log(`OK code seul : connecté en ${Date.now() - t} ms`);
  console.log('echo 3 :', (await roundtrip(v2.localPort!, 'abc')) === 'abc' ? 'OK' : 'KO');
  await g2.destroy();
  await host.stop();
  await dht.destroy();
  echo.close();
}
main().then(() => process.exit(0), (e) => {
  console.error('ÉCHEC', e);
  process.exit(1);
});
