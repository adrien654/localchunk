/**
 * Mises à jour automatiques de LocalChunk (Serveur et Client), version installée ET portable.
 *
 * Sécurité (sans certificat payant) :
 *  - Le manifeste « localchunk-update.json » est signé Ed25519 par la clé privée du projet, gardée HORS
 *    du dépôt. La clé publique est intégrée à l'app : un compte GitHub piraté ne suffit pas à pousser
 *    une fausse mise à jour.
 *  - Chaque fichier est vérifié (SHA-512 + taille, listés dans le manifeste signé) avant d'être lancé.
 *  - Version strictement plus récente uniquement (pas de retour vers une ancienne version vulnérable).
 *  - Téléchargements : HTTPS, liste blanche d'hôtes (api.github.com, github.com, stockage GitHub).
 */
import { EventEmitter } from 'node:events';
import { spawn } from 'node:child_process';
import { verify, createHash, randomBytes } from 'node:crypto';
import * as fs from 'node:fs';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { downloadFile, getJson, getText } from '../core/download';
import { GITHUB_REPO, UPDATE_PUBLIC_KEY } from '../../shared/project';
import { t } from '../../shared/i18n';

export type UpdateStatus = 'disabled' | 'idle' | 'checking' | 'up-to-date' | 'downloading' | 'ready' | 'error';
export interface UpdateView {
  status: UpdateStatus;
  current: string;
  available: string | null;
  notes: string | null;
  progress: number | null;
  error: string | null;
  auto: boolean;
  portable: boolean;
  checkedAt: string | null;
  /** Linux .deb : installation par le système, l'utilisateur télécharge lui-même (lien). */
  manualUrl: string | null;
}

export interface Manifest {
  product: 'localchunk';
  version: string;
  date: string;
  notes?: string;
  files: Record<string, { name: string; sha512: string; size: number }>;
}

const MANIFEST = 'localchunk-update.json';
const NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,120}\.(exe|AppImage|deb)$/;
const VERSION_RE = /^\d{1,4}\.\d{1,4}\.\d{1,4}$/;
const CHECK_EVERY = 6 * 3600_000;

/** Exe portable lancé (variable posée par le lanceur portable), validé : un .exe qui existe. */
export function portableExePath(): string | null {
  // Windows portable : PORTABLE_EXECUTABLE_FILE ; Linux AppImage : APPIMAGE (posées par le lanceur).
  const p = process.platform === 'win32' ? process.env.PORTABLE_EXECUTABLE_FILE ?? '' : process.env.APPIMAGE ?? '';
  const ext = process.platform === 'win32' ? /\.exe$/i : /\.AppImage$/;
  return path.isAbsolute(p) && ext.test(p) && fs.existsSync(p) ? p : null;
}

/** Clé du fichier à télécharger dans le manifeste, ou null si l'installation est gérée par le système (.deb). */
export function updateKind(portable: boolean): 'setup' | 'portable' | 'appimage' | null {
  if (process.platform === 'win32') return portable ? 'portable' : 'setup';
  return portable ? 'appimage' : null;
}

