import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { backupAppConfig } from '../core/appConfig';
import { rmrf } from '../core/fsSafe';
import { ServerManager, type ManagerHooks } from '../core/manager';
import { readZipEntryText } from '../core/zip';

const TOKEN = 'JetonSecret_' + 'z'.repeat(56);
const URL_ = `https://discord.com/api/webhooks/123456789012345678/${TOKEN}`;
const ID = '11111111-2222-4333-8444-555555555555';
// Faux chiffrement réversible ; « pc » simule la clé propre à chaque ordinateur.
const box = (pc: string): Pick<ManagerHooks, 'seal' | 'unseal'> => ({
  seal: (s) => Buffer.from(`${pc}|${s}`).reverse().toString('base64'),
  unseal: (s) => {
    const t = Buffer.from(s, 'base64').reverse().toString();
    if (!t.startsWith(`${pc}|`)) throw new Error('autre PC');
    return t.slice(pc.length + 1);
  },
});

async function setup(url: string) {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-webhook-'));
  const paths = { dataDir: path.join(root, 'data'), serversRoot: path.join(root, 'serveurs'), backupsRoot: path.join(root, 'backups') };
  const dir = path.join(paths.serversRoot, 'a');
  await fsp.mkdir(dir, { recursive: true });
  await fsp.mkdir(paths.dataDir, { recursive: true });
  const file = path.join(paths.dataDir, 'servers.json');
  await fsp.writeFile(file, JSON.stringify([{ id: ID, name: 'A', type: 'paper', mcVersion: '1.21', loaderVersion: null, javaMajor: 21, ramMb: 2048, port: 25565, dir, network: 'lan', firewall: null, eulaAcceptedAt: null, createdAt: '2026-01-01T00:00:00.000Z', launch: null, discord: { url, players: true, status: false } }]));
  const open = async (pc: string) => {
    const m = new ServerManager(paths, { trash: rmrf, log: () => undefined, ...box(pc) });
    await m.load();
    return m;
  };
  return { root, paths, file, open };
}

test('webhook : une adresse en clair est chiffrée au chargement, et reste utilisable', async () => {
  const { root, paths, file, open } = await setup(URL_);
  try {
    await open('pc1');
    const disk = await fsp.readFile(file, 'utf8');
    assert.ok(!disk.includes(TOKEN) && !disk.includes('api/webhooks'), 'jeton en clair dans servers.json');
    const m = await open('pc1');
    assert.equal(m.get(ID).discord?.url, URL_);
    assert.equal(m.get(ID).discord?.status, false);
    assert.ok(!JSON.stringify(m.view(ID)).includes(TOKEN), 'jeton envoyé à l\'interface');
    const zip = await backupAppConfig(paths.dataDir, path.join(root, 'cfg'), '1.0.0');
    const saved = (await readZipEntryText(zip!, 'servers.json'))!;
    assert.ok(!saved.includes(TOKEN), 'jeton en clair dans la sauvegarde');
    assert.equal(JSON.parse(saved)[0].discord, undefined);
  } finally {
    await rmrf(root);
  }
});

test('webhook : configuration copiée sur un autre PC, le webhook illisible est retiré sans erreur', async () => {
  const { root, open } = await setup(URL_);
  try {
    await open('pc1');
    assert.equal((await open('pc2')).get(ID).discord, undefined);
  } finally {
    await rmrf(root);
  }
});
