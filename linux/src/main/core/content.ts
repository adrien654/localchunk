import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import type { ContentKind, HybridKind, InstalledContent, ModrinthHit, ModrinthVersionChoice, ServerType, SideInfo } from '../../shared/types';
import { UserError } from './errors';
import { downloadFile, getJson, postJson } from './download';
import { pathExists, sha256File } from './fsSafe';
import { readZipEntryText } from './zip';
import * as crypto from 'node:crypto';
import * as fs from 'node:fs';
import { t } from '../../shared/i18n';

// API Modrinth v2 (vérifiée en vrai le 16/12/2026) : recherche, versions, empreintes sha1/sha512.
const API = 'https://api.modrinth.com/v2';

export function contentKind(type: ServerType): ContentKind | null {
  if (type === 'fabric' || type === 'forge' || type === 'neoforge') return 'mod';
  if (type === 'paper' || type === 'purpur') return 'plugin';
  return null;
}

/** Contexte : sur un serveur hybride, on gère soit les mods, soit les plugins. */
export interface ContentCtx {
  kind?: ContentKind;
  hybrid?: HybridKind | null;
}

export function contentDir(type: ServerType, ctx: ContentCtx = {}): string {
  return (ctx.kind ?? contentKind(type)) === 'plugin' ? 'plugins' : 'mods';
}

/** Loaders Modrinth compatibles avec chaque type de serveur. */
export function loadersFor(type: ServerType, ctx: ContentCtx = {}): string[] {
  if (ctx.kind === 'plugin' && (type === 'fabric' || type === 'forge' || type === 'neoforge')) {
    // Hybrides : Youer implémente l'API Paper ; Arclight (version stable) l'API Bukkit/Spigot.
    return ctx.hybrid === 'youer' ? ['paper', 'spigot', 'bukkit'] : ['spigot', 'bukkit'];
  }
  switch (type) {
    case 'fabric':
      return ['fabric'];
    case 'forge':
      return ['forge'];
    case 'neoforge':
      return ['neoforge'];
    case 'paper':
      return ['paper', 'spigot', 'bukkit'];
    case 'purpur':
      return ['purpur', 'paper', 'spigot', 'bukkit'];
    default:
      return [];
  }
}

function sideOf(kind: ContentKind, clientSide: string | undefined): SideInfo {
  if (kind === 'plugin') {
    // Un plugin tourne sur le serveur, mais certains demandent AUSSI un mod chez les joueurs (ex : chat vocal).
    // Modrinth décrit le projet entier (parfois aussi une version mod) : dans le doute, « à vérifier ».
    return clientSide === 'required' ? 'unknown' : 'server';
  }
  if (clientSide === 'required') return 'both';
  if (clientSide === 'optional') return 'optional';
  if (clientSide === 'unsupported') return 'server';
  return 'unknown';
}

export const ID_RE = /^[A-Za-z0-9_-]{2,64}$/;
const FILE_RE = /^[A-Za-z0-9 ._+()[\]-]{1,120}\.jar$/;

interface ApiHit {
  project_id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  downloads: number;
  date_modified: string;
  client_side?: string;
  server_side?: string;
}

export async function search(type: ServerType, mc: string, query: string, offset: number, ctx: ContentCtx = {}): Promise<{ hits: ModrinthHit[]; total: number }> {
  const kind = ctx.kind ?? contentKind(type);
  if (!kind) throw new UserError(t('Ce type de serveur n\'accepte ni mods ni plugins.'), t('Passe sur Paper pour utiliser des plugins.'));
  const facets = kind === 'mod' ? [[`categories:${loadersFor(type, ctx)[0]}`], [`versions:${mc}`], ['project_type:mod']] : [loadersFor(type, ctx).map((l) => `categories:${l}`), [`versions:${mc}`]];
  const q = new URLSearchParams({ query: query.slice(0, 100), limit: '20', offset: String(Math.max(0, Math.min(offset, 1000))), index: query ? 'relevance' : 'downloads', facets: JSON.stringify(facets) });
  const r = await getJson<{ hits: ApiHit[]; total_hits: number }>(`${API}/search?${q}`);
  return {
    total: r.total_hits,
    hits: r.hits.map((h) => ({
      id: h.project_id,
      slug: h.slug,
      title: String(h.title).slice(0, 100),
      description: String(h.description).slice(0, 300),
      author: String(h.author).slice(0, 60),
      downloads: h.downloads,
      updated: h.date_modified,
      side: sideOf(kind, h.client_side),
    })),
  };
}

interface ApiVersion {
  id: string;
  project_id: string;
  name: string;
  version_number: string;
  version_type: 'release' | 'beta' | 'alpha';
  game_versions: string[];
  loaders: string[];
  dependencies: { project_id: string | null; version_id: string | null; dependency_type: string }[];
  files: { url: string; filename: string; primary: boolean; size: number; hashes: { sha1: string; sha512: string } }[];
}

