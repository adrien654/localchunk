
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import * as crypto from 'node:crypto';
import yauzl from 'yauzl';
import type { BackupMeta, BackupVerifyResult, ServerConfig } from '../../shared/types';
import { UserError } from './errors';
import { copyDir, pathExists, readJson, renameWithRetry, rmrf, sha256File, walkFiles, writeJsonAtomic, type WalkEntry } from './fsSafe';
import { createZip, extractZipSafe } from './zip';
import type { ServerProcess } from './process';
import { formatBytes as fmt, t } from '../../shared/i18n';

export const MANIFEST_PATH = '__backup__/manifest.json';
const FORMAT = 1;
/**
 * Sauvegarde confirmée par le serveur (« Saved the world » jusqu'à Minecraft 1.12). Ligne reconnue EN ENTIER : un joueur
 * qui écrit « Saved the game » dans le chat ne peut pas faire copier le monde avant la fin de la sauvegarde.
 */
export const WORLD_SAVED = /^(?:\[[^\]]*\] ?)+: (?:System chat: )?(?:Saved the (?:game|world)|Sauvegarde terminée)[ .!]*$/;

interface Manifest {
  format: number;
  createdAt: string;
  server: BackupMeta['server'] & { id: string; name: string };
  /** Copie de la configuration du serveur côté application (RAM, port, lancement…). */
  config: Omit<ServerConfig, 'dir'>;
  files: { p: string; size: number; sha256: string }[];
}

/**
 * Fichiers jamais sauvegardés :
 * - journaux, rapports de crash, caches re-téléchargeables ;
 * - session.lock (verrouillé par Java pendant que le serveur tourne) ;
 * - tout ce qui ressemble à un secret (clé playit), même si rien ne devrait être là.
 */
export function isExcluded(rel: string, isDir: boolean): boolean {
  const lower = rel.toLowerCase();
  const name = lower.split('/').pop()!;
  if (isDir) {
    return ['logs', 'crash-reports', 'cache', '.mcmanager-runtime', 'debug'].includes(lower);
  }
  if (name === 'session.lock') return true;
  if (name.endsWith('.tmp') || name.endsWith('.part')) return true;
  if (name === 'playit.toml' || name.endsWith('.secret') || name.startsWith('playit')) return true;
  return false;
}

export type BackupPart = 'world' | 'mods' | 'configs';

const CONFIG_DIRS = new Set(['config', 'defaultconfigs', 'kubejs']);
const CONFIG_EXT = /\.(properties|json|json5|ya?ml|toml|txt|cfg|conf|ini)$/i;

/** Dossiers de monde (ceux qui contiennent un level.dat à leur racine). */
export function worldTops(rels: string[]): Set<string> {
  const out = new Set<string>();
  for (const r of rels) {
    const m = /^([^/]+)\/level\.dat$/.exec(r);
    if (m) out.add(m[1]!);
  }
  return out;
}

/**
 * Catégorie d'un fichier pour la restauration partielle :
 * world = mondes (Overworld, Nether, End) ; mods = mods/ et plugins/ avec leurs données ;
 * configs = config/, defaultconfigs/, kubejs/ et fichiers de config à la racine (server.properties, whitelist, ops, bans…) ;
 * server = le reste (jars, bibliothèques).
 */
export function categorize(rel: string, worlds: Set<string>): BackupPart | 'server' {
  const parts = rel.split('/');
  const top = parts[0]!.toLowerCase();
  if (parts.length > 1 && worlds.has(parts[0]!)) return 'world';
  if (parts.length > 1 && (top === 'mods' || top === 'plugins')) return 'mods';
  if (parts.length > 1 && CONFIG_DIRS.has(top)) return 'configs';
  if (parts.length === 1 && CONFIG_EXT.test(top)) return 'configs';
  return 'server';
}

export class BackupStore {
  /** Appelé après chaque backup créé avec succès. */
  onCreated: ((meta: BackupMeta) => void) | null = null;

  constructor(
    private backupsRoot: string,
    /** Dossier de travail sur le même disque que les serveurs (copie à chaud, restauration). */
    private readonly stagingRoot: string,
  ) {}

