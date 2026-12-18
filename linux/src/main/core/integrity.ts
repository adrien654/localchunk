import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import type { LaunchSpec } from '../../shared/types';
import { pathExists, sha256File } from './fsSafe';
import { powershellExe } from './winpaths';

/** Fichier lancé par Java (jar du serveur ou fichier d'arguments Forge/NeoForge). */
export function launchTarget(dir: string, launch: LaunchSpec): string {
  return path.join(dir, ...(launch.kind === 'jar' ? launch.jar : launch.argsFile).split('/'));
}

export async function hashLaunch(dir: string, launch: LaunchSpec): Promise<string | null> {
  const f = launchTarget(dir, launch);
  return (await pathExists(f)) ? sha256File(f) : null;
}

/**
 * empreinte globale des bibliothèques citées par un fichier d'arguments (Fabric, Forge, NeoForge).
 * Sans ça, remplacer un .jar de libraries/ passait inaperçu. null = lancement par jar simple.
 */
export async function hashArgsLibraries(dir: string, launch: LaunchSpec | null): Promise<string | null> {
  if (!launch || launch.kind !== 'argsfile') return null;
  const text = await fsp.readFile(launchTarget(dir, launch), 'utf8').catch(() => '');
  const files = new Set<string>();
  for (const tok of text.split(/[\s;:"]+/)) {
    if (/^libraries[\\/][^*?<>|]+\.jar$/i.test(tok) && !tok.includes('..')) files.add(tok.replace(/\\/g, '/'));
  }
  if (files.size === 0) return null;
  const h = createHash('sha256');
  for (const f of [...files].sort()) {
    const abs = path.join(dir, ...f.split('/'));
    h.update(`${f}=${(await pathExists(abs)) ? await sha256File(abs) : 'absent'}\n`);
  }
  return h.digest('hex');
}

/**
 * Empreintes des mods et plugins (.jar actifs). Sert à repérer un fichier ajouté ou modifié
 * sans passer par l'application (ex : un mod malveillant qui en modifie un autre).
 */
export async function contentSnapshot(dir: string): Promise<Record<string, string>> {
  const out: Record<string, string> = {};
  for (const sub of ['mods', 'plugins']) {
    const names = await fsp.readdir(path.join(dir, sub)).catch(() => [] as string[]);
    for (const n of names.filter((x) => /\.jar$/i.test(x)).slice(0, 1000)) {
      const abs = path.join(dir, sub, n);
      const st = await fsp.lstat(abs).catch(() => null);
      if (st?.isFile()) out[`${sub}/${n}`] = await sha256File(abs);
    }
  }
  return out;
}

export function diffSnapshot(before: Record<string, string>, now: Record<string, string>): { added: string[]; changed: string[] } {
  const added: string[] = [];
  const changed: string[] = [];
  for (const [k, v] of Object.entries(now)) {
    if (!(k in before)) added.push(k);
    else if (before[k] !== v) changed.push(k);
  }
  return { added, changed };
}

/** Opérateurs listés dans ops.json (noms en minuscules). */
export async function readOps(dir: string): Promise<string[]> {
  try {
    const raw = JSON.parse(await fsp.readFile(path.join(dir, 'ops.json'), 'utf8')) as unknown;
    return Array.isArray(raw) ? raw.map((e) => String((e as { name?: unknown })?.name ?? '').toLowerCase()).filter((n) => /^[a-z0-9_]{1,16}$/.test(n)) : [];
  } catch {
    return [];
  }
}

// ---------------------------------------------------------------------------
// Ports ouverts par le processus Java (plugins/mods qui ouvrent un serveur web, un chat vocal…)
// ---------------------------------------------------------------------------
export interface OpenPort {
  proto: 'TCP' | 'UDP';
  address: string;
  port: number;
}

const PS = powershellExe;

/** Script FIXE ; seul le PID (entier validé) est ajouté. Noms de propriétés non traduits par Windows. */
export function listeningPorts(pid: number): Promise<OpenPort[]> {
  if (!Number.isInteger(pid) || pid <= 0 || pid > 0x7fffffff) return Promise.resolve([]);
  if (process.platform === 'linux') return linuxListeningPorts(pid);
  if (process.platform !== 'win32') return Promise.resolve([]);
  const script = [
    `Get-NetTCPConnection -State Listen -OwningProcess ${pid} -ErrorAction SilentlyContinue | ForEach-Object { 'TCP|' + $_.LocalAddress + '|' + $_.LocalPort }`,
    `Get-NetUDPEndpoint -OwningProcess ${pid} -ErrorAction SilentlyContinue | ForEach-Object { 'UDP|' + $_.LocalAddress + '|' + $_.LocalPort }`,
  ].join('; ');
  return new Promise((resolve) => {
    execFile(PS(), ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', script], { windowsHide: true, timeout: 20_000 }, (_err, stdout) => {
      // PowerShell sort en « erreur » quand une des deux listes est vide : on lit quand même ce qu'il a écrit.
      const out: OpenPort[] = [];
      const seen = new Set<string>();
      for (const line of String(stdout).split(/\r?\n/)) {
        const m = /^(TCP|UDP)\|([0-9a-fA-F:.]+)\|(\d{1,5})$/.exec(line.trim());
        if (!m) continue;
        const key = `${m[1]}|${m[2]}|${m[3]}`;
        if (seen.has(key)) continue;
        seen.add(key);
        out.push({ proto: m[1] as 'TCP' | 'UDP', address: m[2]!, port: Number(m[3]) });
      }
      resolve(out);
    });
  });
}

export function isLoopback(address: string): boolean {
  return address === '127.0.0.1' || address === '::1';
}

/** Linux : sockets du processus (/proc/<pid>/fd) croisées avec /proc/net/{tcp,tcp6,udp,udp6}. Aucun programme lancé. */
async function linuxListeningPorts(pid: number): Promise<OpenPort[]> {
  const inodes = new Set<string>();
  for (const fd of await fsp.readdir(`/proc/${pid}/fd`).catch(() => [] as string[])) {
    const l = await fsp.readlink(`/proc/${pid}/fd/${fd}`).catch(() => '');
    const m = /^socket:\[(\d+)\]$/.exec(l);
    if (m) inodes.add(m[1]!);
  }
  const out: OpenPort[] = [];
  const seen = new Set<string>();
  for (const [file, proto, v6] of [['tcp', 'TCP', false], ['tcp6', 'TCP', true], ['udp', 'UDP', false], ['udp6', 'UDP', true]] as const) {
    const text = await fsp.readFile(`/proc/net/${file}`, 'utf8').catch(() => '');
    for (const line of text.split('\n').slice(1)) {
      const c = line.trim().split(/\s+/);
      if (c.length < 10 || !inodes.has(c[9]!)) continue;
      if (proto === 'TCP' && c[3] !== '0A') continue; // 0A = LISTEN
      const [hex, portHex] = c[1]!.split(':');
      const address = v6 ? (/^0+$/.test(hex!) ? '::' : hex === '00000000000000000000000001000000' ? '::1' : 'IPv6') : (hex!.match(/../g) ?? []).reverse().map((b) => parseInt(b, 16)).join('.');
      const port = parseInt(portHex!, 16);
      const key = `${proto}|${address}|${port}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({ proto, address, port });
    }
  }
  return out;
}
