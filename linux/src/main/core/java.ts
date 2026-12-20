import { execFile } from 'node:child_process';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { UserError } from './errors';
import { downloadFile, getJson } from './download';
import { extractZipSafe } from './zip';
import { pathExists, readJson, renameWithRetry, rmrf, sha256File, writeJsonAtomic } from './fsSafe';
import { t } from '../../shared/i18n';

// API Eclipse Adoptium v3 (vérifiée le 16/12/2026) : JRE Windows x64 en zip, SHA-256 fourni.
const ADOPTIUM = 'https://api.adoptium.net/v3/assets/latest';
const LTS_FALLBACK = [8, 11, 17, 21, 25];

interface AdoptiumAsset {
  release_name: string;
  binary: {
    os: string;
    architecture: string;
    image_type: string;
    package: { name: string; link: string; checksum: string; size: number };
  };
}

// Multiplateforme : Windows (zip) ou Linux (tar.gz), x64 ou ARM64.
const IS_WIN = process.platform === 'win32';
const OS = IS_WIN ? 'windows' : 'linux';
const ARCH = process.arch === 'arm64' ? 'aarch64' : 'x64';
const EXT = IS_WIN ? '.zip' : '.tar.gz';

/** Extraction d'un .tar.gz par le tar du système : chemins absolus retirés, pas de propriétaire ni de droits spéciaux repris. */
function extractTarGz(file: string, dest: string): Promise<void> {
  return new Promise((resolve, reject) => {
    execFile('/usr/bin/tar', ['-xzf', file, '-C', dest, '--no-same-owner', '--no-same-permissions', '--no-overwrite-dir'], { timeout: 300_000 }, (err) => (err ? reject(new UserError(t('Installation de Java impossible (archive illisible).'), t('Réessaie plus tard.'))) : resolve()));
  });
}

interface RuntimeInfo {
  requested: number;
  major: number;
  release: string;
  sha256: string;
  javaExe: string; // relatif au dossier du runtime
  /** Empreintes des fichiers essentiels de Java, vérifiées à chaque démarrage d'un serveur. */
  files?: Record<string, string>;
}

/** Fichiers vérifiés : le lanceur, la machine virtuelle et les classes de base de Java. */
function coreFiles(javaExeRel: string): string[] {
  const home = path.dirname(path.dirname(javaExeRel));
  const jvm = IS_WIN ? path.join(home, 'bin', 'server', 'jvm.dll') : path.join(home, 'lib', 'server', 'libjvm.so');
  return [javaExeRel, jvm, path.join(home, 'lib', 'modules')];
}

async function hashCore(dir: string, javaExeRel: string): Promise<Record<string, string>> {
  const out: Record<string, string> = {};
  for (const rel of coreFiles(javaExeRel)) {
    if (await pathExists(path.join(dir, rel))) out[rel.replace(/\\/g, '/')] = await sha256File(path.join(dir, rel));
  }
  return out;
}

export class JavaManager {
  private inflight = new Map<number, Promise<string>>();

  constructor(
    private readonly runtimesDir: string,
    /** Prévenu quand un Java modifié est détecté puis réinstallé. */
    private readonly onTampered: (major: number) => void = () => undefined,
  ) {}

  /** Renvoie le chemin de java.exe pour la version majeure demandée, en l'installant si besoin. */
  ensure(major: number, onProgress?: (step: string, ratio: number | null) => void): Promise<string> {
    if (!Number.isInteger(major) || major < 8 || major > 99) throw new UserError(t('Version de Java invalide.'), t('Recrée le serveur.'));
    let p = this.inflight.get(major);
    if (!p) {
      p = this.install(major, onProgress).finally(() => this.inflight.delete(major));
      this.inflight.set(major, p);
    }
    return p;
  }