  get root(): string {
    return this.backupsRoot;
  }

  setRoot(root: string): void {
    this.backupsRoot = root;
  }

  private dirFor(serverId: string): string {
    if (!/^[a-z0-9-]{6,40}$/.test(serverId)) throw new Error(t('serverId invalide'));
    return path.join(this.backupsRoot, serverId);
  }

  async checkDestination(estimatedBytes: number): Promise<void> {
    try {
      await fsp.mkdir(this.backupsRoot, { recursive: true });
    } catch {
      throw new UserError(t('Le dossier de backup est introuvable ou inaccessible.'), t('Si c\'est un disque externe, vérifie qu\'il est bien branché, puis réessaie.'));
    }
    const st = await fsp.statfs(this.backupsRoot);
    const free = st.bavail * st.bsize;
    if (free < estimatedBytes * 1.1 + 200 * 1024 * 1024) {
      throw new UserError(
        t('Pas assez de place dans le dossier de backup ({0} libres, environ {1} nécessaires).', fmt(free), fmt(estimatedBytes)),
        t('Libère de la place, supprime d\'anciens backups non épinglés ou choisis un autre dossier de backup.'),
      );
    }
  }

  async list(serverId: string): Promise<BackupMeta[]> {
    const dir = this.dirFor(serverId);
    if (!(await pathExists(dir))) return [];
    const out: BackupMeta[] = [];
    for (const f of await fsp.readdir(dir)) {
      if (!f.endsWith('.json')) continue;
      const m = await readJson<BackupMeta | null>(path.join(dir, f), null).catch(() => null);
      if (m && m.serverId === serverId) out.push(m);
    }
    return out.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  }

  async get(serverId: string, backupId: string): Promise<BackupMeta> {
    if (!/^[0-9TZ-]{15,30}-[a-f0-9]{6}$/.test(backupId)) throw new UserError(t('Backup introuvable.'), t('Actualise la liste des backups.'));
    const m = await readJson<BackupMeta | null>(path.join(this.dirFor(serverId), `${backupId}.json`), null);
    if (!m) throw new UserError(t('Backup introuvable.'), t('Actualise la liste des backups ; le disque de backup est peut-être débranché.'));
    return m;
  }

  async update(meta: BackupMeta): Promise<void> {
    await writeJsonAtomic(path.join(this.dirFor(meta.serverId), `${meta.id}.json`), meta);
  }

  async remove(meta: BackupMeta): Promise<void> {
    if (meta.pinned) throw new UserError(t('Ce backup est épinglé.'), t('Désépingle-le d\'abord si tu veux vraiment le supprimer.'));
    const dir = this.dirFor(meta.serverId);
    await fsp.rm(path.join(dir, meta.file), { force: true });
    await fsp.rm(path.join(dir, `${meta.id}.json`), { force: true });
  }

