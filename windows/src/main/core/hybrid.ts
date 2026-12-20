import type { HybridKind, HybridOption, ServerType } from '../../shared/types';
import { getJson } from './download';
import { assertVersionString, compareVersions } from './versions';
import { t } from '../../shared/i18n';

/**
 * Sources officielles vérifiées le 16/12/2026 :
 * - Arclight : releases GitHub (IzzelAliz/Arclight), jars « arclight-{loader}-{mc}-{version}.jar »,
 *   empreinte SHA-256 fournie par GitHub (champ digest) pour les releases depuis mi-2025.
 * - Youer : API officielle utilisée par mohistmc.com (api.mohistmc.com/project/youer/...), SHA-256 par build.
 */
const ARCLIGHT_API = 'https://api.github.com/repos/IzzelAliz/Arclight/releases?per_page=40';
const YOUER_API = 'https://api.mohistmc.com/project/youer';

interface GhRelease {
  tag_name: string;
  prerelease: boolean;
  published_at: string;
  assets: { name: string; size: number; digest?: string | null; browser_download_url: string }[];
}

export interface HybridBuild {
  kind: HybridKind;
  loader: 'fabric' | 'forge' | 'neoforge';
  mc: string;
  version: string;
  url: string;
  sha256: string;
  size: number | null;
  prerelease: boolean;
  date: string;
  note: string;
}

let arclightCache: { at: number; builds: HybridBuild[]; noDigest: string[] } | null = null;

export async function arclightBuilds(): Promise<{ builds: HybridBuild[]; noDigest: string[] }> {
  if (arclightCache && Date.now() - arclightCache.at < 30 * 60_000) return arclightCache;
  const releases = await getJson<GhRelease[]>(ARCLIGHT_API);
  const builds: HybridBuild[] = [];
  const noDigest: string[] = [];
  for (const r of releases) {
    for (const a of r.assets) {
      const m = /^arclight-(fabric|forge|neoforge)-([0-9.]+)-([0-9A-Za-z.+-]+)\.jar$/.exec(a.name);
      if (!m) continue;
      const sha = /^sha256:([a-f0-9]{64})$/.exec(a.digest ?? '')?.[1];
      if (!sha) {
        noDigest.push(`${m[1]} ${m[2]}`);
        continue; // sans empreinte officielle : refusé
      }
      if (!a.browser_download_url.startsWith('https://github.com/IzzelAliz/Arclight/releases/download/')) continue;
      builds.push({ kind: 'arclight', loader: m[1] as HybridBuild['loader'], mc: m[2]!, version: m[3]!, url: a.browser_download_url, sha256: sha, size: a.size, prerelease: r.prerelease, date: r.published_at, note: r.tag_name });
    }
  }
  arclightCache = { at: Date.now(), builds, noDigest };
  return arclightCache;
}

interface YouerBuild {
  id: number;
  file_sha256: string;
  build_date: string;
  commit?: { changelog?: string };
  loader?: { neoforge_version?: string };
}

export async function youerLatest(mc: string): Promise<HybridBuild | null> {
  assertVersionString(mc);
  const versions = await getJson<{ name: string }[]>(`${YOUER_API}/versions`);
  if (!versions.some((v) => v.name === mc)) return null;
  const builds = await getJson<YouerBuild[]>(`${YOUER_API}/${encodeURIComponent(mc)}/builds`);
  const b = builds.find((x) => Number.isInteger(x.id) && /^[a-f0-9]{64}$/.test(x.file_sha256));
  if (!b) return null;
  return {
    kind: 'youer',
    loader: 'neoforge',
    mc,
    version: `build ${b.id}${b.loader?.neoforge_version ? ` (NeoForge ${b.loader.neoforge_version})` : ''}`,
    url: `${YOUER_API}/${encodeURIComponent(mc)}/builds/${b.id}/download`,
    sha256: b.file_sha256,
    size: null,
    prerelease: true, // builds publiés en continu (plusieurs par jour), pas de version « stable »
    date: b.build_date,
    note: String(b.commit?.changelog ?? '').slice(0, 160),
  };
}

