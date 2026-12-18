/**
 * Test d'intégration RÉEL, sur des mondes jetables (dossier temporaire passé en argument).
 * Pour chaque type : création (téléchargements vérifiés + Java) → démarrage → seed lue →
 * backup À CHAUD → arrêt → destruction du monde → restauration → redémarrage → même seed.
 *
 * Usage : node dist/main/integration/run.js <dossier-jetable> <type:version[:loader]> ...
 */
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import type { ServerType } from '../../shared/types';
import { ServerManager } from '../core/manager';
import { rmrf } from '../core/fsSafe';

const [root, ...specs] = process.argv.slice(2);
if (!root || specs.length === 0) {
  console.error('usage: run.js <dossier-jetable> <type:version[:loader]>...');
  process.exit(2);
}

function waitStatus(m: ServerManager, id: string, wanted: string[], timeoutMs: number): Promise<string> {
  return new Promise((resolve, reject) => {
    const check = () => {
      const st = m.view(id).status;
      if (wanted.includes(st)) {
        cleanup();
        resolve(st);
      }
    };
    const timer = setTimeout(() => {
      cleanup();
      reject(new Error(`délai dépassé en attendant ${wanted.join('/')} (statut ${m.view(id).status})`));
    }, timeoutMs);
    const cleanup = () => {
      clearTimeout(timer);
      m.off('changed', check);
    };
    m.on('changed', check);
    check();
  });
}

async function readSeed(m: ServerManager, id: string): Promise<string> {
  const before = m.getLogs(id).length;
  m.sendCommand(id, 'seed');
  for (let i = 0; i < 50; i++) {
    await new Promise((r) => setTimeout(r, 200));
    const lines = m.getLogs(id).slice(before - 1);
    for (const l of lines) {
      const s = /Seed: \[(-?\d+)\]/.exec(l.text);
      if (s) return s[1]!;
    }
  }
  throw new Error('seed introuvable dans la console');
}

async function main(): Promise<void> {
  await fsp.mkdir(root!, { recursive: true });
  const m = new ServerManager(
    { dataDir: path.join(root!, 'data'), serversRoot: path.join(root!, 'serveurs'), backupsRoot: path.join(root!, 'backups') },
    { trash: (p) => rmrf(p), log: (s) => console.log(`[app] ${s}`) },
  );
  await m.load();
  let lastProgress = '';
  m.on('progress', (p: { step: string }) => {
    if (p.step !== lastProgress) console.log(`  … ${p.step}`);
    lastProgress = p.step;
  });
  m.on('line', (l: { stream: string; text: string }) => {
    if (l.stream === 'app' || /ERROR|Exception|FATAL/.test(l.text)) console.log(`  [${l.stream}] ${l.text.slice(0, 300)}`);
  });

  const results: string[] = [];
  for (const spec of specs) {
    const [type, mc, loader] = spec.split(':') as [ServerType, string, string | undefined];
    const t0 = Date.now();
    console.log(`\n=== ${spec} ===`);
    let id: string | null = null;
    try {
      const v = await m.create({ name: `Test ${type}`, type, mcVersion: mc, loaderVersion: loader ?? null, ramMb: 2048, acceptEula: true });
      id = v.id;
      // test en mode « ce PC uniquement » (le défaut est le Wi-Fi depuis la v0.4 ; évite la fenêtre UAC du pare-feu).
      await m.setNetwork(id, 'localhost');
      console.log(`  créé : ${v.type} ${v.mcVersion} loader=${v.loaderVersion} java=${v.javaMajor} port=${v.port} lancement=${JSON.stringify(v.launch)}`);

      await m.start(id, true);
      await waitStatus(m, id, ['running', 'crashed'], 10 * 60_000);
      if (m.view(id).status !== 'running') throw new Error('le serveur n\'a pas démarré');
      const props = await fsp.readFile(path.join(v.dir, 'server.properties'), 'utf8');
      for (const must of ['enable-rcon=false', 'enable-query=false', 'online-mode=true', 'white-list=true', 'enforce-whitelist=true', 'enable-command-block=false', 'server-ip=127.0.0.1']) {
        if (!props.includes(must)) throw new Error(`server.properties : ${must} manquant`);
      }
      const seed1 = await readSeed(m, id);
      console.log(`  démarré, seed=${seed1}`);

      const bk = await m.backupNow(id, 'test intégration');
      console.log(`  backup à chaud : ${bk.fileCount} fichiers, ${(bk.sizeBytes / 1e6).toFixed(1)} Mo, hot=${bk.hot}`);
      if (!bk.hot) throw new Error('le backup aurait dû être à chaud');
      const ver = await m.verifyBackup(id, bk.id);
      if (!ver.ok) throw new Error(`vérification : ${ver.message}`);
      // save-on doit avoir été rétabli
      const logs = m.getLogs(id).map((l) => l.text).join('\n');
      if (!/Automatic saving is now enabled|Saving is now enabled|save-on/i.test(logs)) console.log('  (attention : confirmation save-on non trouvée dans les logs)');

      await m.stop(id);
      if (m.view(id).status !== 'stopped') throw new Error(`statut après arrêt : ${m.view(id).status}`);

      // Destruction du monde + fichier parasite
      await rmrf(path.join(v.dir, 'world'));
      await fsp.writeFile(path.join(v.dir, 'parasite.txt'), 'x');

      await m.restore(id, bk.id);
      const after = await fsp.readdir(v.dir);
      if (after.includes('parasite.txt')) throw new Error('fichier parasite toujours présent après restauration');
      const list = await m.backups.list(id);
      if (!list.some((b) => b.kind === 'before-restore')) throw new Error('pas de backup « avant restauration »');

      await m.start(id, true);
      await waitStatus(m, id, ['running', 'crashed'], 10 * 60_000);
      if (m.view(id).status !== 'running') throw new Error('le serveur ne redémarre pas après restauration');
      const seed2 = await readSeed(m, id);
      if (seed1 !== seed2) throw new Error(`seed différente après restauration (${seed1} → ${seed2}) : le monde n'a pas été restauré`);
      await m.stop(id);
      results.push(`OK   ${spec} (${Math.round((Date.now() - t0) / 1000)} s) seed identique après restauration`);
    } catch (e) {
      results.push(`ÉCHEC ${spec} : ${(e as Error).message}`);
      if (id && m.isRunning(id)) await m.stop(id).catch(() => undefined);
    }
  }
  console.log('\n=== RÉSULTATS ===');
  for (const r of results) console.log(r);
  process.exit(results.every((r) => r.startsWith('OK')) ? 0 : 1);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