  /**
   * Crée un backup.
   * Serveur allumé : save-off → save-all flush → copie rapide → save-on (toujours, même en cas d'erreur),
   * puis compression depuis la copie.
   */
  async create(
    cfg: ServerConfig,
    opts: { kind: BackupMeta['kind']; label: string; note?: string; proc: ServerProcess | null; onProgress?: (step: string, r: number | null) => void; scope?: 'full' | 'configs' },
  ): Promise<BackupMeta> {
    const id = `${new Date().toISOString().replace(/[:.]/g, '-')}-${crypto.randomBytes(3).toString('hex')}`;
    const dir = this.dirFor(cfg.id);
    let sourceDir = cfg.dir;
    let staging: string | null = null;
    const scope = opts.scope ?? 'full';
    // Un backup « configs » ne touche pas au monde : pas besoin de save-off.
    const hot = scope === 'full' && !!opts.proc && opts.proc.state !== 'exited';
    const exclude = scope === 'full' ? isExcluded : (rel: string, isDir: boolean) => isExcluded(rel, isDir) || (!isDir && categorize(rel, new Set()) !== 'configs');

    const filesBefore = await walkFiles(cfg.dir, exclude);
    await this.checkDestination(filesBefore.reduce((a, f) => a + f.size, 0));
    await fsp.mkdir(dir, { recursive: true });

    if (hot) {
      const proc = opts.proc!;
      staging = path.join(this.stagingRoot, `backup-${id}`);
      opts.onProgress?.(t('Sauvegarde du monde en cours (save-all)'), null);
      try {
        proc.send('save-off');
        const saved = proc.waitForLine(WORLD_SAVED, 180_000);
        proc.send('save-all flush');
        if (!(await saved)) throw new UserError(t('Le serveur n\'a pas confirmé la sauvegarde du monde.'), t('Réessaie le backup ; si ça recommence, arrête le serveur et fais un backup serveur éteint.'));
        opts.onProgress?.(t('Copie des fichiers'), null);
        await copyDir(cfg.dir, staging, isExcluded);
      } catch (e) {
        if (staging) await rmrf(staging);
        throw e;
      } finally {
        try {
          if (proc.state !== 'exited') proc.send('save-on');
        } catch {
          /* le serveur s'est arrêté entre-temps */
        }
      }
      sourceDir = staging;
    }

    const zipName = `${id}.zip`;
    const zipPath = path.join(dir, zipName);
    const partPath = `${zipPath}.part`;
    try {
      const files = await walkFiles(sourceDir, exclude);
      opts.onProgress?.(t('Calcul des empreintes'), 0);
      const manifestFiles: Manifest['files'] = [];
      let i = 0;
      for (const f of files) {
        manifestFiles.push({ p: f.rel, size: f.size, sha256: await sha256File(f.abs) });
        if (++i % 100 === 0) opts.onProgress?.(t('Calcul des empreintes'), i / files.length);
      }
      // Never serialize credentials into portable backup archives.
      const { dir: _omit, discord: _secret, ...config } = cfg;
      const manifest: Manifest = {
        format: FORMAT,
        createdAt: new Date().toISOString(),
        server: { id: cfg.id, name: cfg.name, type: cfg.type, mcVersion: cfg.mcVersion, loaderVersion: cfg.loaderVersion, javaMajor: cfg.javaMajor },
        config,
        files: manifestFiles,
      };
      opts.onProgress?.(t('Compression'), 0);
      await createZip(files, [{ rel: MANIFEST_PATH, data: Buffer.from(JSON.stringify(manifest)) }], partPath, (r) => opts.onProgress?.(t('Compression'), r));
      await renameWithRetry(partPath, zipPath);
      opts.onProgress?.(t('Vérification'), null);
      const sha256 = await sha256File(zipPath);
      const size = (await fsp.stat(zipPath)).size;
      const meta: BackupMeta = {
        id,
        serverId: cfg.id,
        serverName: cfg.name,
        createdAt: manifest.createdAt,
        kind: opts.kind,
        label: opts.label,
        note: opts.note ?? '',
        pinned: false,
        sizeBytes: size,
        sha256,
        fileCount: files.length,
        hot,
        scope,
        server: manifest.server,
        file: zipName,
      };
      await this.update(meta);
      this.onCreated?.(meta);
      return meta;
    } catch (e) {
      await fsp.rm(partPath, { force: true });
      await fsp.rm(zipPath, { force: true });
      throw e;
    } finally {
      if (staging) await rmrf(staging);
    }
  }

  /** Vérifie l'empreinte de l'archive, puis celle de chaque fichier à l'intérieur. */
  async verify(meta: BackupMeta): Promise<BackupVerifyResult> {
    const zipPath = path.join(this.dirFor(meta.serverId), meta.file);
    if (!(await pathExists(zipPath))) return { ok: false, message: t('Fichier de backup introuvable (disque débranché ou fichier supprimé).') };
    const sha = await sha256File(zipPath);
    if (sha !== meta.sha256) return { ok: false, message: t('L\'archive a été modifiée ou abîmée depuis sa création (empreinte différente).') };
    try {
      const manifest = await readManifest(zipPath);
      const expected = new Map(manifest.files.map((f) => [f.p, f.sha256]));
      const seen = new Set<string>();
      await forEachEntry(zipPath, async (name, stream) => {
        if (name === MANIFEST_PATH || name.endsWith('/')) {
          stream.resume();
          return;
        }
        const h = crypto.createHash('sha256');
        for await (const chunk of stream) h.update(chunk as Buffer);
        if (expected.get(name) !== h.digest('hex')) throw new Error(t('fichier altéré : {0}', name));
        seen.add(name);
      });
      if (seen.size !== expected.size) return { ok: false, message: t('Des fichiers manquent dans l\'archive.') };
      return { ok: true, message: t('Backup intact : {0} fichiers vérifiés.', seen.size) };
    } catch (e) {
      return { ok: false, message: t('Backup abîmé : {0}', (e as Error).message) };
    }
  }