/** Meilleure version compatible : release d'abord, sinon bêta, sinon alpha (avec avertissement). */
export async function chooseVersion(type: ServerType, mc: string, projectId: string, ctx: ContentCtx = {}): Promise<ModrinthVersionChoice> {
  if (!ID_RE.test(projectId)) throw new UserError(t('Projet invalide.'), t('Choisis un projet dans la liste.'));
  const q = new URLSearchParams({ loaders: JSON.stringify(loadersFor(type, ctx)), game_versions: JSON.stringify([mc]), include_changelog: 'false' });
  const [versions, project] = await Promise.all([
    getJson<ApiVersion[]>(`${API}/project/${encodeURIComponent(projectId)}/version?${q}`),
    getJson<{ title: string; client_side?: string; slug: string; id: string; downloads?: number; updated?: string }>(`${API}/project/${encodeURIComponent(projectId)}`),
  ]);
  const v = versions.find((x) => x.version_type === 'release') ?? versions.find((x) => x.version_type === 'beta') ?? versions[0];
  if (!v) throw new UserError(t('« {0} » n\'a pas de version pour {1} et ce type de serveur.', project.title, mc), t('Choisis une autre version de Minecraft ou un autre mod/plugin.'));
  const file = v.files.find((f) => f.primary) ?? v.files[0];
  if (!file || !FILE_RE.test(file.filename) || !/^[a-f0-9]{128}$/.test(file.hashes.sha512)) throw new UserError(t('Fichier de version inattendu sur Modrinth.'), t('Choisis une autre version.'));
  const kind = ctx.kind ?? contentKind(type)!;
  return {
    projectId: project.id,
    title: String(project.title).slice(0, 100),
    versionId: v.id,
    versionNumber: String(v.version_number).slice(0, 60),
    versionType: v.version_type,
    filename: file.filename,
    url: file.url,
    sha512: file.hashes.sha512,
    size: file.size,
    side: sideOf(kind, project.client_side),
    downloads: typeof project.downloads === 'number' ? project.downloads : undefined,
    updated: typeof project.updated === 'string' ? project.updated : undefined,
    requiredDeps: v.dependencies.filter((d) => d.dependency_type === 'required' && d.project_id && ID_RE.test(d.project_id)).map((d) => d.project_id!),
    incompatible: v.dependencies.filter((d) => d.dependency_type === 'incompatible' && d.project_id).map((d) => d.project_id!),
  };
}

/** Téléchargement vérifié (SHA-512 Modrinth) dans mods/ ou plugins/ ; refuse d'écraser un fichier existant. */
export async function downloadContent(serverDir: string, type: ServerType, v: ModrinthVersionChoice, ctx: ContentCtx = {}): Promise<string> {
  if (!FILE_RE.test(v.filename)) throw new UserError(t('Nom de fichier refusé.'), t('Choisis une autre version.'));
  const dir = path.join(serverDir, contentDir(type, ctx));
  const dest = path.join(dir, v.filename);
  if ((await pathExists(dest)) || (await pathExists(`${dest}.disabled`))) throw new UserError(t('« {0} » est déjà installé.', v.filename), t('Utilise « Mettre à jour » ou supprime l\'ancien fichier.'));
  await downloadFile({ url: v.url, dest, expected: { algo: 'sha512', value: v.sha512 }, expectedSize: v.size, maxBytes: 300 * 1024 * 1024 });
  return dest;
}

// ---------------------------------------------------------------------------
// Contenu installé
// ---------------------------------------------------------------------------
async function sha1File(file: string): Promise<string> {
  const h = crypto.createHash('sha1');
  await new Promise<void>((res, rej) => fs.createReadStream(file).on('data', (d) => h.update(d)).on('end', () => res()).on('error', rej));
  return h.digest('hex');
}

/** Nom et identifiant lus dans le jar (fabric.mod.json, mods.toml, plugin.yml) — utile pour repérer un mod dans un crash. */
export async function jarIdentity(file: string): Promise<{ id: string | null; name: string | null }> {
  try {
    const fabric = await readZipEntryText(file, 'fabric.mod.json', 512 * 1024);
    if (fabric) {
      const j = JSON.parse(fabric) as { id?: string; name?: string };
      return { id: j.id ?? null, name: j.name ?? null };
    }
    for (const toml of ['META-INF/neoforge.mods.toml', 'META-INF/mods.toml']) {
      const t = await readZipEntryText(file, toml, 512 * 1024);
      if (t) {
        const id = /modId\s*=\s*"([^"]+)"/.exec(t)?.[1] ?? null;
        const name = /displayName\s*=\s*"([^"]+)"/.exec(t)?.[1] ?? null;
        return { id, name };
      }
    }
    for (const yml of ['paper-plugin.yml', 'plugin.yml']) {
      const t = await readZipEntryText(file, yml, 512 * 1024);
      if (t) {
        const name = /^name:\s*["']?([^"'\r\n]+)/m.exec(t)?.[1]?.trim() ?? null;
        return { id: name, name };
      }
    }
  } catch {
    /* jar illisible */
  }
  return { id: null, name: null };
}

