import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { writeFileAtomic } from './fsSafe';
import { t } from '../../shared/i18n';

/**
 * Lecture / écriture de server.properties en conservant l'ordre et les commentaires.
 * Format Java .properties simplifié (clé=valeur, une par ligne), suffisant pour Minecraft.
 */
export class Properties {
  private lines: string[];
  constructor(text: string) {
    this.lines = text.split(/\r?\n/);
  }

  get(key: string): string | undefined {
    for (const l of this.lines) {
      const kv = parseLine(l);
      if (kv && kv[0] === key) return kv[1];
    }
    return undefined;
  }

  set(key: string, value: string): void {
    if (/[\r\n]/.test(value) || /[\r\n=:]/.test(key)) throw new Error(t('valeur de propriété invalide'));
    const escaped = value.replace(/\\/g, '\\\\');
    for (let i = 0; i < this.lines.length; i++) {
      const kv = parseLine(this.lines[i]!);
      if (kv && kv[0] === key) {
        this.lines[i] = `${key}=${escaped}`;
        return;
      }
    }
    // insérer avant les lignes vides finales
    let end = this.lines.length;
    while (end > 0 && this.lines[end - 1] === '') end--;
    this.lines.splice(end, 0, `${key}=${escaped}`);
  }

  toString(): string {
    let s = this.lines.join('\n');
    if (!s.endsWith('\n')) s += '\n';
    return s;
  }
}

function parseLine(l: string): [string, string] | null {
  const t = l.trimStart();
  if (t === '' || t.startsWith('#') || t.startsWith('!')) return null;
  const i = t.indexOf('=');
  if (i < 0) return null;
  return [t.slice(0, i).trim(), t.slice(i + 1).trim().replace(/\\\\/g, '\\')];
}

/**
 * Réglages de sécurité imposés à chaque démarrage (PLAN.md §4.10).
 * Le serveur écoute sur 127.0.0.1, sauf en mode « Wi-Fi local ».
 */
export function secureDefaults(port: number, network: 'localhost' | 'lan' | 'playit' | 'p2p' = 'localhost'): Record<string, string> {
  return {
    'server-port': String(port),
    // Ce PC uniquement : 127.0.0.1. Wi-Fi local : toutes les cartes réseau, filtrées par le pare-feu
    // (règle « réseaux privés » uniquement). playit se connecte en local (127.0.0.1).
    // playit et LocalChunk P2P passent par 127.0.0.1 -> le serveur n'est PAS exposé sur le Wi-Fi
    // (en v1, le mode playit écoutait sur toutes les cartes réseau).
    'server-ip': network === 'lan' ? '' : '127.0.0.1',
    'enable-rcon': 'false',
    'enable-query': 'false',
    // Protocole de gestion à distance ajouté par Mojang en 1.21.9 : toujours désactivé.
    'management-server-enabled': 'false',
    'online-mode': 'true',
    'enable-command-block': 'false',
  };
}

/** Réglages appliqués seulement à la création (l'utilisateur pourra les changer ensuite). */
export function creationDefaults(motd: string): Record<string, string> {
  return {
    'white-list': 'true',
    'enforce-whitelist': 'true',
    motd: motd.replace(/[\r\n\\]/g, ' ').slice(0, 59),
    'op-permission-level': '4',
    'spawn-protection': '16',
  };
}

export async function applyProperties(serverDir: string, values: Record<string, string>): Promise<void> {
  const file = path.join(serverDir, 'server.properties');
  let text = '';
  try {
    text = await fsp.readFile(file, 'utf8');
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== 'ENOENT') throw e;
    text = '#Minecraft server properties\n';
  }
  const p = new Properties(text);
  for (const [k, v] of Object.entries(values)) p.set(k, v);
  await writeFileAtomic(file, p.toString());
}

export async function readProperties(serverDir: string): Promise<Properties> {
  try {
    return new Properties(await fsp.readFile(path.join(serverDir, 'server.properties'), 'utf8'));
  } catch {
    return new Properties('');
  }
}