  /**
   * Restauration complète, serveur arrêté. Le backup de l'état actuel doit avoir été fait avant (par l'appelant).
   * Étapes : vérif empreinte archive → extraction protégée dans un dossier temporaire → vérif de chaque fichier
   * → échange des dossiers (l'ancien n'est supprimé qu'une fois le nouveau en place).
   */
  async restore(meta: BackupMeta, targetDir: string, onProgress?: (step: string, r: number | null) => void): Promise<Omit<ServerConfig, 'dir'>> {
    const zipPath = path.join(this.dirFor(meta.serverId), meta.file);
    if (!(await pathExists(zipPath))) throw new UserError(t('Fichier de backup introuvable.'), t('Si le backup est sur un disque externe, branche-le puis réessaie.'));
    onProgress?.(t('Vérification de l\'archive'), null);
    if ((await sha256File(zipPath)) !== meta.sha256) {
      throw new UserError(t('Restauration annulée : l\'archive est abîmée ou a été modifiée.'), t('Choisis un autre backup. Ton serveur actuel n\'a pas été touché.'));
    }
    const manifest = await readManifest(zipPath);
    if (manifest.format !== FORMAT || manifest.server.id !== meta.serverId) {
      throw new UserError(t('Ce backup ne correspond pas à ce serveur.'), t('Choisis un backup de ce serveur.'));
    }
    const work = path.join(this.stagingRoot, `restore-${meta.id}`);
    await rmrf(work);
    await fsp.mkdir(this.stagingRoot, { recursive: true });
    try {
      onProgress?.(t('Extraction'), 0);
      await extractZipSafe(zipPath, work, undefined, (r) => onProgress?.(t('Extraction'), r));
      await fsp.rm(path.join(work, '__backup__'), { recursive: true, force: true });
      onProgress?.(t('Vérification des fichiers'), null);
      const files = await walkFiles(work, () => false);
      const expected = new Map(manifest.files.map((f) => [f.p, f.sha256]));
      if (files.length !== expected.size) throw new UserError(t('Restauration annulée : le contenu du backup est incomplet.'), t('Choisis un autre backup. Ton serveur actuel n\'a pas été touché.'));
      for (const f of files) {
        if (expected.get(f.rel) !== (await sha256File(f.abs))) {
          throw new UserError(t('Restauration annulée : un fichier du backup est abîmé.'), t('Choisis un autre backup. Ton serveur actuel n\'a pas été touché.'));
        }
      }
      onProgress?.(t('Remplacement des fichiers'), null);
      const old = `${targetDir}.avant-restauration-${crypto.randomBytes(3).toString('hex')}`;
      const hadTarget = await pathExists(targetDir);
      if (hadTarget) await renameWithRetry(targetDir, old);
      try {
        await renameWithRetry(work, targetDir);
      } catch (e) {
        if (hadTarget) await renameWithRetry(old, targetDir); // on remet l'ancien
        throw e;
      }
      if (hadTarget) await rmrf(old);
      return manifest.config;
    } finally {
      await rmrf(work);
    }
  }
}

/**
 * Restauration partielle (serveur arrêté) : seules les catégories choisies sont remplacées.
 * Même vérifications que la restauration complète (empreinte de l'archive, puis de chaque fichier).
 */
