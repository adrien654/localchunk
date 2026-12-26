import type { ServerType, VersionOption } from '../../shared/types';
import { UserError } from './errors';
import { getJson, getText, type ExpectedHash } from './download';
import { t } from '../../shared/i18n';

// ---------------------------------------------------------------------------
// Endpoints officiels (vérifiés le 16/12/2026, voir PLAN.md §1)
// ---------------------------------------------------------------------------
const MOJANG_MANIFEST = 'https://piston-meta.mojang.com/mc/game/version_manifest_v2.json';
const PAPER = 'https://fill.papermc.io/v3/projects/paper';
const PURPUR = 'https://api.purpurmc.org/v2/purpur';
const FABRIC_META = 'https://meta.fabricmc.net/v2';
const FORGE_PROMOS = 'https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json';
const FORGE_MAVEN = 'https://maven.minecraftforge.net/net/minecraftforge/forge';
const NEOFORGE_MAVEN = 'https://maven.neoforged.net/releases/net/neoforged/neoforge';

export interface Artifact {
  url: string;
  /** Nom du fichier dans le dossier du serveur. */
  file: string;
  expected: ExpectedHash | null;
  size?: number;
}

export interface ResolvedInstall {
  type: ServerType;
  mcVersion: string;
  loaderVersion: string | null;
  javaMajor: number;
  /** jar = lancer directement ; installer = exécuter l'installeur officiel (Forge/NeoForge). */
  mode: 'jar' | 'installer';
  /** Le premier artefact est le jar principal ou l'installeur. */
  artifacts: Artifact[];
  /** Avertissements à montrer avant installation (ex : pas de checksum publié). */
  warnings: string[];
  /** Fabric : lancement par fichier d'arguments, bibliothèques vérifiées une à une. */
  fabric?: { mainClass: string; jvmArgs: string[]; classpath: string[] };
}

const FABRIC_MAIN = 'net.fabricmc.loader.impl.launch.knot.KnotServer';
interface FabricLib { name: string; url?: string; sha1?: string; sha256?: string; sha512?: string; size?: number }
interface FabricProfile { mainClass: string; arguments?: { jvm?: string[] }; libraries: FabricLib[] }

/** « groupe:artefact:version[:classifier] » -> chemin Maven. Refuse tout caractère inattendu (pas de « .. »). */
export function mavenPath(coord: string): string {
  const p = coord.split(':');
  if (p.length < 3 || p.length > 4 || !p.every((x) => /^[A-Za-z0-9_+-][A-Za-z0-9_.+-]{0,100}$/.test(x) && !x.includes('..'))) {
    throw new UserError(t('Nom de bibliothèque Fabric invalide : installation refusée.'), t('Réessaie plus tard.'));
  }
  const [g, a, v, c] = p as [string, string, string, string?];
  return `${g.replace(/\./g, '/')}/${a}/${v}/${a}-${v}${c ? `-${c}` : ''}.jar`;
}

/** Empreinte la plus forte disponible ; sinon le .sha512/.sha256 publié à côté du fichier sur le dépôt officiel. Aucune = refus. */
async function fabricHash(lib: FabricLib, url: string): Promise<ExpectedHash> {
  if (lib.sha512 && /^[a-f0-9]{128}$/i.test(lib.sha512)) return { algo: 'sha512', value: lib.sha512 };
  if (lib.sha256 && /^[a-f0-9]{64}$/i.test(lib.sha256)) return { algo: 'sha256', value: lib.sha256 };
  for (const [algo, len] of [['sha512', 128], ['sha256', 64]] as const) {
    const h = (await getText(`${url}.${algo}`, 1024).catch(() => '')).trim().split(/\s+/)[0] ?? '';
    if (h.length === len && /^[a-f0-9]+$/i.test(h)) return { algo, value: h };
  }
  throw new UserError(t('Aucune empreinte officielle pour {0} : installation refusée.', lib.name), t('Réessaie plus tard ou choisis une autre version de Fabric.'));
}

// ---------------------------------------------------------------------------
// Outils de version
// ---------------------------------------------------------------------------
export function compareVersions(a: string, b: string): number {
  const pa = a.split(/[.\-+]/);
  const pb = b.split(/[.\-+]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i];
    const y = pb[i];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    const nx = /^\d+$/.test(x) ? Number(x) : NaN;
    const ny = /^\d+$/.test(y) ? Number(y) : NaN;
    if (!Number.isNaN(nx) && !Number.isNaN(ny)) {
      if (nx !== ny) return nx - ny;
    } else if (x !== y) {
      return x < y ? -1 : 1;
    }
  }
  return 0;
}

