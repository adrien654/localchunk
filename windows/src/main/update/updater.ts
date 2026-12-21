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
import { powershellExe } from '../core/winpaths';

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
}

export interface Manifest {
  product: 'localchunk';
  version: string;
  date: string;
  notes?: string;
  files: Record<string, { name: string; sha512: string; size: number }>;
}

const MANIFEST = 'localchunk-update.json';
// Le manifeste commun liste aussi les paquets Linux : ils doivent être acceptés (sans être utilisés ici).
const NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,120}\.(exe|AppImage|deb)$/;
const VERSION_RE = /^\d{1,4}\.\d{1,4}\.\d{1,4}$/;
const CHECK_EVERY = 6 * 3600_000;

/**
 * Remplacement de l'exe portable. Le lanceur portable garde son .exe ouvert tant que l'app tourne :
 * Windows refuse alors de le renommer. Ce script attend la fin de l'app (et du lanceur), remplace l'exe
 * (avec retour à l'ancien en cas d'échec), puis relance l'app. Chemins passés par des variables
 * d'environnement, jamais insérés dans le texte du script. Le script est donné directement à PowerShell : aucun
 * fichier .ps1 qu'un autre programme pourrait remplacer juste avant l'exécution.
 */
export const PORTABLE_APPLY_PS = [
  '$AppPid = [int]$env:LC_APP_PID; $StubPid = [int]$env:LC_STUB_PID; $Src = $env:LC_SRC; $Dst = $env:LC_DST; $Log = $env:LC_LOG; $Hash = $env:LC_HASH; $Size = [long]$env:LC_SIZE',
  'Get-ChildItem env:LC_* | Remove-Item',
  "function L($m) { try { Add-Content -LiteralPath $Log -Value ((Get-Date -Format o) + ' ' + $m) -Encoding UTF8 } catch {} }",
  'function Get-Sha512($f) { $s = [IO.File]::OpenRead($f); try { return [BitConverter]::ToString((New-Object Security.Cryptography.SHA512CryptoServiceProvider).ComputeHash($s)).Replace("-", "") } finally { $s.Close() } }',
  "L 'attente de la fermeture de LocalChunk'",
  'try { $p = Get-Process -Id $AppPid -ErrorAction SilentlyContinue; if ($p) { [void]$p.WaitForExit(60000) } } catch {}',
  // Le lanceur n'est attendu que s'il s'agit bien de l'exe à remplacer (un PID peut être réutilisé).
  'try { $s = Get-Process -Id $StubPid -ErrorAction SilentlyContinue; if ($s -and $s.Path -eq $Dst) { [void]$s.WaitForExit(60000) } } catch {}',
  '$new = "$Dst.new"; $old = "$Dst.old"; $ok = $false',
  'for ($i = 0; $i -lt 40 -and -not $ok; $i++) {',
  '  try {',
  '    Copy-Item -LiteralPath $Src -Destination $new -Force -ErrorAction Stop',
  '    if ((Get-Item -LiteralPath $new).Length -ne $Size -or (Get-Sha512 $new) -ne $Hash) { throw "Mise a jour modifiee" }',
  '    if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction Stop }',
  '    Move-Item -LiteralPath $Dst -Destination $old -ErrorAction Stop',
  '    try { Move-Item -LiteralPath $new -Destination $Dst -ErrorAction Stop } catch { Move-Item -LiteralPath $old -Destination $Dst; throw }',
  '    $ok = $true',
  '  } catch { L ("essai " + $i + " : " + $_.Exception.Message); Start-Sleep -Milliseconds 500 }',
  '}',
  'if ($ok) { L \'exe remplacé\'; Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $Src -Force -ErrorAction SilentlyContinue }',
  "else { L 'remplacement impossible : ancienne version conservée'; Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue }",
  'Start-Process -FilePath $Dst',
].join('\r\n');

/**
 * Lance le remplacement en deux étapes. Windows PowerShell lancé « détaché » se ferme sans rien exécuter, et un
 * processus non détaché est tué avec l'app : une première commande, attendue ici, démarre donc le vrai script,
 * qui survit à la fermeture de l'app.
 */