export async function restorePartialFrom(store: BackupStore, meta: BackupMeta, targetDir: string, partsWanted: BackupPart[], stagingRoot: string, onProgress?: (step: string, r: number | null) => void): Promise<number> {
  const zipPath = path.join(store.root, meta.serverId, meta.file);
  if (!(await pathExists(zipPath))) throw new UserError(t('Fichier de backup introuvable.'), t('Si le backup est sur un disque externe, branche-le puis réessaie.'));
  onProgress?.(t('Vérification de l\'archive'), null);
  if ((await sha256File(zipPath)) !== meta.sha256) throw new UserError(t('Restauration annulée : l\'archive est abîmée ou a été modifiée.'), t('Choisis un autre backup. Ton serveur n\'a pas été touché.'));
  const manifest = await readManifest(zipPath);
  if (manifest.server.id !== meta.serverId) throw new UserError(t('Ce backup ne correspond pas à ce serveur.'), t('Choisis un backup de ce serveur.'));
  const work = path.join(stagingRoot, `partial-${meta.id}`);
  await rmrf(work);
  await fsp.mkdir(stagingRoot, { recursive: true });
  try {
    onProgress?.(t('Extraction'), 0);
    await extractZipSafe(zipPath, work, undefined, (r) => onProgress?.(t('Extraction'), r));
    await fsp.rm(path.join(work, '__backup__'), { recursive: true, force: true });
    const files = await walkFiles(work, () => false);
    const expected = new Map(manifest.files.map((f) => [f.p, f.sha256]));
    for (const f of files) {
      if (expected.get(f.rel) !== (await sha256File(f.abs))) throw new UserError(t('Restauration annulée : un fichier du backup est abîmé.'), t('Choisis un autre backup. Ton serveur n\'a pas été touché.'));
    }
    const backupWorlds = worldTops(files.map((f) => f.rel));
    const current = await walkFiles(targetDir, isExcluded);
    const currentWorlds = worldTops(current.map((f) => f.rel));
    const wanted = new Set<string>(partsWanted);
    onProgress?.(t('Remplacement des fichiers'), null);
    // 1) retirer l'état actuel des catégories choisies
    for (const f of current) {
      const cat = categorize(f.rel, new Set([...currentWorlds, ...backupWorlds]));
      if (wanted.has(cat)) await fsp.rm(f.abs, { force: true });
    }
    // 2) remettre celles du backup
    let n = 0;
    for (const f of files) {
      if (!wanted.has(categorize(f.rel, backupWorlds))) continue;
      const dest = path.join(targetDir, ...f.rel.split('/'));
      await fsp.mkdir(path.dirname(dest), { recursive: true });
      await fsp.copyFile(f.abs, dest);
      n++;
    }
    return n;
  } finally {
    await rmrf(work);
  }
}

async function readManifest(zipPath: string): Promise<Manifest> {
  let found: Manifest | null = null;
  await forEachEntry(zipPath, async (name, stream) => {
    if (name !== MANIFEST_PATH) {
      stream.resume();
      return;
    }
    const chunks: Buffer[] = [];
    let total = 0;
    for await (const c of stream) {
      total += (c as Buffer).length;
      if (total > 100 * 1024 * 1024) throw new Error(t('manifeste trop gros'));
      chunks.push(c as Buffer);
    }
    found = JSON.parse(Buffer.concat(chunks).toString('utf8')) as Manifest;
  });
  if (!found) throw new UserError(t('Ce backup n\'a pas de manifeste : il n\'a pas été créé par cette application.'), t('Choisis un autre backup.'));
  return found;
}

function forEachEntry(zipPath: string, fn: (name: string, stream: NodeJS.ReadableStream) => Promise<void>): Promise<void> {
  return new Promise((resolve, reject) => {
    yauzl.open(zipPath, { lazyEntries: true, autoClose: true, strictFileNames: true, validateEntrySizes: true }, (err, zip) => {
      if (err || !zip) return reject(err ?? new Error('zip'));
      zip.on('error', reject);
      zip.on('end', () => resolve());
      zip.on('entry', (entry: yauzl.Entry) => {
        if (entry.fileName.endsWith('/')) return zip.readEntry();
        zip.openReadStream(entry, (e, s) => {
          if (e || !s) {
            zip.close();
            return reject(e);
          }
          fn(entry.fileName, s).then(
            () => zip.readEntry(),
            (er) => {
              zip.close();
              reject(er);
            },
          );
        });
      });
      zip.readEntry();
    });
  });
}

export type { WalkEntry };
