import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import * as crypto from 'node:crypto';
import { UserError } from './errors';
import { t } from '../../shared/i18n';

/** Vrai si `child` est `parent` ou se trouve à l'intérieur (comparaison insensible à la casse sous Windows). */
export function isInside(parent: string, child: string): boolean {
  const p = path.resolve(parent);
  const c = path.resolve(child);
  const rel = path.relative(p, c);
  if (rel === '') return true;
  return !rel.startsWith('..') && !path.isAbsolute(rel);
}

/**
 * Résout un chemin relatif fourni par l'utilisateur sous `root`, en refusant :
 * chemins absolus, `..`, lecteurs, flux alternatifs NTFS (`:`), noms réservés Windows,
 * et tout lien symbolique / jonction sur le trajet (vérifié sur le disque).
 */
export async function resolveConfined(root: string, relative: string): Promise<string> {
  if (typeof relative !== 'string' || relative.length > 1024) throw new UserError(t('Chemin invalide.'), t('Choisis un fichier dans la liste.'));
  const norm = relative.replace(/\\/g, '/');
  if (norm.includes('\0') || norm.includes(':') || norm.startsWith('/') || /^[a-zA-Z]:/.test(norm)) {
    throw new UserError(t('Chemin refusé : il sort du dossier du serveur.'), t('Choisis un fichier à l\'intérieur du dossier du serveur.'));
  }
  const parts = norm.split('/').filter((s) => s !== '' && s !== '.');
  for (const part of parts) {
    if (part === '..' || isReservedWindowsName(part) || /[<>"|?*]/.test(part) || /[. ]$/.test(part)) {
      throw new UserError(t('Chemin refusé : il sort du dossier du serveur.'), t('Choisis un fichier à l\'intérieur du dossier du serveur.'));
    }
  }
  const realRoot = await fsp.realpath(root);
  let current = realRoot;
  for (const part of parts) {
    current = path.join(current, part);
    let st: fs.Stats;
    try {
      st = await fsp.lstat(current);
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code === 'ENOENT') continue; // le reste n'existe pas encore
      throw e;
    }
    if (st.isSymbolicLink()) {
      throw new UserError(t('Lien symbolique refusé.'), t('Pour ta sécurité, les liens et jonctions ne sont pas suivis dans le dossier du serveur.'));
    }
  }
  if (!isInside(realRoot, current)) {
    throw new UserError(t('Chemin refusé : il sort du dossier du serveur.'), t('Choisis un fichier à l\'intérieur du dossier du serveur.'));
  }
  return current;
}

const RESERVED = new Set(['con', 'prn', 'aux', 'nul', 'com1', 'com2', 'com3', 'com4', 'com5', 'com6', 'com7', 'com8', 'com9', 'lpt1', 'lpt2', 'lpt3', 'lpt4', 'lpt5', 'lpt6', 'lpt7', 'lpt8', 'lpt9']);
export function isReservedWindowsName(name: string): boolean {
  const base = name.split('.')[0]!.toLowerCase();
  return RESERVED.has(base);
}

/** Nom de dossier sûr dérivé d'un nom affiché. */
export function safeFolderName(name: string): string {
  let s = name
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .replace(/[^a-zA-Z0-9 _-]/g, '')
    .trim()
    .replace(/\s+/g, '-')
    .slice(0, 40);
  if (!s || isReservedWindowsName(s)) s = 'serveur';
  return s;
}

/** Écriture atomique : fichier temporaire puis renommage. */
export async function writeFileAtomic(file: string, data: string | Buffer): Promise<void> {
  const tmp = `${file}.${crypto.randomBytes(6).toString('hex')}.tmp`;
  await fsp.mkdir(path.dirname(file), { recursive: true });
  try {
    const fh = await fsp.open(tmp, 'wx', 0o600);
    try {
      await fh.writeFile(data);
      await fh.sync();
    } finally {
      await fh.close();
    }
    await replaceFile(tmp, file);
  } catch (e) {
    await fsp.rm(tmp, { force: true }).catch(() => undefined); // un échec ne laisse pas de copie derrière lui
    throw e;
  }
}

/**
 * Remplace un fichier. Sous Windows, un fichier gardé ouvert ne peut pas être écrasé, mais il peut être
 * renommé : Paper et Purpur gardent server.properties ouvert après « whitelist on / off ».
 */