  async installedPath(major: number): Promise<string | null> {
    const dir = path.join(this.runtimesDir, `java-${major}`);
    const info = await readJson<RuntimeInfo | null>(path.join(dir, 'runtime.json'), null);
    if (!info) return null;
    const exe = path.join(dir, info.javaExe);
    if (!(await pathExists(exe))) return null;
    const now = await hashCore(dir, info.javaExe);
    if (!info.files) {
      // Installation d'une version précédente de l'app : on enregistre les empreintes actuelles.
      await writeJsonAtomic(path.join(dir, 'runtime.json'), { ...info, files: now });
      return exe;
    }
    const same = Object.keys(info.files).length > 0 && Object.entries(info.files).every(([k, v]) => now[k] === v);
    if (!same) {
      // Java a été modifié depuis son installation : on ne l'utilise pas, on le réinstalle depuis la source officielle.
      this.onTampered(major);
      await rmrf(dir);
      return null;
    }
    return exe;
  }

  private async install(major: number, onProgress?: (step: string, ratio: number | null) => void): Promise<string> {
    const existing = await this.installedPath(major);
    if (existing) return existing;

    // Si la version exacte n'est pas publiée (ex : Java 16), on prend la LTS supérieure la plus proche.
    const candidates = [major, ...LTS_FALLBACK.filter((v) => v > major)];
    let asset: AdoptiumAsset | undefined;
    let used = major;
    for (const c of candidates) {
      const list = await getJson<AdoptiumAsset[]>(`${ADOPTIUM}/${c}/hotspot?os=${OS}&architecture=${ARCH}&image_type=jre&vendor=eclipse`).catch(() => []);
      asset = list.find((a) => a.binary.os === OS && a.binary.architecture === ARCH && a.binary.image_type === 'jre' && a.binary.package.name.endsWith(EXT));
      if (asset) {
        used = c;
        break;
      }
    }
    if (!asset) throw new UserError(t('Java {0} est introuvable chez Eclipse Adoptium.', major), t('Réessaie plus tard ; vérifie ta connexion Internet.'));
    if (!/^[a-f0-9]{64}$/i.test(asset.binary.package.checksum)) throw new UserError(t('L\'empreinte de Java publiée est illisible.'), t('Réessaie plus tard.'));

    await fsp.mkdir(this.runtimesDir, { recursive: true });
    const zipPath = path.join(this.runtimesDir, `java-${major}.download${EXT}`);
    const tmpDir = path.join(this.runtimesDir, `java-${major}.extracting`);
    const finalDir = path.join(this.runtimesDir, `java-${major}`);
    await rmrf(tmpDir);
    try {
      onProgress?.(t('Téléchargement de Java {0}', used), 0);
      const dl = await downloadFile({
        url: asset.binary.package.link,
        dest: zipPath,
        expected: { algo: 'sha256', value: asset.binary.package.checksum },
        expectedSize: asset.binary.package.size,
        maxBytes: 500 * 1024 * 1024,
        onProgress: (r) => onProgress?.(t('Téléchargement de Java {0}', used), r),
      });
      onProgress?.(t('Installation de Java {0}', used), null);
      if (IS_WIN) await extractZipSafe(zipPath, tmpDir, { maxEntries: 5000, maxTotalBytes: 1024 * 1024 * 1024, maxRatio: 200 });
      else {
        await fsp.mkdir(tmpDir, { recursive: true });
        await extractTarGz(zipPath, tmpDir);
      }
      const top = (await fsp.readdir(tmpDir, { withFileTypes: true })).filter((d) => d.isDirectory());
      if (top.length !== 1) throw new UserError(t('Archive Java inattendue.'), t('Réessaie plus tard.'));
      const javaExe = path.join(top[0]!.name, 'bin', IS_WIN ? 'java.exe' : 'java');
      if (!(await pathExists(path.join(tmpDir, javaExe)))) throw new UserError(t('Java est incomplet après installation.'), t('Réessaie.'));
      const info: RuntimeInfo = { requested: major, major: used, release: asset.release_name, sha256: dl.sha256, javaExe, files: await hashCore(tmpDir, javaExe) };
      await writeJsonAtomic(path.join(tmpDir, 'runtime.json'), info);
      await rmrf(finalDir);
      await renameWithRetry(tmpDir, finalDir);
      return path.join(finalDir, javaExe);
    } finally {
      await fsp.rm(zipPath, { force: true });
      await rmrf(tmpDir);
    }
  }
}
