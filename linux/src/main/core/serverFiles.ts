import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import type { FileEntry, PlayerLists, PropsField } from '../../shared/types';
import { UserError } from './errors';
import { resolveConfined, writeFileAtomic } from './fsSafe';

// ---------------------------------------------------------------------------
// Explorateur de fichiers confiné au dossier du serveur
// ---------------------------------------------------------------------------
const HIDDEN = new Set(['.mcmanager-runtime']);
/** Seuls ces fichiers texte de configuration sont modifiables depuis l'app. */
const EDITABLE = new Set(['.properties', '.json', '.json5', '.yml', '.yaml', '.toml', '.txt', '.cfg', '.conf', '.ini', '.mcmeta', '.snbt']);
const READONLY_TEXT = new Set(['.log', '.md']);
const MAX_EDIT_BYTES = 1024 * 1024;

export async function listDir(root: string, rel: string): Promise<FileEntry[]> {
  const dir = await resolveConfined(root, rel);
  const st = await fsp.lstat(dir).catch(() => null);
  if (!st || !st.isDirectory()) throw new UserError('Dossier introuvable.', 'Reviens au dossier parent.');
  const out: FileEntry[] = [];
  for (const e of await fsp.readdir(dir, { withFileTypes: true })) {
    if (HIDDEN.has(e.name) || e.isSymbolicLink()) continue;
    const abs = path.join(dir, e.name);
    const s = await fsp.lstat(abs).catch(() => null);
    if (!s || s.isSymbolicLink()) continue;
    const ext = path.extname(e.name).toLowerCase();
    out.push({
      name: e.name,
      dir: s.isDirectory(),
      size: s.isDirectory() ? 0 : s.size,
      mtime: s.mtimeMs,
      editable: !s.isDirectory() && EDITABLE.has(ext) && s.size <= MAX_EDIT_BYTES,
      viewable: !s.isDirectory() && (EDITABLE.has(ext) || READONLY_TEXT.has(ext)) && s.size <= MAX_EDIT_BYTES,
    });
  }
  return out.sort((a, b) => (a.dir === b.dir ? a.name.localeCompare(b.name) : a.dir ? -1 : 1));
}

export async function readTextFile(root: string, rel: string): Promise<string> {
  const file = await resolveConfined(root, rel);
  const ext = path.extname(file).toLowerCase();
  if (!EDITABLE.has(ext) && !READONLY_TEXT.has(ext)) throw new UserError('Ce type de fichier ne peut pas être ouvert ici.', 'Seuls les fichiers de configuration et les journaux s\'ouvrent dans l\'éditeur.');
  const st = await fsp.lstat(file).catch(() => null);
  if (!st || !st.isFile()) throw new UserError('Fichier introuvable.', 'Actualise la liste.');
  if (st.size > MAX_EDIT_BYTES) throw new UserError('Fichier trop gros pour l\'éditeur (plus de 1 Mo).', 'Ouvre le dossier du serveur pour le consulter.');
  const buf = await fsp.readFile(file);
  if (buf.includes(0)) throw new UserError('Ce fichier n\'est pas du texte.', 'Il ne peut pas être ouvert dans l\'éditeur.');
  return buf.toString('utf8');
}

export async function writeTextFile(root: string, rel: string, content: string): Promise<void> {
  const file = await resolveConfined(root, rel);
  const ext = path.extname(file).toLowerCase();
  if (!EDITABLE.has(ext)) throw new UserError('Ce type de fichier ne peut pas être modifié ici.', 'Seuls les fichiers de configuration sont modifiables.');
  const st = await fsp.lstat(file).catch(() => null);
  // On ne crée pas de nouveaux fichiers depuis l'éditeur : seulement modifier ceux qui existent.
  if (!st || !st.isFile()) throw new UserError('Fichier introuvable.', 'Actualise la liste.');
  if (Buffer.byteLength(content, 'utf8') > MAX_EDIT_BYTES) throw new UserError('Contenu trop gros (plus de 1 Mo).', 'Raccourcis le fichier.');
  if (content.includes('\0')) throw new UserError('Le contenu contient un caractère interdit.', 'Retire les caractères invisibles.');
  if (ext === '.json') {
    try {
      JSON.parse(content);
    } catch {
      throw new UserError('Ce JSON n\'est pas valide : le fichier n\'a pas été enregistré.', 'Vérifie les virgules, guillemets et accolades.');
    }
  }
  await writeFileAtomic(file, content);
}

// ---------------------------------------------------------------------------
// Joueurs (fichiers officiels du serveur, lecture seule ici ; les modifications passent par les commandes)
// ---------------------------------------------------------------------------
async function readNames(file: string, extra?: (e: Record<string, unknown>) => Record<string, string>): Promise<{ name: string; [k: string]: string }[]> {
  try {
    const raw = JSON.parse(await fsp.readFile(file, 'utf8')) as unknown;
    if (!Array.isArray(raw)) return [];
    return raw
      .filter((e): e is Record<string, unknown> => !!e && typeof e === 'object' && typeof (e as { name?: unknown }).name === 'string')
      .slice(0, 5000)
      .map((e) => ({ name: String(e.name).slice(0, 32), ...(extra ? extra(e) : {}) }));
  } catch {
    return [];
  }
}