const LAUNCH_PS = [
  '$i = New-Object System.Diagnostics.ProcessStartInfo',
  '$i.FileName = (Get-Process -Id $PID).Path',
  "$i.Arguments = '-NoLogo -NoProfile -NonInteractive -Command \"& ([scriptblock]::Create($env:LC_SCRIPT))\"'",
  '$i.UseShellExecute = $false',
  '$i.CreateNoWindow = $true',
  'if (-not [System.Diagnostics.Process]::Start($i)) { exit 1 }',
].join('; ');

export function applyPortable(p: { appPid: number; stubPid: number; src: string; dst: string; log: string; sha512: string; size: number }): Promise<void> {
  // PSModulePath hérité de PowerShell 7 : Windows PowerShell ne trouverait plus ses propres commandes.
  const inherited = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'psmodulepath'));
  const env = { ...inherited, LC_SCRIPT: PORTABLE_APPLY_PS, LC_APP_PID: String(p.appPid), LC_STUB_PID: String(p.stubPid), LC_SRC: p.src, LC_DST: p.dst, LC_LOG: p.log, LC_HASH: p.sha512, LC_SIZE: String(p.size) };
  return new Promise((resolve, reject) => {
    // Sans canal partagé (stdio) : sinon l'app attendrait la fin du script, qui attend lui-même celle de l'app.
    const p = spawn(powershellExe(), ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', LAUNCH_PS], { windowsHide: true, timeout: 30_000, stdio: 'ignore', env });
    p.once('error', reject);
    p.once('exit', (code) => (code === 0 ? resolve() : reject(new Error(`PowerShell : code ${code}`))));
  });
}

/**
 * Lanceur portable avec cache (voir scripts/patch-portable-template.mjs) : l'app est décompressée une fois
 * par version dans %LOCALAPPDATA%\\LocalChunk-portable\\<app>\\<id de build>. Supprime les versions
 * précédentes de CETTE app (le témoin d'abord : une copie incomplète sera re-décompressée, jamais lancée à moitié).
 */
export async function cleanOldPortableCaches(execPath = process.execPath): Promise<number> {
  const mine = path.dirname(execPath);
  const appDir = path.dirname(mine);
  if (path.basename(path.dirname(appDir)).toLowerCase() !== 'localchunk-portable') return 0;
  let n = 0;
  for (const d of await fsp.readdir(appDir).catch(() => [] as string[])) {
    const p = path.join(appDir, d);
    if (p.toLowerCase() === mine.toLowerCase()) continue;
    await fsp.rm(path.join(p, '.lc-unpacked'), { force: true }).catch(() => undefined);
    await fsp.rm(p, { recursive: true, force: true }).then(() => n++).catch(() => undefined);
  }
  return n;
}

/** Exe portable lancé (variable posée par le lanceur portable), validé : un .exe qui existe. */
export function portableExePath(): string | null {
  const p = process.env.PORTABLE_EXECUTABLE_FILE ?? '';
  return path.isAbsolute(p) && /\.exe$/i.test(p) && fs.existsSync(p) ? p : null;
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
    this.view = { status: this.repo ? 'idle' : 'disabled', current: o.current, available: null, notes: null, progress: null, error: null, auto, portable: !!o.portableExe, checkedAt: null };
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
    if (this.o.portableExe) {
      void fsp.rm(`${this.o.portableExe}.old`, { force: true }).catch(() => undefined);
      // Anciennes versions décompressées : nettoyées plus tard, pour ne pas ralentir le démarrage.
      setTimeout(() => void cleanOldPortableCaches().then((n) => n && this.o.log(`portable : ${n} ancienne(s) version(s) décompressée(s) supprimée(s)`)), 60_000).unref();
    }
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
    const key = `${this.o.app}-${this.o.portableExe ? 'portable' : 'setup'}`;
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
      // Le .exe portable est verrouillé tant que l'app tourne : un script le remplace une fois l'app fermée,
      // puis relance la nouvelle version.
      await applyPortable({ appPid: process.pid, stubPid: process.ppid, src: file, dst: this.o.portableExe, log: path.join(this.dir, 'apply-portable.log'), sha512: expected.sha512, size: expected.size });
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
