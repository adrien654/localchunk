import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { rmrf } from '../core/fsSafe';
import { applyProperties, Properties, readProperties, secureDefaults } from '../core/properties';
import { P2PHost } from '../p2p/host';

const ROOT = path.resolve(__dirname, '..', '..', '..');

test('paquet Client : tous les modules chargés sont inclus', () => {
  const files = (JSON.parse(fs.readFileSync(path.join(ROOT, 'electron-builder.client.json'), 'utf8')) as { files: string[] }).files.filter((f) => f.startsWith('dist/'));
  const included = (rel: string) => files.some((f) => (f.includes('**') ? rel.startsWith(f.slice(0, f.indexOf('**'))) : f === rel));
  const seen = new Set<string>();
  const missing: string[] = [];
  const walk = (file: string): void => {
    if (seen.has(file)) return;
    seen.add(file);
    const rel = path.relative(ROOT, file).replace(/\\/g, '/');
    if (!included(rel)) missing.push(rel);
    for (const m of fs.readFileSync(file, 'utf8').matchAll(/(?:require|import)\(\s*["'](\.{1,2}\/[^"']+)["']\s*\)/g)) {
      const base = path.resolve(path.dirname(file), m[1]!);
      const hit = [base, `${base}.js`, path.join(base, 'index.js')].find((p) => p.endsWith('.js') && fs.existsSync(p));
      if (hit) walk(hit);
    }
  };
  walk(path.join(ROOT, 'dist', 'client', 'main.js'));
  assert.ok(seen.size > 5);
  assert.deepEqual(missing, []);
});

test('server.properties : stable après de nombreux démarrages, ordre et commentaires conservés', () => {
  let text = '#Minecraft\nmotd=Salut\nserver-ip=\nserver-port=1\nmax-players=20\n';
  const start = () => {
    const p = new Properties(text);
    for (const [k, v] of Object.entries(secureDefaults(25565, 'p2p'))) p.set(k, v);
    text = p.toString();
  };
  start();
  const once = text;
  for (let i = 0; i < 20; i++) start();
  assert.equal(text, once);
  assert.match(text, /^#Minecraft\nmotd=Salut\nserver-ip=127\.0\.0\.1\nserver-port=25565\nmax-players=20\n/);
});

test('server.properties : une continuation en fin de fichier n\'avale pas un réglage de sécurité', () => {
  const p = new Properties('motd=abc\\');
  p.set('online-mode', 'true');
  assert.equal(new Properties(p.toString()).get('online-mode'), 'true');
});

test('server.properties : ligne illisible par Java, lecture possible mais démarrage refusé', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-props-'));
  try {
    await fsp.writeFile(path.join(dir, 'server.properties'), 'white-list=true\npack=C:\\users\\x\n');
    assert.equal((await readProperties(dir)).get('white-list'), 'true');
    await assert.rejects(applyProperties(dir, { 'online-mode': 'true' }), /server\.properties/);
    // « \\u » échappé (vrai antislash) et commentaires : valides.
    assert.equal(new Properties('a=C:\\\\users\n# \\u\nb=\\u00e9\n').malformed(), null);
  } finally {
    await rmrf(dir);
  }
});

test('P2P : changer d\'identité ne contourne pas la limite, les joueurs connus passent toujours', () => {
  const host = new P2PHost({ log: () => undefined } as unknown as ConstructorParameters<typeof P2PHost>[0]);
  const h = host as unknown as { failed(k: string, why: string): void; isBlocked(k: string): boolean; known: Set<string> };
  let warned = 0;
  host.on('warn', () => warned++);
  h.known.add('ami');
  for (let i = 0; i < 599; i++) h.failed(`pirate-${i}`, 'test');
  assert.equal(h.isBlocked('nouveau'), false);
  h.failed('pirate-599', 'test');
  assert.equal(h.isBlocked('nouveau'), true);
  assert.equal(h.isBlocked('ami'), false);
  assert.equal(warned, 1);
});