export async function readPlayerLists(dir: string): Promise<Omit<PlayerLists, 'online'>> {
  return {
    whitelist: (await readNames(path.join(dir, 'whitelist.json'))).map((e) => e.name),
    ops: (await readNames(path.join(dir, 'ops.json'))).map((e) => e.name),
    banned: (await readNames(path.join(dir, 'banned-players.json'), (e) => ({ reason: String(e.reason ?? '').slice(0, 200), created: String(e.created ?? '').slice(0, 40) }))).map((e) => ({
      name: e.name,
      reason: e.reason ?? '',
      created: e.created ?? '',
    })),
  };
}

// ---------------------------------------------------------------------------
// server.properties en formulaire
// ---------------------------------------------------------------------------
/** Champs modifiables dans le formulaire. Les réglages de sécurité n'y figurent pas (ils sont imposés). */
export const PROPS_FIELDS: PropsField[] = [
  { key: 'motd', label: 'Message d\'accueil (MOTD)', kind: 'text', help: 'Texte affiché dans la liste des serveurs (59 caractères max). Les codes couleur § sont acceptés.' },
  { key: 'max-players', label: 'Joueurs maximum', kind: 'int', min: 1, max: 200 },
  { key: 'gamemode', label: 'Mode de jeu', kind: 'enum', options: ['survival', 'creative', 'adventure', 'spectator'], labels: ['Survie', 'Créatif', 'Aventure', 'Spectateur'] },
  { key: 'difficulty', label: 'Difficulté', kind: 'enum', options: ['peaceful', 'easy', 'normal', 'hard'], labels: ['Paisible', 'Facile', 'Normale', 'Difficile'] },
  { key: 'hardcore', label: 'Hardcore', kind: 'bool' },
  { key: 'pvp', label: 'Combat entre joueurs (PvP)', kind: 'bool' },
  { key: 'allow-flight', label: 'Autoriser le vol', kind: 'bool', help: 'Désactivé : les joueurs qui volent sans mod de vol sont expulsés.' },
  { key: 'spawn-monsters', label: 'Monstres', kind: 'bool' },
  { key: 'view-distance', label: 'Distance d\'affichage (chunks)', kind: 'int', min: 3, max: 32, help: 'Plus haut = plus beau mais plus de RAM et de CPU. 10 est un bon compromis.' },
  { key: 'simulation-distance', label: 'Distance de simulation (chunks)', kind: 'int', min: 3, max: 32 },
  { key: 'spawn-protection', label: 'Protection du spawn (blocs)', kind: 'int', min: 0, max: 1000 },
  { key: 'level-seed', label: 'Graine du monde', kind: 'text', help: 'Utilisée uniquement quand un nouveau monde est généré.' },
  { key: 'player-idle-timeout', label: 'Expulsion des joueurs inactifs (minutes, 0 = jamais)', kind: 'int', min: 0, max: 1440 },
];

/** Affichés mais non modifiables : imposés par l'application pour ta sécurité. */
export const LOCKED_KEYS = ['online-mode', 'enable-rcon', 'enable-query', 'enable-command-block', 'server-ip', 'server-port', 'white-list', 'enforce-whitelist', 'management-server-enabled'];

export function validatePropValue(field: PropsField, value: string): string {
  if (typeof value !== 'string' || /[\r\n\0]/.test(value)) throw new UserError(`Valeur invalide pour « ${field.label} ».`, 'Une seule ligne, sans caractère spécial invisible.');
  switch (field.kind) {
    case 'bool':
      if (value !== 'true' && value !== 'false') throw new UserError(`Valeur invalide pour « ${field.label} ».`, 'Coche ou décoche la case.');
      return value;
    case 'int': {
      const n = Number(value);
      if (!/^\d{1,6}$/.test(value) || n < field.min! || n > field.max!) throw new UserError(`« ${field.label} » doit être un nombre entre ${field.min} et ${field.max}.`, 'Corrige la valeur.');
      return String(n);
    }
    case 'enum':
      if (!field.options!.includes(value)) throw new UserError(`Valeur invalide pour « ${field.label} ».`, 'Choisis une valeur dans la liste.');
      return value;
    case 'text':
      if (field.key === 'motd' && value.length > 59) throw new UserError('Le MOTD fait plus de 59 caractères.', 'Raccourcis-le.');
      if (value.length > 100) throw new UserError(`« ${field.label} » est trop long.`, 'Raccourcis la valeur.');
      return value;
  }
}