/** Vrai si mc >= min (comparaison numérique simple, valable pour 1.x et 26.x). */
export function mcAtLeast(mc: string, min: string): boolean {
  return compareVersions(mc, min) >= 0;
}

const VERSION_RE = /^[0-9A-Za-z][0-9A-Za-z.+\-_]{0,63}$/;
export function assertVersionString(v: string): void {
  if (!VERSION_RE.test(v)) throw new UserError(t('Version invalide.'), t('Choisis une version dans la liste.'));
}

// ---------------------------------------------------------------------------
// Mojang (base de toutes les versions + version de Java requise)
// ---------------------------------------------------------------------------
interface MojangManifest {
  latest: { release: string; snapshot: string };
  versions: { id: string; type: string; url: string; sha1: string; releaseTime: string }[];
}
interface MojangVersionJson {
  id: string;
  javaVersion?: { majorVersion: number };
  downloads?: { server?: { sha1: string; size: number; url: string } };
}

let manifestCache: { at: number; data: MojangManifest } | null = null;
async function mojangManifest(): Promise<MojangManifest> {
  if (manifestCache && Date.now() - manifestCache.at < 10 * 60_000) return manifestCache.data;
  const data = await getJson<MojangManifest>(MOJANG_MANIFEST);
  if (!Array.isArray(data.versions)) throw new UserError(t('Liste des versions Mojang illisible.'), t('Réessaie plus tard.'));
  manifestCache = { at: Date.now(), data };
  return data;
}

const versionJsonCache = new Map<string, MojangVersionJson>();
export async function mojangVersion(mc: string): Promise<MojangVersionJson> {
  assertVersionString(mc);
  const cached = versionJsonCache.get(mc);
  if (cached) return cached;
  const m = await mojangManifest();
  const entry = m.versions.find((v) => v.id === mc);
  if (!entry) throw new UserError(t('La version Minecraft {0} n\'existe pas chez Mojang.', mc), t('Choisis une version dans la liste.'));
  // Le JSON de version est lui-même vérifié avec le SHA-1 donné par le manifeste.
  const text = await getText(entry.url);
  const { createHash } = await import('node:crypto');
  if (createHash('sha1').update(text, 'utf8').digest('hex') !== entry.sha1) {
    throw new UserError(t('Les informations de version Mojang sont corrompues.'), t('Réessaie plus tard.'));
  }
  const json = JSON.parse(text) as MojangVersionJson;
  versionJsonCache.set(mc, json);
  return json;
}

export async function javaForMc(mc: string): Promise<number> {
  const v = await mojangVersion(mc);
  return v.javaVersion?.majorVersion ?? 8;
}

export async function mojangServerArtifact(mc: string, file = 'server.jar'): Promise<Artifact> {
  const v = await mojangVersion(mc);
  const s = v.downloads?.server;
  if (!s) throw new UserError(t('Mojang ne fournit pas de serveur pour la version {0}.', mc), t('Choisis une version plus récente.'));
  return { url: s.url, file, expected: { algo: 'sha1', value: s.sha1 }, size: s.size };
}

// ---------------------------------------------------------------------------
// Listes de versions par type
// ---------------------------------------------------------------------------
export async function listMcVersions(type: ServerType): Promise<VersionOption[]> {
  switch (type) {
    case 'vanilla': {
      const m = await mojangManifest();
      return m.versions.filter((v) => v.type === 'release').map((v) => ({ id: v.id, stable: true }));
    }
    case 'paper': {
      const p = await getJson<{ versions: Record<string, string[]> }>(PAPER);
      const all = Object.values(p.versions).flat();
      return all.filter((v) => !v.includes('-')).sort((a, b) => compareVersions(b, a)).map((id) => ({ id, stable: true }));
    }
    case 'purpur': {
      const [p, m] = await Promise.all([getJson<{ versions: string[] }>(PURPUR), mojangManifest().catch(() => null)]);
      const list = [...p.versions].sort((a, b) => compareVersions(b, a));
      const latest = m?.latest.release;
      // Purpur suit Paper avec du retard : on le signale au lieu de laisser croire à une panne.
      return list.map((id, i) => ({ id, stable: true, note: i === 0 && latest && compareVersions(latest, id) > 0 ? t('Purpur n\'est pas encore sorti pour {0}', latest) : undefined }));
    }
    case 'fabric': {
      const g = await getJson<{ version: string; stable: boolean }[]>(`${FABRIC_META}/versions/game`);
      return g.filter((v) => v.stable).map((v) => ({ id: v.version, stable: true }));
    }
    case 'forge': {
      const promos = await getJson<{ promos: Record<string, string> }>(FORGE_PROMOS);
      const mcs = new Set<string>();
      for (const k of Object.keys(promos.promos)) {
        const mc = k.replace(/-(latest|recommended)$/, '');
        // Forge 1.17+ uniquement : les versions plus anciennes utilisent un autre système de lancement.
        if (mcAtLeast(mc, '1.17')) mcs.add(mc);
      }
      return [...mcs].sort((a, b) => compareVersions(b, a)).map((id) => ({ id, stable: true }));
    }
    case 'neoforge': {
      const versions = await neoforgeVersions();
      const mcs = new Map<string, boolean>();
      for (const v of versions) {
        const mc = neoforgeToMc(v);
        if (!mc) continue;
        const stable = !v.includes('-');
        mcs.set(mc, (mcs.get(mc) ?? false) || stable);
      }
      return [...mcs.entries()]
        .sort((a, b) => compareVersions(b[0], a[0]))
        .map(([id, stable]) => ({ id, stable, note: stable ? undefined : t('NeoForge en bêta uniquement') }));
    }
  }
}

