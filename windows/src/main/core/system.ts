import * as net from 'node:net';
import * as os from 'node:os';
import * as fsp from 'node:fs/promises';
import { execFile } from 'node:child_process';
import * as path from 'node:path';
import { powershellExe, system32 } from './winpaths';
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

function run(file: string, args: string[], env?: NodeJS.ProcessEnv): Promise<string> {
  // execFile : pas de shell, arguments fixes (jamais de texte utilisateur).
  return new Promise((resolve) => {
    execFile(file, args, { windowsHide: true, timeout: 20_000, env }, (err, stdout) => resolve(err ? '' : stdout));
  });
}

/** Vrai si l'application tourne avec des droits administrateur (niveau d'intégrité « élevé »). */
export async function isElevated(): Promise<boolean> {
  if (process.platform !== 'win32') return process.getuid?.() === 0;
  const out = await run(path.join(system32(), 'whoami.exe'), ['/groups']);
  return /S-1-16-12288|S-1-16-16384/.test(out);
}

/**
 * Vrai si ce PID est encore le Java du serveur installé dans « dir ». Un PID est réattribué par le système (et un
 * mod peut écrire ce qu'il veut dans le fichier pid) : « Forcer l'arrêt » ne doit jamais fermer un autre programme.
 * Linux : programme ET dossier de travail. Windows : Java installé par l'app (runtimes), lancé au moment où le
 * fichier pid a été écrit (deux serveurs utilisent le même java.exe).
 */
export async function isJavaPidAlive(pid: number, dir: string, runtimes = '', proc = '/proc'): Promise<boolean> {
  if (!Number.isInteger(pid) || pid <= 0 || pid > 0x7fffffff) return false;
  if (process.platform !== 'win32') {
    try {
      const exe = (await fsp.readlink(path.join(proc, String(pid), 'exe'))).replace(/ \(deleted\)$/, '');
      const cwd = await fsp.readlink(path.join(proc, String(pid), 'cwd'));
      return path.basename(exe) === 'java' && cwd === (await fsp.realpath(dir));
    } catch {
      return false; // terminé, ou processus d'un autre utilisateur : jamais considéré comme le nôtre
    }
  }
  const written = await fsp.stat(path.join(dir, '.mcmanager-runtime', 'pid')).then((s) => s.mtimeMs, () => 0);
  if (!written || !runtimes) return false;
  // Script fixe : seul le PID (entier validé) y figure ; le dossier passe par une variable (accents compris).
  const script = `$p = Get-CimInstance Win32_Process -Filter 'ProcessId=${pid}'; if ($p -and $p.Name -eq 'java.exe' -and $p.ExecutablePath -and $p.ExecutablePath.StartsWith($env:LC_RUNTIMES, [StringComparison]::OrdinalIgnoreCase)) { [DateTimeOffset]::new($p.CreationDate).ToUnixTimeMilliseconds() }`;
  // PSModulePath hérité de PowerShell 7 : Windows PowerShell ne trouverait plus ses propres commandes.
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'psmodulepath'));
  const out = await run(powershellExe(), ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', script], { ...env, LC_RUNTIMES: path.resolve(runtimes) + path.sep });
  const started = Number(out.trim());
  return started > 0 && Math.abs(written - started) < 60_000;
}
