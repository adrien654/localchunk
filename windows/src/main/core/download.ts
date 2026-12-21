import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import * as crypto from 'node:crypto';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { Transform } from 'node:stream';
import { UserError } from './errors';
import { renameWithRetry } from './fsSafe';
import { PROJECT_URL } from '../../shared/project';
import { t } from '../../shared/i18n';

/**
 * Domaines officiels autorisés. Toute URL (y compris après redirection) doit être en HTTPS
 * et appartenir exactement à l'un de ces hôtes.
 */
export const ALLOWED_HOSTS: ReadonlySet<string> = new Set([
  // Mojang
  'piston-meta.mojang.com',
  'piston-data.mojang.com',
  'launchermeta.mojang.com',
  'launcher.mojang.com',
  // PaperMC
  'fill.papermc.io',
  'fill-data.papermc.io',
  // Purpur
  'api.purpurmc.org',
  // Fabric
  'meta.fabricmc.net',
  'maven.fabricmc.net',
  // Forge
  'files.minecraftforge.net',
  'maven.minecraftforge.net',
  // NeoForge
  'maven.neoforged.net',
  // Java (Eclipse Adoptium) — les binaires sont hébergés sur GitHub
  'api.adoptium.net',
  'github.com',
  'objects.githubusercontent.com',
  'release-assets.githubusercontent.com',
  // playit.gg : API officielle (liaison du compte uniquement)
  'api.playit.gg',
  // Modrinth : recherche et téléchargement des mods / plugins (fichiers vérifiés en SHA-512)
  'api.modrinth.com',
  'cdn.modrinth.com',
  // Serveurs hybrides : liste des releases Arclight (API GitHub, lecture seule) et Youer (MohistMC)
  'api.github.com',
  'api.mohistmc.com',
  'mohistmc.com',
]);

/** User-Agent identifiant le logiciel, sans aucune donnée personnelle (exigé par PaperMC et Modrinth). */
export const USER_AGENT = `LocalChunk/1 (logiciel libre${PROJECT_URL ? `; +${PROJECT_URL}` : ''})`;

export type HashAlgo = 'sha256' | 'sha512' | 'sha1' | 'md5';

export interface ExpectedHash {
  algo: HashAlgo;
  value: string;
}

export type Verification = 'strong' | 'weak' | 'none';

export interface DownloadResult {
  file: string;
  sha256: string;
  size: number;
  verification: Verification;
}

export function checkUrl(raw: string): URL {
  let u: URL;
  try {
    u = new URL(raw);
  } catch {
    throw new UserError(t('Adresse de téléchargement invalide.'), t('Réessaie plus tard ; si le problème persiste, la source officielle a peut-être changé.'));
  }
  if (u.protocol !== 'https:') {
    throw new UserError(t('Téléchargement refusé : la source n\'utilise pas HTTPS.'), t('Seules les sources officielles en HTTPS sont autorisées.'));
  }
  if (!ALLOWED_HOSTS.has(u.hostname.toLowerCase()) || u.username || u.password || (u.port && u.port !== '443')) {
    throw new UserError(t('Téléchargement refusé : « {0} » n\'est pas une source officielle autorisée.', u.hostname), t('Seules les sources officielles connues sont autorisées.'));
  }
  return u;
}

const MAX_REDIRECTS = 5;

/**
 * Délai d'inactivité : la requête est annulée seulement si AUCUNE donnée n'arrive pendant `ms`
 * (un gros téléchargement lent mais actif n'est jamais coupé).
 */
export class IdleTimeout {
  readonly controller = new AbortController();
  private timer: NodeJS.Timeout | null = null;
  constructor(private readonly ms: number) {
    this.touch();
  }
  touch(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => this.controller.abort(new DOMException(t('Aucune donnée reçue'), 'TimeoutError')), this.ms);
  }
  clear(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
  }
}

