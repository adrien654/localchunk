import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { UserError } from './errors';
import { writeFileAtomic } from './fsSafe';
import { t } from '../../shared/i18n';

/**
 * Lecture / écriture de server.properties en conservant l'ordre et les commentaires.
 * Règles Java .properties : continuations, échappements, séparateurs et clés en double.
 */
export class Properties {
  private lines: string[];
  constructor(text: string) {
    this.lines = text.split(/\r\n|\n|\r/);
  }

  get(key: string): string | undefined {
    let value: string | undefined;
    for (const group of logicalLines(this.lines)) {
      const kv = parseLine(group.text);
      if (kv?.[0] === key) value = kv[1]; // java.util.Properties: last definition wins
    }
    return value;
  }

  set(key: string, value: string): void {
    if (/[\r\n]/.test(value) || /[\r\n=:]/.test(key)) throw new Error(t('valeur de propriété invalide'));
    const line = encodeProperty(key, true) + '=' + encodeProperty(value, false);
    // La première définition est remplacée sur place (ordre conservé) ; toutes les autres sont retirées.
    const kept: string[] = [];
    let placed = false;
    for (const group of logicalLines(this.lines)) {
      if (parseLine(group.text)?.[0] !== key) kept.push(...this.lines.slice(group.start, group.end));
      else if (!placed) {
        kept.push(line);
        placed = true;
      }
    }
    if (!placed) {
      while (kept.length && kept.at(-1) === '') kept.pop();
      // Dernière ligne terminée par « \\ » : une ligne vide ferme la continuation, sinon la clé serait avalée.
      if (kept.length && continues(kept.at(-1)!)) kept.push('');
      kept.push(line);
    }
    this.lines = kept;
  }

  /** Première ligne que Java refuserait de lire (« \\u » mal formé), sinon null. */
  malformed(): string | null {
    for (const group of logicalLines(this.lines)) if (!/^[ \t\f]*[#!]/.test(group.text) && BAD_UNICODE.test(group.text)) return group.text;
    return null;
  }

  toString(): string {
    const text = this.lines.join('\n');
    return text.endsWith('\n') ? text : text + '\n';
  }
}

/** « \\u » (non échappé) qui n'est pas suivi de 4 chiffres hexadécimaux : Java refuse tout le fichier. */
const BAD_UNICODE = /(?:^|[^\\])(?:\\\\)*\\u(?![0-9a-fA-F]{4})/;

const continues = (l: string): boolean => !/^[ \t\f]*[#!]/.test(l) && (l.match(/\\+$/)?.[0].length ?? 0) % 2 === 1;

// Match the Java properties grammar, rather than treating it as simple key=value.
function* logicalLines(lines: string[]): Generator<{ start: number; end: number; text: string }> {
  for (let i = 0; i < lines.length;) {
    const start = i;
    let text = lines[i++]!;
    if (!/^[ \t\f]*[#!]/.test(text)) {
      while ((text.match(/\\+$/)?.[0].length ?? 0) % 2 === 1) {
        text = text.slice(0, -1);
        if (i >= lines.length) break;
        text += lines[i++]!.replace(/^[ \t\f]+/, '');
      }
    }
    yield { start, end: i, text };
  }
}

function decodeProperty(s: string): string {
  let out = '';
  for (let i = 0; i < s.length; i++) {
    let ch = s[i]!;
    if (ch === '\\') {
      ch = s[++i] ?? '';
      if (ch === 'u') {
        const hex = s.slice(i + 1, i + 5);
        if (!/^[a-fA-F0-9]{4}$/.test(hex)) {
          // Mal formé : gardé tel quel à la lecture (applyProperties refuse ensuite de démarrer avec ce fichier).
          out += '\\u';
          continue;
        }
        out += String.fromCharCode(parseInt(hex, 16));
        i += 4;
        continue;
      }
      ch = ({ t: '\t', r: '\r', n: '\n', f: '\f' } as Record<string, string>)[ch] ?? ch;
    }
    out += ch;
  }
  return out;
}

function encodeProperty(s: string, key: boolean): string {
  let out = '';
  for (let i = 0; i < s.length; i++) {
    const ch = s[i]!;
    if (ch === '\\' || (key && /[ =:#!]/.test(ch)) || (!key && i === 0 && ch === ' ')) out += '\\' + ch;
    else if (ch === '\t') out += '\\t';
    else if (ch === '\f') out += '\\f';
    else if (ch.charCodeAt(0) < 32 || ch.charCodeAt(0) > 126) out += '\\u' + ch.charCodeAt(0).toString(16).padStart(4, '0');
    else out += ch;
  }
  return out;
}

function parseLine(line: string): [string, string] | null {
  const text = line.replace(/^[ \t\f]+/, '');
  if (!text || /^[#!]/.test(text)) return null;
  let i = 0;
  for (; i < text.length; i++) {
    if (text[i] === '\\') { i++; continue; }
    if (/[=:\t\f ]/.test(text[i]!)) break;
  }
  const key = text.slice(0, i);
  while (/[ \t\f]/.test(text[i] ?? '')) i++;
  if (text[i] === '=' || text[i] === ':') i++;
  while (/[ \t\f]/.test(text[i] ?? '')) i++;
  return [decodeProperty(key), decodeProperty(text.slice(i))];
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
  // Java abandonnerait la lecture de TOUT le fichier (whitelist et online-mode compris).
  const bad = p.malformed();
  if (bad) throw new UserError(t('Le fichier server.properties est mal écrit : Minecraft ne pourrait pas le lire.'), t('Corrige cette ligne dans l\'onglet Fichiers : {0}', bad.slice(0, 80)));
  const result = p.toString();
  const checked = new Properties(result);
  for (const [k, v] of Object.entries(values)) if (checked.get(k) !== v) throw new Error(t('Impossible de garantir la propriété de sécurité : {0}', k));
  await writeFileAtomic(file, result);
}

export async function readProperties(serverDir: string): Promise<Properties> {
  try {
    return new Properties(await fsp.readFile(path.join(serverDir, 'server.properties'), 'utf8'));
  } catch {
    return new Properties('');
  }
}
