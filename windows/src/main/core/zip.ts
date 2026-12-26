import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { pipeline } from 'node:stream/promises';
import { Transform } from 'node:stream';
import yauzl from 'yauzl';
import yazl from 'yazl';
import { UserError } from './errors';
import { isInside, isReservedWindowsName, type WalkEntry } from './fsSafe';
import { t } from '../../shared/i18n';

export interface ExtractLimits {
  maxEntries: number;
  maxTotalBytes: number;
  /** Taux de compression maximum accepté pour un fichier de plus de 1 Mo. */
  maxRatio: number;
}

export const DEFAULT_LIMITS: ExtractLimits = {
  maxEntries: 200_000,
  maxTotalBytes: 50 * 1024 * 1024 * 1024, // 50 Go
  maxRatio: 200,
};

const ZIP_REFUSED = t('Archive refusée par sécurité');

/** Vérifie un nom d'entrée d'archive ; renvoie les segments sûrs. */
export function checkEntryName(name: string): string[] {
  const bad = () => new UserError(t('{0} : un fichier essaie de sortir du dossier de destination (« {1} »).', t(ZIP_REFUSED), name.slice(0, 80)), t('N\'utilise pas cette archive : elle est peut-être malveillante ou abîmée.'));
  if (name.includes('\0') || name.includes('\\') || name.startsWith('/') || /^[a-zA-Z]:/.test(name) || name.includes(':')) throw bad();
  const parts = name.split('/').filter((p) => p !== '');
  for (const p of parts) {
    if (p === '..' || p === '.' || isReservedWindowsName(p) || /[<>"|?*\x00-\x1f]/.test(p) || /[. ]$/.test(p)) throw bad();
  }
  return parts;
}

/**
 * Extraction protégée contre :
 * - zip slip (chemins absolus, `..`, lecteurs, flux NTFS) ;
 * - liens symboliques dans l'archive ;
 * - zip bombs (nombre d'entrées, taille totale déclarée ET réelle, taux de compression) ;
 * - doublons de noms qui se chevauchent sous Windows (insensible à la casse).
 * `dest` doit être un dossier vide (ou absent).
 */
export async function extractZipSafe(zipFile: string, dest: string, limits: ExtractLimits = DEFAULT_LIMITS, onProgress?: (ratio: number) => void): Promise<string[]> {
  await fsp.mkdir(dest, { recursive: true });
  if ((await fsp.readdir(dest)).length > 0) throw new Error('extractZipSafe: destination non vide');
  const zip = await new Promise<yauzl.ZipFile>((resolve, reject) =>
    yauzl.open(zipFile, { lazyEntries: true, autoClose: true, strictFileNames: true, validateEntrySizes: true }, (err, z) => (err ? reject(err) : resolve(z!))),
  ).catch(() => {
    throw new UserError(t('Archive illisible ou abîmée.'), t('Vérifie que le fichier est bien une archive .zip complète.'));
  });

  if (zip.entryCount > limits.maxEntries) {
    zip.close();
    throw new UserError(t('{0} : elle contient trop de fichiers ({1}).', t(ZIP_REFUSED), zip.entryCount), t('Cette archive dépasse les limites de sécurité.'));
  }

  const seen = new Set<string>();
  const written: string[] = [];
  let declaredTotal = 0;
  let realTotal = 0;
  let index = 0;

  await new Promise<void>((resolve, reject) => {
    const fail = (e: unknown) => {
      zip.close();
      reject(e);
    };
    zip.on('error', fail);
    zip.on('end', () => resolve());
    zip.on('entry', (entry: yauzl.Entry) => {
      (async () => {
        index++;
        const name = entry.fileName;
        const parts = checkEntryName(name);
        const mode = (entry.externalFileAttributes >>> 16) & 0o170000;
        if (mode === 0o120000) throw new UserError(t('{0} : elle contient un lien symbolique (« {1} »).', t(ZIP_REFUSED), name.slice(0, 80)), t('Les liens ne sont pas autorisés dans une archive importée.'));
        if (parts.length === 0) return;
        const isDir = name.endsWith('/');
        const target = path.join(dest, ...parts);
        if (!isInside(dest, target)) throw new UserError(t('{0} : chemin hors du dossier.', t(ZIP_REFUSED)), t('N\'utilise pas cette archive.'));
        const key = parts.join('/').toLowerCase();
        if (seen.has(key) && !isDir) throw new UserError(t('{0} : fichier en double (« {1} »).', t(ZIP_REFUSED), name.slice(0, 80)), t('Cette archive est incohérente.'));
        seen.add(key);
        if (isDir) {
          await fsp.mkdir(target, { recursive: true });
          return;
        }
        declaredTotal += entry.uncompressedSize;
        if (declaredTotal > limits.maxTotalBytes) throw new UserError(t('{0} : elle serait trop volumineuse une fois décompressée.', t(ZIP_REFUSED)), t('Cette archive dépasse les limites de sécurité (zip bomb possible).'));
        if (entry.uncompressedSize > 1024 * 1024 && entry.compressedSize > 0 && entry.uncompressedSize / entry.compressedSize > limits.maxRatio) {
          throw new UserError(t('{0} : taux de compression anormal (zip bomb possible).', t(ZIP_REFUSED)), t('N\'utilise pas cette archive.'));
        }
        await fsp.mkdir(path.dirname(target), { recursive: true });
        const rs = await new Promise<NodeJS.ReadableStream>((res, rej) => zip.openReadStream(entry, (e, s) => (e ? rej(e) : res(s!))));
        let entryBytes = 0;
        const counter = new Transform({
          transform(chunk: Buffer, _e, cb) {
            entryBytes += chunk.length;
            realTotal += chunk.length;
            if (entryBytes > entry.uncompressedSize || realTotal > limits.maxTotalBytes) {
              cb(new UserError(t('{0} : taille réelle supérieure à la taille annoncée.', t(ZIP_REFUSED)), t('N\'utilise pas cette archive.')));
              return;
            }
            cb(null, chunk);
          },
        });
        await pipeline(rs, counter, fs.createWriteStream(target, { flags: 'wx' }));
        written.push(parts.join('/'));
        onProgress?.(index / Math.max(1, zip.entryCount));
      })().then(() => zip.readEntry(), fail);
    });
    zip.readEntry();
  });
  return written;
}

/** Extensions déjà compressées : stockées sans recompression (plus rapide). */
const STORED_EXT = new Set(['.mca', '.mcc', '.jar', '.zip', '.png', '.jpg', '.gz', '.ogg', '.dat', '.nbt', '.7z']);

/** Crée une archive zip à partir d'une liste de fichiers. */
export async function createZip(entries: { abs: string; rel: string }[], extraFiles: { rel: string; data: Buffer }[], outFile: string, onProgress?: (ratio: number) => void): Promise<void> {
  const z = new yazl.ZipFile();
  const out = fs.createWriteStream(outFile, { flags: 'wx' });
  const done = pipeline(z.outputStream, out);
  for (const x of extraFiles) z.addBuffer(x.data, x.rel, { compress: true });
  let i = 0;
  for (const e of entries) {
    checkEntryName(e.rel);
    z.addFile(e.abs, e.rel, { compress: !STORED_EXT.has(path.extname(e.rel).toLowerCase()) });
    i++;
    if (onProgress && i % 200 === 0) onProgress(i / entries.length);
  }
  z.end();
  await done;
}

export type { WalkEntry };

/** Lit une seule entrée texte d'une archive (taille limitée), ou null si absente. */
export function readZipEntryText(zipFile: string, entryName: string, maxBytes = 5 * 1024 * 1024): Promise<string | null> {
  return new Promise((resolve, reject) => {
    yauzl.open(zipFile, { lazyEntries: true, autoClose: true, validateEntrySizes: true }, (err, zip) => {
      if (err || !zip) return reject(err ?? new Error('zip'));
      let found = false;
      zip.on('error', reject);
      zip.on('end', () => {
        if (!found) resolve(null);
      });
      zip.on('entry', (entry: yauzl.Entry) => {
        if (entry.fileName !== entryName) return zip.readEntry();
        found = true;
        if (entry.uncompressedSize > maxBytes) {
          zip.close();
          return reject(new Error(t('entrée trop grosse')));
        }
        zip.openReadStream(entry, async (e, s) => {
          if (e || !s) return reject(e);
          const chunks: Buffer[] = [];
          for await (const c of s) chunks.push(c as Buffer);
          zip.close();
          resolve(Buffer.concat(chunks).toString('utf8'));
        });
      });
      zip.readEntry();
    });
  });
}