async function replaceFile(tmp: string, file: string): Promise<void> {
  try {
    await renameWithRetry(tmp, file, 2);
  } catch (e) {
    const st = await fsp.lstat(file).catch(() => null);
    if (process.platform !== 'win32' || !st?.isFile()) throw e;
    const old = `${tmp}.old.tmp`;
    await renameWithRetry(file, old);
    try {
      await renameWithRetry(tmp, file);
    } catch (e2) {
      await fsp.rename(old, file); // on remet l'ancien
      throw e2;
    }
    await fsp.rm(old, { force: true }).catch(() => undefined);
  }
}

export async function writeJsonAtomic(file: string, value: unknown): Promise<void> {
  await writeFileAtomic(file, JSON.stringify(value, null, 2));
}

export async function readJson<T>(file: string, fallback: T): Promise<T> {
  try {
    return JSON.parse(await fsp.readFile(file, 'utf8')) as T;
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === 'ENOENT') return fallback;
    throw e;
  }
}

/** Sous Windows, un antivirus peut verrouiller brièvement un fichier : on réessaie quelques fois. */
export async function renameWithRetry(from: string, to: string, tries = 8): Promise<void> {
  for (let i = 0; ; i++) {
    try {
      await fsp.rename(from, to);
      return;
    } catch (e) {
      const code = (e as NodeJS.ErrnoException).code;
      if (i >= tries || (code !== 'EPERM' && code !== 'EBUSY' && code !== 'EACCES')) throw e;
      await new Promise((r) => setTimeout(r, 150 * (i + 1)));
    }
  }
}

export async function rmrf(p: string): Promise<void> {
  await fsp.rm(p, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}

export async function sha256File(file: string): Promise<string> {
  const h = crypto.createHash('sha256');
  await new Promise<void>((resolve, reject) => {
    fs.createReadStream(file)
      .on('data', (d) => h.update(d))
      .on('end', () => resolve())
      .on('error', reject);
  });
  return h.digest('hex');
}

export interface WalkEntry {
  abs: string;
  rel: string; // séparateur '/'
  size: number;
}

/**
 * Parcourt un dossier sans jamais suivre les liens symboliques / jonctions (ils sont ignorés et signalés).
 */
export async function walkFiles(root: string, exclude: (rel: string, isDir: boolean) => boolean, onSkippedLink?: (rel: string) => void): Promise<WalkEntry[]> {
  const out: WalkEntry[] = [];
  async function rec(dir: string, relDir: string): Promise<void> {
    const entries = await fsp.readdir(dir, { withFileTypes: true });
    for (const e of entries) {
      const rel = relDir ? `${relDir}/${e.name}` : e.name;
      const abs = path.join(dir, e.name);
      if (e.isSymbolicLink()) {
        onSkippedLink?.(rel);
        continue;
      }
      if (e.isDirectory()) {
        if (exclude(rel, true)) continue;
        // Les jonctions Windows ne sont pas toujours vues comme symlink par readdir : on vérifie avec lstat.
        const st = await fsp.lstat(abs);
        if (st.isSymbolicLink()) {
          onSkippedLink?.(rel);
          continue;
        }
        await rec(abs, rel);
      } else if (e.isFile()) {
        if (exclude(rel, false)) continue;
        const st = await fsp.stat(abs);
        out.push({ abs, rel, size: st.size });
      }
    }
  }
  await rec(root, '');
  return out;
}

/** Copie récursive sans suivre les liens. */
export async function copyDir(src: string, dst: string, exclude: (rel: string, isDir: boolean) => boolean = () => false): Promise<void> {
  const files = await walkFiles(src, exclude);
  await fsp.mkdir(dst, { recursive: true });
  for (const f of files) {
    const target = path.join(dst, ...f.rel.split('/'));
    await fsp.mkdir(path.dirname(target), { recursive: true });
    await fsp.copyFile(f.abs, target);
  }
}

export async function pathExists(p: string): Promise<boolean> {
  try {
    await fsp.access(p);
    return true;
  } catch {
    return false;
  }
}

export async function dirSize(root: string): Promise<number> {
  const files = await walkFiles(root, () => false);
  return files.reduce((a, f) => a + f.size, 0);
}