async function fetchFollow(raw: string, idle: IdleTimeout): Promise<Response> {
  let url = checkUrl(raw);
  for (let i = 0; i <= MAX_REDIRECTS; i++) {
    const res = await fetch(url, {
      redirect: 'manual',
      headers: { 'User-Agent': USER_AGENT, Accept: '*/*' },
      signal: idle.controller.signal,
    });
    idle.touch();
    if (res.status >= 300 && res.status < 400) {
      const loc = res.headers.get('location');
      await res.body?.cancel();
      if (!loc) throw new UserError(t('Le serveur de téléchargement a répondu de façon inattendue.'), t('Réessaie plus tard.'));
      url = checkUrl(new URL(loc, url).toString()); // la redirection doit aussi être autorisée
      continue;
    }
    if (!res.ok) {
      await res.body?.cancel();
      if (res.status === 404) throw new UserError(t('Fichier introuvable sur la source officielle.'), t('Cette version n\'existe peut-être plus ; choisis-en une autre.'));
      if (res.status === 429) throw new UserError(t('Trop de requêtes envoyées à la source officielle.'), t('Attends une minute puis réessaie.'));
      throw new UserError(t('La source officielle a répondu avec une erreur ({0}).', res.status), t('Réessaie dans quelques minutes.'));
    }
    return res;
  }
  throw new UserError(t('Trop de redirections lors du téléchargement.'), t('Réessaie plus tard.'));
}

export async function getJson<T>(url: string, maxBytes = 20 * 1024 * 1024): Promise<T> {
  const text = await getText(url, maxBytes);
  try {
    return JSON.parse(text) as T;
  } catch {
    throw new UserError(t('Réponse illisible de la source officielle.'), t('Réessaie plus tard.'));
  }
}

/**
 * Nouvelles tentatives en cas de coupure réseau passagère (jamais sur une erreur définitive :
 * empreinte fausse, fichier introuvable, domaine refusé… qui sont des UserError).
 */
export async function withRetry<T>(fn: () => Promise<T>, tries = 3): Promise<T> {
  for (let i = 1; ; i++) {
    try {
      return await fn();
    } catch (e) {
      if (e instanceof UserError || i >= tries) throw e;
      await new Promise((r) => setTimeout(r, 2000 * i));
    }
  }
}

export function getText(url: string, maxBytes = 20 * 1024 * 1024): Promise<string> {
  return withRetry(() => getTextOnce(url, maxBytes));
}

async function getTextOnce(url: string, maxBytes: number): Promise<string> {
  const idle = new IdleTimeout(30_000);
  try {
    return await readText(await fetchFollow(url, idle), idle, maxBytes);
  } finally {
    idle.clear();
  }
}

async function readText(res: Response, idle: IdleTimeout, maxBytes: number): Promise<string> {
  const len = Number(res.headers.get('content-length') ?? '0');
  if (len > maxBytes) throw new UserError(t('Réponse trop volumineuse.'), t('Réessaie plus tard.'));
  const reader = res.body!.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    idle.touch();
    if (done) break;
    total += value.byteLength;
    if (total > maxBytes) {
      await reader.cancel();
      throw new UserError(t('Réponse trop volumineuse.'), t('Réessaie plus tard.'));
    }
    chunks.push(value);
  }
  return Buffer.concat(chunks).toString('utf8');
}

export interface DownloadOptions {
  url: string;
  dest: string;
  expected: ExpectedHash | null;
  expectedSize?: number;
  maxBytes?: number;
  onProgress?: (ratio: number | null) => void;
}

/**
 * Télécharge dans un fichier temporaire, calcule les empreintes au fil de l'eau,
 * compare au hash attendu, puis déplace vers `dest`. En cas d'écart, le fichier est supprimé.
 */
export function downloadFile(opts: DownloadOptions): Promise<DownloadResult> {
  // Executable components must have a well-formed official checksum.
  const lengths = { sha256: 64, sha512: 128, sha1: 40, md5: 32 };
  if (!opts.expected || !Object.hasOwn(lengths, opts.expected.algo) || opts.expected.value.length !== lengths[opts.expected.algo] || !/^[a-f0-9]+$/i.test(opts.expected.value)) {
    return Promise.reject(new UserError(t('Empreinte officielle manquante ou invalide.'), t('Téléchargement refusé par sécurité.')));
  }
  return withRetry(() => downloadFileOnce(opts));
}