/** Builds (Paper/Purpur) ou versions de loader (Fabric/Forge/NeoForge), la plus récente en premier. */
export async function listLoaderVersions(type: ServerType, mc: string): Promise<VersionOption[]> {
  assertVersionString(mc);
  switch (type) {
    case 'vanilla':
      return [];
    case 'paper': {
      const builds = await getJson<{ id: number; channel: string }[]>(`${PAPER}/versions/${encodeURIComponent(mc)}/builds`);
      return builds.map((b) => ({ id: String(b.id), stable: b.channel === 'STABLE', note: b.channel === 'STABLE' ? undefined : t('canal {0}', b.channel) }));
    }
    case 'purpur': {
      const v = await getJson<{ builds: { all: string[] } }>(`${PURPUR}/${encodeURIComponent(mc)}`);
      return [...v.builds.all].reverse().map((id) => ({ id, stable: true }));
    }
    case 'fabric': {
      const l = await getJson<{ loader: { version: string; stable: boolean } }[]>(`${FABRIC_META}/versions/loader/${encodeURIComponent(mc)}`);
      return l.map((x) => ({ id: x.loader.version, stable: x.loader.stable }));
    }
    case 'forge': {
      const [promos, xml] = await Promise.all([
        getJson<{ promos: Record<string, string> }>(FORGE_PROMOS),
        getText(`${FORGE_MAVEN}/maven-metadata.xml`),
      ]);
      const rec = promos.promos[`${mc}-recommended`];
      const out = parseMavenVersions(xml)
        .filter((v) => v.startsWith(`${mc}-`))
        .map((v) => v.slice(mc.length + 1))
        .sort((a, b) => compareVersions(b, a));
      return out.map((id) => ({ id, stable: id === rec, note: id === rec ? t('recommandée') : undefined }));
    }
    case 'neoforge': {
      const versions = await neoforgeVersions();
      return versions
        .filter((v) => neoforgeToMc(v) === mc)
        .sort((a, b) => compareVersions(b, a))
        .map((id) => ({ id, stable: !id.includes('-'), note: id.includes('-') ? t('bêta') : undefined }));
    }
  }
}

export function parseMavenVersions(xml: string): string[] {
  const out: string[] = [];
  const re = /<version>([^<]{1,80})<\/version>/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(xml))) out.push(m[1]!.trim());
  return out;
}

let neoCache: { at: number; data: string[] } | null = null;
async function neoforgeVersions(): Promise<string[]> {
  if (neoCache && Date.now() - neoCache.at < 10 * 60_000) return neoCache.data;
  const xml = await getText(`${NEOFORGE_MAVEN}/maven-metadata.xml`);
  const data = parseMavenVersions(xml);
  neoCache = { at: Date.now(), data };
  return data;
}

/**
 * Version NeoForge -> version Minecraft.
 * Ancien schéma : 21.1.192 -> 1.21.1 ; 21.0.x -> 1.21 ; 20.4.x -> 1.20.4.
 * Nouveau schéma (2026) : 26.4.0.34-beta -> 26.4 ; 26.1.2.122 -> 26.1.2.
 */
