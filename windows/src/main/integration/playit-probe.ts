/** Test réel de l'agent officiel avec une clé bidon : téléchargement vérifié, set_secret, refus, arrêt, clé effacée. */
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { PlayitService } from '../core/playit';
import { pathExists } from '../core/fsSafe';

async function main(): Promise<void> {
  const dir = process.argv[2]!;
  let stored: string | null = 'ab'.repeat(32); // clé hexadécimale valide en forme, inconnue de playit
  const svc = new PlayitService(dir, { save: async (s) => void (stored = s), load: async () => stored, clear: async () => void (stored = null) }, () => new Set([25565]), (m) => console.log('[log]', m));
  await svc.init();
  const phases: string[] = [];
  svc.on('changed', (v: { phase: string; message: string | null }) => {
    if (phases[phases.length - 1] !== v.phase) {
      phases.push(v.phase);
      console.log('phase', v.phase, v.message ?? '');
    }
  });
  svc.setWanted(true);
  const t0 = Date.now();
  while (Date.now() - t0 < 60_000 && !['invalid-secret', 'running', 'error', 'blocked'].includes(svc.getView().phase)) await new Promise((r) => setTimeout(r, 500));
  console.log('phase finale', svc.getView().phase);
  svc.setWanted(false);
  await new Promise((r) => setTimeout(r, 6000));
  console.log('fichier de clé encore présent :', await pathExists(path.join(dir, 'run', 'agent.key')));
  console.log('binaire présent :', await pathExists(path.join(dir, 'bin', 'playitd.exe')));
  const logs = await fsp.readdir(path.join(dir, 'logs')).catch(() => []);
  for (const f of logs) {
    const txt = await fsp.readFile(path.join(dir, 'logs', f), 'utf8');
    console.log('clé dans les logs de l agent :', txt.includes('ab'.repeat(32)));
  }
  process.exit(0);
}
void main();
