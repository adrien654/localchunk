import * as net from 'node:net';
import * as os from 'node:os';
import { execFile } from 'node:child_process';
import * as path from 'node:path';
import { system32 } from './winpaths';
import { t } from '../../shared/i18n';

/** RAM toujours laissée à Windows : 2 Go. */
export const RESERVED_RAM_MB = 2048;

export function totalRamMb(): number {
  return Math.floor(os.totalmem() / (1024 * 1024));
}

/** Vrai si le port TCP est libre sur 0.0.0.0 et 127.0.0.1. */
export async function isPortFree(port: number): Promise<boolean> {
  for (const host of ['0.0.0.0', '127.0.0.1']) {
    const ok = await new Promise<boolean>((resolve) => {
      const srv = net.createServer();
      srv.once('error', () => resolve(false));
      srv.listen({ port, host, exclusive: true }, () => srv.close(() => resolve(true)));
    });
    if (!ok) return false;
  }
  return true;
}

/** Premier port libre à partir de 25565, en évitant les ports déjà attribués à d'autres serveurs. */
export async function findFreePort(taken: Set<number>, start = 25565, end = 25665): Promise<number> {
  for (let p = start; p <= end; p++) {
    if (taken.has(p)) continue;
    if (await isPortFree(p)) return p;
  }
  throw new Error(t('Aucun port libre'));
}

function run(file: string, args: string[]): Promise<string> {
  // execFile : pas de shell, arguments fixes (jamais de texte utilisateur).
  return new Promise((resolve) => {
    execFile(file, args, { windowsHide: true, timeout: 10_000 }, (err, stdout) => resolve(err ? '' : stdout));
  });
}

/** Vrai si l'application tourne avec des droits administrateur (niveau d'intégrité « élevé »). */
export async function isElevated(): Promise<boolean> {
  if (process.platform !== 'win32') return process.getuid?.() === 0;
  const out = await run(path.join(system32(), 'whoami.exe'), ['/groups']);
  return /S-1-16-12288|S-1-16-16384/.test(out);
}

/** Vrai si un processus java.exe/javaw.exe avec ce PID existe encore. */
export async function isJavaPidAlive(pid: number): Promise<boolean> {
  if (!Number.isInteger(pid) || pid <= 0 || pid > 0x7fffffff) return false;
  if (process.platform !== 'win32') {
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  }
  const out = await run(path.join(system32(), 'tasklist.exe'), ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH']);
  return /^"java(w)?\.exe"/im.test(out);
}