/** Options hybrides pour un serveur, avec explication quand une combinaison est impossible. */
export async function hybridOptions(type: ServerType, mc: string): Promise<HybridOption[]> {
  const loader = type === 'fabric' || type === 'forge' || type === 'neoforge' ? type : null;
  if (!loader) return [];
  const out: HybridOption[] = [];
  try {
    const { builds, noDigest } = await arclightBuilds();
    const forMc = builds.filter((b) => b.loader === loader && b.mc === mc);
    const best = forMc.find((b) => !b.prerelease) ?? forMc[0];
    if (best) {
      out.push({ key: `arclight:${best.version}`, kind: 'arclight', label: `Arclight ${best.version}`, available: true, prerelease: best.prerelease, reason: null, sha256: best.sha256, date: best.date });
    } else {
      const other = [...new Set(builds.filter((b) => b.loader === loader).map((b) => b.mc))].sort((a, b) => compareVersions(b, a));
      let reason = t('Arclight ne publie pas de version pour {0} + Minecraft {1}.', loader, mc);
      if (other.length) reason += t(' Versions disponibles pour {0} : {1}.', loader, other.join(', '));
      else reason += t(' Arclight ne prend plus en charge {0} dans ses versions récentes.', loader);
      if (noDigest.some((n) => n === `${loader} ${mc}`)) reason += t(' (Une ancienne version existe, mais sans empreinte officielle : refusée par sécurité.)');
      out.push({ key: 'arclight', kind: 'arclight', label: 'Arclight', available: false, prerelease: false, reason, sha256: null, date: null });
    }
  } catch {
    out.push({ key: 'arclight', kind: 'arclight', label: 'Arclight', available: false, prerelease: false, reason: t('Impossible de joindre GitHub pour lister les versions d\'Arclight.'), sha256: null, date: null });
  }
  if (loader === 'neoforge') {
    try {
      const y = await youerLatest(mc);
      out.push(
        y
          ? { key: `youer:${y.url.split('/builds/')[1]!.split('/')[0]}`, kind: 'youer', label: `Youer ${y.version}`, available: true, prerelease: true, reason: null, sha256: y.sha256, date: y.date }
          : { key: 'youer', kind: 'youer', label: 'Youer', available: false, prerelease: false, reason: t('Youer n\'existe pas pour Minecraft {0} (versions disponibles sur mohistmc.com).', mc), sha256: null, date: null },
      );
    } catch {
      out.push({ key: 'youer', kind: 'youer', label: 'Youer', available: false, prerelease: false, reason: t('Impossible de joindre mohistmc.com pour lister les versions de Youer.'), sha256: null, date: null });
    }
  }
  return out;
}

/** Retrouve le build exact choisi (clé « arclight:<version> » ou « youer:<id> »). */
export async function resolveHybrid(type: ServerType, mc: string, key: string): Promise<HybridBuild> {
  const [kind, ref] = key.split(':') as [HybridKind, string | undefined];
  if (!ref || !/^[0-9A-Za-z.+-]{1,60}$/.test(ref)) throw new Error(t('clé hybride invalide'));
  if (kind === 'arclight') {
    const b = (await arclightBuilds()).builds.find((x) => x.loader === type && x.mc === mc && x.version === ref);
    if (!b) throw new Error(t('build Arclight introuvable'));
    return b;
  }
  if (kind === 'youer' && type === 'neoforge') {
    const y = await youerLatest(mc);
    if (!y || !y.url.includes(`/builds/${ref}/`)) throw new Error(t('build Youer introuvable (un plus récent est peut-être sorti : actualise)'));
    return y;
  }
  throw new Error(t('combinaison hybride impossible'));
}

/** Mods connus pour provoquer des faux positifs d'anti-cheat (mouvements ou combats modifiés). */
export const MOVEMENT_COMBAT_HINTS = /combat|epicfight|epic_fight|parcour|parkour|jetpack|elytra|grappl|climb|dash|doublejump|double_jump|wall_?jump|create|mekanism|valkyrien|immersive_portals|gravity|speed|sprint|slide|swim/i;