export function neoforgeToMc(v: string): string | null {
  const core = v.split('-')[0]!;
  const p = core.split('.');
  if (!p.every((x) => /^\d+$/.test(x))) return null;
  const n0 = Number(p[0]);
  if (n0 >= 20 && n0 < 26 && p.length === 3) {
    return p[1] === '0' ? `1.${p[0]}` : `1.${p[0]}.${p[1]}`;
  }
  if (n0 >= 26 && p.length === 4) {
    return p[2] === '0' ? `${p[0]}.${p[1]}` : `${p[0]}.${p[1]}.${p[2]}`;
  }
  return null;
}

// ---------------------------------------------------------------------------
// Résolution : que télécharger, avec quel hash, quel Java
// ---------------------------------------------------------------------------
export async function resolveInstall(type: ServerType, mc: string, loader: string | null): Promise<ResolvedInstall> {
  assertVersionString(mc);
  if (loader !== null) assertVersionString(loader);
  const javaMajor = await javaForMc(mc);

  switch (type) {
    case 'vanilla':
      return { type, mcVersion: mc, loaderVersion: null, javaMajor, mode: 'jar', artifacts: [await mojangServerArtifact(mc)], warnings: [t('Mojang publie une empreinte SHA-1 : vérification plus faible que SHA-256, téléchargement limité à la source officielle HTTPS.')] };

    case 'paper': {
      const info = await getJson<{ version: { java?: { version?: { minimum?: number } } } }>(`${PAPER}/versions/${encodeURIComponent(mc)}`);
      const builds = await getJson<{ id: number; channel: string; downloads: Record<string, { name: string; checksums: { sha256: string }; size: number; url: string }> }[]>(
        `${PAPER}/versions/${encodeURIComponent(mc)}/builds`,
      );
      const build = loader ? builds.find((b) => String(b.id) === loader) : builds.find((b) => b.channel === 'STABLE') ?? builds[0];
      if (!build) throw new UserError(t('Aucun build Paper disponible pour {0}.', mc), t('Choisis une autre version.'));
      const d = build.downloads['server:default'];
      if (!d?.checksums?.sha256) throw new UserError(t('Le build Paper n\'a pas d\'empreinte officielle.'), t('Choisis un autre build.'));
      const warnings = build.channel === 'STABLE' ? [] : [t('Ce build Paper est sur le canal « {0} » (pas stable).', build.channel)];
      return {
        type,
        mcVersion: mc,
        loaderVersion: String(build.id),
        javaMajor: Math.max(javaMajor, info.version.java?.version?.minimum ?? 0),
        mode: 'jar',
        artifacts: [{ url: d.url, file: 'server.jar', expected: { algo: 'sha256', value: d.checksums.sha256 }, size: d.size }],
        warnings,
      };
    }

    case 'purpur': {
      const v = await getJson<{ builds: { latest: string } }>(`${PURPUR}/${encodeURIComponent(mc)}`);
      const buildId = loader ?? v.builds.latest;
      assertVersionString(buildId);
      const b = await getJson<{ result: string; md5?: string; sha256?: string; sha512?: string; metadata?: { type?: string } }>(`${PURPUR}/${encodeURIComponent(mc)}/${encodeURIComponent(buildId)}`);
      if (b.result !== 'SUCCESS') throw new UserError(t('Ce build Purpur a échoué à la compilation.'), t('Choisis un autre build.'));
      const hash: ExpectedHash | null = b.sha512 && /^[a-f0-9]{128}$/i.test(b.sha512) ? { algo: 'sha512', value: b.sha512 } : b.sha256 && /^[a-f0-9]{64}$/i.test(b.sha256) ? { algo: 'sha256', value: b.sha256 } : b.md5 && /^[a-f0-9]{32}$/i.test(b.md5) ? { algo: 'md5', value: b.md5 } : null;
  if (!hash) throw new UserError(t('Empreinte officielle Purpur manquante ou invalide.'), '');
  const warnings = hash.algo === 'md5' ? [t('Purpur ne publie qu\'une empreinte MD5 : la vérification protège contre un fichier abîmé, mais c\'est une vérification faible.')] : [];
  if (b.metadata?.type === 'experimental') warnings.push(t('Ce build Purpur est marqué « expérimental » par ses auteurs.'));
      return {
        type,
        mcVersion: mc,
        loaderVersion: buildId,
        javaMajor,
        mode: 'jar',
        artifacts: [{ url: `${PURPUR}/${encodeURIComponent(mc)}/${encodeURIComponent(buildId)}/download`, file: 'server.jar', expected: hash }],
        warnings,
      };
    }

    case 'fabric': {
      const loaders = await listLoaderVersions('fabric', mc);
      const loaderV = loader ?? loaders.find((l) => l.stable)?.id ?? loaders[0]?.id;
      if (!loaderV || !loaders.some((l) => l.id === loaderV)) throw new UserError(t('Fabric n\'est pas disponible pour {0}.', mc), t('Choisis une autre version.'));
      // plus de « lanceur » Fabric généré (invérifiable). On lit le profil officiel et on télécharge
      // chaque bibliothèque avec son empreinte (profil Fabric, sinon .sha512/.sha256 du dépôt Maven officiel).
      const prof = await getJson<FabricProfile>(`${FABRIC_META}/versions/loader/${encodeURIComponent(mc)}/${encodeURIComponent(loaderV)}/server/json`);
      if (prof.mainClass !== FABRIC_MAIN || !Array.isArray(prof.libraries) || prof.libraries.length > 200) {
        throw new UserError(t('Profil Fabric inattendu : installation refusée par sécurité.'), t('Réessaie plus tard ou choisis une autre version.'));
      }
      const libs = await Promise.all(
        prof.libraries.map(async (lib): Promise<Artifact> => {
          const rel = mavenPath(lib.name);
          const url = `${(lib.url || 'https://maven.fabricmc.net/').replace(/\/?$/, '/')}${rel}`;
          return { url, file: `libraries/${rel}`, expected: await fabricHash(lib, url), size: lib.size };
        }),
      );
      const jvm = (prof.arguments?.jvm ?? []).filter((a) => /^-XX:[+-]?[A-Za-z0-9]{1,60}$/.test(a));
      return {
        type,
        mcVersion: mc,
        loaderVersion: loaderV,
        javaMajor,
        mode: 'jar',
        // Le serveur Mojang (SHA-1 officiel) en premier, puis les bibliothèques Fabric.
        artifacts: [await mojangServerArtifact(mc, 'server.jar'), ...libs],
        warnings: [],
        fabric: { mainClass: FABRIC_MAIN, jvmArgs: jvm, classpath: libs.map((a) => a.file) },
      };
    }

    case 'forge': {
      const loaders = await listLoaderVersions('forge', mc);
      const fv = loader ?? loaders.find((l) => l.stable)?.id ?? loaders[0]?.id;
      if (!fv || !loaders.some((l) => l.id === fv)) throw new UserError(t('Forge n\'est pas disponible pour {0}.', mc), t('Choisis une autre version.'));
      const full = `${mc}-${fv}`;
      const base = `${FORGE_MAVEN}/${full}/forge-${full}-installer.jar`;
      const sha = (await getText(`${base}.sha256`, 1024)).trim().split(/\s+/)[0]!;
      if (!/^[a-f0-9]{64}$/i.test(sha)) throw new UserError(t('Empreinte Forge illisible.'), t('Réessaie plus tard ou choisis une autre version.'));
      return {
        type,
        mcVersion: mc,
        loaderVersion: fv,
        javaMajor,
        mode: 'installer',
        artifacts: [{ url: base, file: 'forge-installer.jar', expected: { algo: 'sha256', value: sha } }],
        warnings: [t('L\'installeur officiel de Forge va s\'exécuter et télécharger ses bibliothèques depuis les dépôts de Forge et de Mojang.')],
      };
    }

    case 'neoforge': {
      const loaders = await listLoaderVersions('neoforge', mc);
      const nv = loader ?? loaders.find((l) => l.stable)?.id ?? loaders[0]?.id;
      if (!nv || !loaders.some((l) => l.id === nv)) throw new UserError(t('NeoForge n\'est pas disponible pour {0}.', mc), t('Choisis une autre version.'));
      const base = `${NEOFORGE_MAVEN}/${nv}/neoforge-${nv}-installer.jar`;
      const sha = (await getText(`${base}.sha256`, 1024)).trim().split(/\s+/)[0]!;
      if (!/^[a-f0-9]{64}$/i.test(sha)) throw new UserError(t('Empreinte NeoForge illisible.'), t('Réessaie plus tard ou choisis une autre version.'));
      const warnings = [t('L\'installeur officiel de NeoForge va s\'exécuter et télécharger ses bibliothèques depuis les dépôts de NeoForge et de Mojang.')];
      if (nv.includes('-')) warnings.push(t('Cette version de NeoForge est une bêta.'));
      return {
        type,
        mcVersion: mc,
        loaderVersion: nv,
        javaMajor,
        mode: 'installer',
        artifacts: [{ url: base, file: 'neoforge-installer.jar', expected: { algo: 'sha256', value: sha } }],
        warnings,
      };
    }
  }
}