async function downloadFileOnce(opts: DownloadOptions): Promise<DownloadResult> {
  const maxBytes = opts.maxBytes ?? 1024 * 1024 * 1024;
  await fsp.mkdir(path.dirname(opts.dest), { recursive: true });
  const tmp = `${opts.dest}.${crypto.randomBytes(6).toString('hex')}.part`;
  const idle = new IdleTimeout(60_000);
  try {
    return await downloadWith(opts, idle, tmp, maxBytes);
  } finally {
    idle.clear();
  }
}

async function downloadWith(opts: DownloadOptions, idle: IdleTimeout, tmp: string, maxBytes: number): Promise<DownloadResult> {
  const res = await fetchFollow(opts.url, idle);
  const total = Number(res.headers.get('content-length') ?? '0') || opts.expectedSize || 0;
  if (total > maxBytes) throw new UserError(t('Fichier trop volumineux.'), t('Le fichier dépasse la taille maximale autorisée.'));

  const h256 = crypto.createHash('sha256');
  const hExp = opts.expected && opts.expected.algo !== 'sha256' ? crypto.createHash(opts.expected.algo) : null;
  let received = 0;
  let lastReport = 0;
  const meter = new Transform({
    transform(chunk: Buffer, _enc, cb) {
      received += chunk.length;
      idle.touch();
      if (received > maxBytes) {
        cb(new UserError(t('Fichier trop volumineux.'), t('Le fichier dépasse la taille maximale autorisée.')));
        return;
      }
      h256.update(chunk);
      hExp?.update(chunk);
      const now = Date.now();
      if (opts.onProgress && now - lastReport > 250) {
        lastReport = now;
        opts.onProgress(total ? Math.min(1, received / total) : null);
      }
      cb(null, chunk);
    },
  });
  try {
    await pipeline(Readable.fromWeb(res.body as import('node:stream/web').ReadableStream), meter, fs.createWriteStream(tmp));
  } catch (e) {
    await fsp.rm(tmp, { force: true });
    throw e;
  }
  const sha256 = h256.digest('hex');
  let verification: Verification = 'none';
  if (opts.expected) {
    const actual = opts.expected.algo === 'sha256' ? sha256 : hExp!.digest('hex');
    if (actual.toLowerCase() !== opts.expected.value.toLowerCase()) {
      await fsp.rm(tmp, { force: true });
      throw new UserError(
        t('Le fichier téléchargé ne correspond pas à l\'empreinte officielle : il a été supprimé par sécurité.'),
        t('Le téléchargement a peut-être été corrompu. Réessaie ; si ça recommence, n\'utilise pas cette version.'),
      );
    }
    verification = opts.expected.algo === 'sha256' || opts.expected.algo === 'sha512' ? 'strong' : 'weak';
  }
  if (opts.expectedSize && received !== opts.expectedSize) {
    await fsp.rm(tmp, { force: true });
    throw new UserError(t('Le fichier téléchargé est incomplet.'), t('Réessaie le téléchargement.'));
  }
  await renameWithRetry(tmp, opts.dest);
  opts.onProgress?.(1);
  return { file: opts.dest, sha256, size: received, verification };
}

/**
 * POST JSON vers une API autorisée (utilisé uniquement pour la liaison du compte playit.gg).
 * Pas de redirection suivie, réponse limitée à 1 Mo.
 */
export async function postJson<T>(url: string, body: unknown): Promise<T> {
  const u = checkUrl(url);
  const res = await fetch(u, {
    method: 'POST',
    redirect: 'error',
    headers: { 'User-Agent': USER_AGENT, 'Content-Type': 'application/json', Accept: 'application/json' },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(20_000),
  });
  if (res.status === 429) throw new UserError(t('Trop de requêtes envoyées à playit.gg.'), t('Attends une minute puis réessaie.'));
  const text = await res.text();
  if (text.length > 1024 * 1024) throw new UserError(t('Réponse trop volumineuse.'), t('Réessaie plus tard.'));
  try {
    return JSON.parse(text) as T;
  } catch {
    throw new UserError(t('Réponse illisible de playit.gg ({0}).', res.status), t('Réessaie plus tard.'));
  }
}