export function newer(a: string, b: string): boolean {
  const x = a.split('.').map(Number);
  const y = b.split('.').map(Number);
  for (let i = 0; i < 3; i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  return false;
}

/** Vérifie signature + forme du manifeste. Exporté pour les tests. */
export function verifyManifest(text: string, sigB64: string, publicKey = UPDATE_PUBLIC_KEY): Manifest {
  const sig = Buffer.from(sigB64.trim(), 'base64');
  if (sig.length !== 64 || !verify(null, Buffer.from(text, 'utf8'), publicKey, sig)) throw new Error(t('signature de mise à jour invalide'));
  const m = JSON.parse(text) as Manifest;
  if (m.product !== 'localchunk' || !VERSION_RE.test(m.version) || !m.files || typeof m.files !== 'object') throw new Error(t('manifeste de mise à jour invalide'));
  for (const f of Object.values(m.files)) {
    if (!NAME_RE.test(f.name) || !/^[a-f0-9]{128}$/.test(f.sha512) || !Number.isInteger(f.size) || f.size <= 0 || f.size > 1024 ** 3) throw new Error(t('fichier de mise à jour invalide'));
  }
  return m;
}

/**
 * Une publication signée plus ancienne que la dernière déjà vue = réponse périmée ou manipulée pour cacher
 * une mise à jour. Renvoie la plus récente des deux.
 */
export function assertNotOlder(seen: string | null, version: string): string {
  if (seen && VERSION_RE.test(seen) && newer(seen, version)) throw new Error(t('manifeste de mise à jour invalide'));
  return version;
}

/** Reject any changed, missing or linked file just before it can be executed. */
export async function assertUpdateFile(file: string, expected: { size: number; sha512: string }): Promise<void> {
  const stat = await fsp.lstat(file);
  if (!stat.isFile() || stat.isSymbolicLink() || stat.size !== expected.size) throw new Error(t('Fichier de mise à jour modifié.'));
  const h = createHash('sha512');
  for await (const chunk of fs.createReadStream(file)) h.update(chunk);
  if (h.digest('hex') !== expected.sha512.toLowerCase()) throw new Error(t('Empreinte de mise à jour invalide.'));
}

interface GhRelease {
  tag_name: string;
  draft: boolean;
  prerelease: boolean;
  assets: { name: string; browser_download_url: string; size: number }[];
}

export class Updater extends EventEmitter {
  private view: UpdateView;
  private readyFile: string | null = null;
  private readyHash: { size: number; sha512: string } | null = null;
  private timer: NodeJS.Timeout | null = null;
  private readonly settingsFile: string;
  private readonly dir: string;

  constructor(
    private readonly o: {
      /** 'serveur' ou 'client' : choisit le bon fichier dans le manifeste. */
      app: 'serveur' | 'client';
      current: string;
      dataDir: string;
      log: (m: string) => void;
      /** Chemin de l'exe portable (variable PORTABLE_EXECUTABLE_FILE), sinon null. */
      portableExe: string | null;
      repo?: string;
      publicKey?: string;
    },
  ) {
    super();
    this.dir = path.join(o.dataDir, 'updates');
    this.settingsFile = path.join(o.dataDir, 'update-settings.json');
    let auto = true;
    try {
      auto = (JSON.parse(fs.readFileSync(this.settingsFile, 'utf8')) as { auto?: boolean }).auto !== false;
    } catch {
      /* défaut : automatique */
    }
    this.view = { status: this.repo ? 'idle' : 'disabled', current: o.current, available: null, notes: null, progress: null, error: null, auto, portable: !!o.portableExe, checkedAt: null, manualUrl: null };
  }

  private get repo(): string {
    const r = this.o.repo ?? GITHUB_REPO;
    return /^[A-Za-z0-9_.-]{1,39}\/[A-Za-z0-9_.-]{1,100}$/.test(r) ? r : '';
  }

  getView(): UpdateView {
    return { ...this.view };
  }

  private set(p: Partial<UpdateView>): void {
    this.view = { ...this.view, ...p };
    this.emit('changed', this.getView());
  }

  /** Démarrage : nettoie l'ancienne version portable, puis vérifie après un délai (le lancement reste rapide). */
  start(delayMs = 15_000): void {
    if (this.o.portableExe) void fsp.rm(`${this.o.portableExe}.old`, { force: true }).catch(() => undefined);
    if (!this.repo) return;
    setTimeout(() => void this.check(), delayMs).unref();
    this.timer = setInterval(() => void this.check(), CHECK_EVERY);
    this.timer.unref();
  }

  async setAuto(on: boolean): Promise<void> {
    await fsp.mkdir(path.dirname(this.settingsFile), { recursive: true });
    await fsp.writeFile(this.settingsFile, JSON.stringify({ auto: on }));
    this.set({ auto: on });
  }

  async check(manual = false): Promise<UpdateView> {
    if (!this.repo) return this.getView();
    if (this.view.status === 'checking' || this.view.status === 'downloading' || this.view.status === 'ready') return this.getView();
    this.set({ status: 'checking', error: null });
    try {
      const rel = await getJson<GhRelease>(`https://api.github.com/repos/${this.repo}/releases/latest`, 2 * 1024 * 1024);
      const asset = (n: string) => rel.assets.find((a) => a.name === n);
      const mAsset = asset(MANIFEST);
      const sAsset = asset(`${MANIFEST}.sig`);
      if (rel.draft || rel.prerelease || !mAsset || !sAsset) throw new Error(t('aucune mise à jour publiée'));
      const manifest = verifyManifest(await getText(mAsset.browser_download_url, 256 * 1024), await getText(sAsset.browser_download_url, 1024), this.o.publicKey);
      const seenFile = path.join(this.o.dataDir, 'update-seen.json');
      const seen = await fsp.readFile(seenFile, 'utf8').then((x) => String((JSON.parse(x) as { version?: unknown }).version), () => null);
      const top = assertNotOlder(seen, manifest.version);
      if (top !== seen) await fsp.writeFile(seenFile, JSON.stringify({ version: top })).catch(() => undefined);
      this.set({ checkedAt: new Date().toISOString() });
      if (!newer(manifest.version, this.o.current)) {
        this.set({ status: 'up-to-date', available: null });
        return this.getView();
      }
      this.set({ available: manifest.version, notes: (manifest.notes ?? '').slice(0, 2000) || null });
      if (!updateKind(!!this.o.portableExe)) {
        // .deb : on prévient seulement (l'installation demande les droits administrateur du système).
        this.set({ status: 'idle', manualUrl: `https://github.com/${this.repo}/releases/latest` });
        return this.getView();
      }
      if (!this.view.auto && !manual) {
        this.set({ status: 'idle' });
        return this.getView();
      }
      await this.download(manifest, rel);
    } catch (e) {
      this.o.log(`mise à jour : ${(e as Error).message}`);
      this.set({ status: 'error', error: 'Vérification des mises à jour impossible pour le moment.' });
    }
    return this.getView();
  }

  private async download(m: Manifest, rel: GhRelease): Promise<void> {
    const key = `${this.o.app}-${updateKind(!!this.o.portableExe)}`;
    const f = m.files[key];
    const a = f && rel.assets.find((x) => x.name === f.name);
    if (!f || !a) throw new Error(t('fichier {0} absent de la publication', key));
    this.set({ status: 'downloading', progress: 0 });
    await fsp.mkdir(this.dir, { recursive: true });
    for (const old of await fsp.readdir(this.dir).catch(() => [] as string[])) await fsp.rm(path.join(this.dir, old), { force: true }).catch(() => undefined);
    const dest = path.join(this.dir, f.name);
    await downloadFile({ url: a.browser_download_url, dest, expected: { algo: 'sha512', value: f.sha512 }, expectedSize: f.size, onProgress: (r) => this.set({ progress: r }) });
    this.readyFile = dest;
    this.readyHash = { size: f.size, sha512: f.sha512 };
    this.o.log(`mise à jour ${m.version} téléchargée et vérifiée (signature + SHA-512)`);
    this.set({ status: 'ready', progress: 1 });
  }

  isReady(): boolean {
    return this.view.status === 'ready' && !!this.readyFile && !!this.readyHash;
  }

  /**
   * Lance l'installation (l'app doit quitter juste après).
   * Installée : installeur officiel en silencieux, qui relance l'app. Portable : remplace l'exe puis le relance.
   */
  async apply(): Promise<boolean> {
    if (!this.isReady()) return false;
    const file = this.readyFile!;
    const expected = this.readyHash!;
    try { await assertUpdateFile(file, expected); }
    catch {
      this.readyFile = null; this.readyHash = null;
      this.set({ status: 'error', error: t('Le fichier de mise à jour a été modifié. Téléchargement à refaire.') });
      return false;
    }
    if (this.o.portableExe) {
      const exe = this.o.portableExe;
      const candidate = `${exe}.${randomBytes(8).toString('hex')}.new`;
      // Prepare and validate the replacement before changing the old executable.
      await fsp.copyFile(file, candidate, fs.constants.COPYFILE_EXCL);
      try {
        await assertUpdateFile(candidate, expected);
        if (process.platform !== 'win32') await fsp.chmod(candidate, 0o755);
        await fsp.rm(`${exe}.old`, { force: true }).catch(() => undefined);
        await fsp.rename(exe, `${exe}.old`);
        try { await fsp.rename(candidate, exe); }
        catch (e) { await fsp.rename(`${exe}.old`, exe).catch(() => undefined); throw e; }
      } finally { await fsp.rm(candidate, { force: true }).catch(() => undefined); }
      spawn(exe, [], { detached: true, stdio: 'ignore', windowsHide: false }).unref();
    } else {
      spawn(file, ['/S', '--updated', '--force-run'], { detached: true, stdio: 'ignore' }).unref();
    }
    this.o.log('mise à jour : installation lancée');
    return true;
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
  }
}