export async function listInstalled(serverDir: string, type: ServerType, ctx: ContentCtx = {}): Promise<InstalledContent[]> {
  const kind = ctx.kind ?? contentKind(type);
  if (!kind) return [];
  const dir = path.join(serverDir, contentDir(type, ctx));
  const names = (await fsp.readdir(dir).catch(() => [] as string[])).filter((n) => /\.jar(\.disabled)?$/i.test(n));
  const out: InstalledContent[] = [];
  for (const n of names.slice(0, 500)) {
    const abs = path.join(dir, n);
    const st = await fsp.lstat(abs).catch(() => null);
    if (!st || !st.isFile()) continue;
    const ident = await jarIdentity(abs);
    out.push({ file: n, enabled: !n.endsWith('.disabled'), size: st.size, sha1: await sha1File(abs), modId: ident.id, name: ident.name, projectId: null, title: null, versionNumber: null, side: kind === 'plugin' ? 'server' : 'unknown', update: null });
  }
  // Identification par empreinte auprès de Modrinth (facultatif : sans réseau, la liste reste utilisable).
  try {
    if (out.length) {
      const known = await postJson<Record<string, { project_id: string; version_number: string; id: string }>>(`${API}/version_files`, { hashes: out.map((o) => o.sha1), algorithm: 'sha1' });
      const ids = [...new Set(Object.values(known).map((v) => v.project_id))].filter((i) => ID_RE.test(i));
      const projects = ids.length ? await getJson<{ id: string; title: string; client_side?: string }[]>(`${API}/projects?ids=${encodeURIComponent(JSON.stringify(ids))}`) : [];
      for (const o of out) {
        const v = known[o.sha1];
        if (!v) continue;
        const p = projects.find((x) => x.id === v.project_id);
        o.projectId = v.project_id;
        o.versionNumber = String(v.version_number).slice(0, 60);
        o.title = p ? String(p.title).slice(0, 100) : null;
        o.side = sideOf(kind, p?.client_side);
      }
    }
  } catch {
    /* hors ligne */
  }
  return out.sort((a, b) => (a.title ?? a.name ?? a.file).localeCompare(b.title ?? b.name ?? b.file));
}

/** Mises à jour disponibles (même loader, même version de Minecraft). */
export async function findUpdates(items: InstalledContent[], type: ServerType, mc: string, ctx: ContentCtx = {}): Promise<Record<string, ModrinthVersionChoice>> {
  const known = items.filter((i) => i.projectId);
  if (!known.length) return {};
  const r = await postJson<Record<string, ApiVersion>>(`${API}/version_files/update`, { hashes: known.map((k) => k.sha1), algorithm: 'sha1', loaders: loadersFor(type, ctx), game_versions: [mc] });
  const out: Record<string, ModrinthVersionChoice> = {};
  for (const k of known) {
    const v = r[k.sha1];
    if (!v) continue;
    const file = v.files.find((f) => f.primary) ?? v.files[0];
    if (!file || file.hashes.sha1 === k.sha1 || !FILE_RE.test(file.filename) || !/^[a-f0-9]{128}$/.test(file.hashes.sha512)) continue;
    out[k.file] = {
      projectId: v.project_id,
      title: k.title ?? k.file,
      versionId: v.id,
      versionNumber: String(v.version_number).slice(0, 60),
      versionType: v.version_type,
      filename: file.filename,
      url: file.url,
      sha512: file.hashes.sha512,
      size: file.size,
      side: k.side,
      requiredDeps: [],
      incompatible: [],
    };
  }
  return out;
}

// ---------------------------------------------------------------------------
// Diagnostic de crash : quel mod ou plugin est probablement en cause ?
// ---------------------------------------------------------------------------
export function suspectsFromLogs(lines: string[], installed: InstalledContent[]): { file: string; label: string; evidence: string }[] {
  const text = lines.slice(-600);
  const out = new Map<string, { file: string; label: string; evidence: string }>();
  for (const item of installed.filter((i) => i.enabled)) {
    const keys = [item.modId, item.name, item.file.replace(/\.jar$/i, '')].filter((k): k is string => !!k && k.length >= 3);
    for (const line of text) {
      const l = line.toLowerCase();
      const hit = keys.find((k) => {
        const kl = k.toLowerCase();
        // Formulations typiques de Fabric / Forge / NeoForge / Paper quand un mod ou plugin fait planter le serveur.
        return (
          (l.includes(kl) && /(error|exception|failed|crash|could not|incompatible|requires|caused by|mixin)/i.test(line)) ||
          l.includes(`mods/${kl}`) ||
          l.includes(`plugins/${kl}`)
        );
      });
      if (hit) {
        out.set(item.file, { file: item.file, label: item.title ?? item.name ?? item.file, evidence: line.slice(0, 240) });
        break;
      }
    }
  }
  return [...out.values()].slice(0, 5);
}

export { sha256File };
