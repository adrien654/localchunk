import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { parseDocument, isMap, isSeq, YAMLSeq, type Document } from 'yaml';
import { UserError } from './errors';
import { pathExists, writeFileAtomic } from './fsSafe';
import { t } from '../../shared/i18n';

// ---------------------------------------------------------------------------
// Anti-xray de Paper — réglages officiels recommandés (docs.papermc.io/paper/anti-xray, mai 2026)
// ---------------------------------------------------------------------------
const OVERWORLD_HIDDEN_1 = ['chest', 'coal_ore', 'deepslate_coal_ore', 'copper_ore', 'deepslate_copper_ore', 'raw_copper_block', 'diamond_ore', 'deepslate_diamond_ore', 'emerald_ore', 'deepslate_emerald_ore', 'gold_ore', 'deepslate_gold_ore', 'iron_ore', 'deepslate_iron_ore', 'raw_iron_block', 'lapis_ore', 'deepslate_lapis_ore', 'redstone_ore', 'deepslate_redstone_ore'];
// Mode 2 : la doc ajoute « air » (trous factices) mais prévient d'une baisse de FPS chez les joueurs : on ne l'ajoute pas.
const OVERWORLD_HIDDEN_2 = ['copper_ore', 'deepslate_copper_ore', 'raw_copper_block', 'diamond_ore', 'deepslate_diamond_ore', 'gold_ore', 'deepslate_gold_ore', 'iron_ore', 'deepslate_iron_ore', 'raw_iron_block', 'lapis_ore', 'deepslate_lapis_ore', 'redstone_ore', 'deepslate_redstone_ore'];
const OVERWORLD_REPL_2 = ['chest', 'amethyst_block', 'andesite', 'budding_amethyst', 'calcite', 'coal_ore', 'deepslate_coal_ore', 'deepslate', 'diorite', 'dirt', 'emerald_ore', 'deepslate_emerald_ore', 'granite', 'gravel', 'oak_planks', 'smooth_basalt', 'stone', 'tuff'];
const NETHER_HIDDEN_1 = ['ancient_debris', 'nether_gold_ore', 'nether_quartz_ore'];
const NETHER_HIDDEN_2 = ['ancient_debris', 'bone_block', 'glowstone', 'magma_block', 'nether_bricks', 'nether_gold_ore', 'nether_quartz_ore', 'polished_blackstone_bricks'];
const NETHER_REPL_2 = ['basalt', 'blackstone', 'gravel', 'netherrack', 'soul_sand', 'soul_soil'];

export interface XrayFiles {
  overworld: string | null;
  nether: string | null;
}

/** Fichiers de config par monde : ancien format (world_nether/) ou nouveau (world/dimensions/minecraft/the_nether/). */
export async function findWorldConfigs(serverDir: string, level: string): Promise<XrayFiles> {
  const pick = async (cands: string[]) => {
    for (const c of cands) if (await pathExists(path.join(serverDir, c))) return c;
    return null;
  };
  return {
    overworld: await pick([`${level}/dimensions/minecraft/overworld/paper-world.yml`, `${level}/paper-world.yml`]),
    nether: await pick([`${level}/dimensions/minecraft/the_nether/paper-world.yml`, `${level}_nether/paper-world.yml`]),
  };
}

function settingsFor(dim: 'overworld' | 'nether', mode: 0 | 1 | 2): Record<string, unknown> {
  if (mode === 0) return { enabled: false };
  const base = { enabled: true, 'engine-mode': mode, 'lava-obscures': false, 'update-radius': 2, 'use-permission': false, 'max-block-height': dim === 'overworld' ? 64 : 128 };
  if (dim === 'overworld') return { ...base, 'hidden-blocks': mode === 1 ? OVERWORLD_HIDDEN_1 : OVERWORLD_HIDDEN_2, 'replacement-blocks': mode === 1 ? [] : OVERWORLD_REPL_2 };
  return { ...base, 'hidden-blocks': mode === 1 ? NETHER_HIDDEN_1 : NETHER_HIDDEN_2, 'replacement-blocks': mode === 1 ? [] : NETHER_REPL_2 };
}

async function editYaml(file: string, fn: (doc: Document) => void): Promise<void> {
  const text = await fsp.readFile(file, 'utf8');
  const doc = parseDocument(text);
  if (doc.errors.length) throw new UserError(t('Le fichier {0} n\'est pas un YAML valide.', path.basename(file)), t('Corrige-le dans l\'onglet Fichiers ou restaure un backup.'));
  fn(doc);
  await writeFileAtomic(file, doc.toString());
}

export async function applyAntiXray(serverDir: string, files: XrayFiles, mode: 0 | 1 | 2): Promise<string[]> {
  const changes: string[] = [];
  for (const dim of ['overworld', 'nether'] as const) {
    const rel = files[dim];
    if (!rel) continue;
    await editYaml(path.join(serverDir, rel), (doc) => {
      for (const [k, v] of Object.entries(settingsFor(dim, mode))) doc.setIn(['anticheat', 'anti-xray', k], v);
    });
    changes.push(`${rel} : anti-xray ${mode === 0 ? t('désactivé') : `mode ${mode}`}`);
  }
  return changes;
}

/** Relit les fichiers : renvoie le mode réellement configuré dans CHAQUE dimension. */
export async function readAntiXray(serverDir: string, files: XrayFiles): Promise<{ overworld: number | null; nether: number | null }> {
  const read = async (rel: string | null) => {
    if (!rel) return null;
    try {
      const doc = parseDocument(await fsp.readFile(path.join(serverDir, rel), 'utf8'));
      if (doc.getIn(['anticheat', 'anti-xray', 'enabled']) !== true) return 0;
      const m = Number(doc.getIn(['anticheat', 'anti-xray', 'engine-mode']));
      return m === 1 || m === 2 || m === 3 ? m : null;
    } catch {
      return null;
    }
  };
  return { overworld: await read(files.overworld), nether: await read(files.nether) };
}

// ---------------------------------------------------------------------------
// GrimAC : sanctions (punishments.yml). Par défaut : alertes uniquement, aucun ban.
// ---------------------------------------------------------------------------
export type GrimMode = 'alert' | 'kick' | 'ban';
const KEEP = /\[(alert|webhook|log)\]/i;

export const GRIM_PUNISHMENTS = 'plugins/GrimAC/punishments.yml';

/**
 * Réécrit toutes les listes « commands » : on garde les alertes, on retire toute sanction,
 * puis on ajoute la sanction choisie (kick ou ban) au seuil donné.
 */
export async function applyGrimMode(serverDir: string, mode: GrimMode, threshold: number): Promise<string[]> {
  const file = path.join(serverDir, ...GRIM_PUNISHMENTS.split('/'));
  if (!(await pathExists(file))) throw new UserError(t('Le fichier de sanctions de GrimAC n\'existe pas encore.'), t('Démarre le serveur une fois avec GrimAC installé : il crée sa configuration.'));
  if (!Number.isInteger(threshold) || threshold < 5 || threshold > 1000) throw new UserError(t('Le seuil doit être compris entre 5 et 1000 alertes.'), t('Choisis un seuil plus élevé pour éviter les sanctions injustes.'));
  let lists = 0;
  await editYaml(file, (doc) => {
    const walk = (node: unknown) => {
      if (isMap(node)) {
        for (const pair of node.items) {
          const key = String((pair.key as { value?: unknown })?.value ?? pair.key);
          if (key === 'commands' && isSeq(pair.value)) {
            const seq = pair.value as YAMLSeq;
            const kept = seq.items.map((i) => String((i as { value?: unknown })?.value ?? i)).filter((c) => KEEP.test(c));
            if (mode === 'kick') kept.push(`${threshold}:${threshold} kick %player% ${t('Triche détectée')} (%check_name%)`);
            if (mode === 'ban') kept.push(`${threshold}:0 ban %player% ${t('Triche détectée')} (%check_name%)`);
            pair.value = doc.createNode(kept);
            lists++;
          } else walk(pair.value);
        }
      } else if (isSeq(node)) node.items.forEach(walk);
    };
    walk(doc.contents);
  });
  if (lists === 0) throw new UserError(t('Format du fichier de sanctions GrimAC inattendu : rien n\'a été modifié.'), t('Vérifie le fichier dans l\'onglet Fichiers.'));
  return [t('{0} : {1} ({2} catégories)', GRIM_PUNISHMENTS, mode === 'alert' ? t('alertes uniquement') : t('{0} à partir de {1} alertes', mode, threshold), lists)];
}

/** Relit les sanctions : 'alert' si aucune commande de sanction, sinon 'kick' / 'ban', null si illisible. */
export async function readGrimMode(serverDir: string): Promise<GrimMode | null> {
  try {
    const text = await fsp.readFile(path.join(serverDir, ...GRIM_PUNISHMENTS.split('/')), 'utf8');
    const doc = parseDocument(text);
    if (doc.errors.length) return null;
    let mode: GrimMode = 'alert';
    const walk = (node: unknown) => {
      if (isMap(node)) {
        for (const pair of node.items) {
          const key = String((pair.key as { value?: unknown })?.value ?? pair.key);
          if (key === 'commands' && isSeq(pair.value)) {
            for (const i of (pair.value as YAMLSeq).items) {
              const c = String((i as { value?: unknown })?.value ?? i);
              if (KEEP.test(c)) continue;
              if (/\bban\b/i.test(c)) mode = 'ban';
              else if (/\bkick\b/i.test(c) && mode !== 'ban') mode = 'kick';
            }
          } else walk(pair.value);
        }
      } else if (isSeq(node)) node.items.forEach(walk);
    };
    walk(doc.contents);
    return mode;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Journal des alertes (lignes de console de GrimAC)
// ---------------------------------------------------------------------------
/** Format attendu « … NomJoueur failed NomCheck … » (non vérifié en conditions réelles : nécessite un tricheur). */
export function parseGrimAlert(line: string): { player: string; check: string } | null {
  // Préfixe de Grim juste après l'en-tête du journal : un joueur ne peut pas imiter une alerte dans le chat.
  const body = /^(?:\[[^\]]*\] ?)+:\s*[[(]?Grim(?:AC)?\b[^A-Za-z0-9_<]*(.*)$/i.exec(line)?.[1];
  if (!body) return null;
  const m = /^([A-Za-z0-9_]{3,16}) failed ([A-Za-z][A-Za-z0-9 _-]{1,40}?)(?: \(|\s*$| x\d| VL)/.exec(body);
  return m ? { player: m[1]!, check: m[2]!.trim() } : null;
}

// ---------------------------------------------------------------------------
// CoreProtect : paramètres de recherche / rollback validés (aucun texte libre)
// ---------------------------------------------------------------------------
export function coreProtectArgs(p: { user?: string; time: string; radius?: string }): string {
  const parts: string[] = [];
  if (p.user) {
    if (!/^[A-Za-z0-9_#]{2,16}$/.test(p.user)) throw new UserError(t('Pseudo invalide.'), t('3 à 16 caractères : lettres, chiffres et « _ ».'));
    parts.push(`u:${p.user}`);
  }
  if (!/^\d{1,4}[smhdw]$/.test(p.time)) throw new UserError(t('Durée invalide.'), t('Exemples : {0}', '30m, 2h, 1d, 1w'));
  parts.push(`t:${p.time}`);
  const r = p.radius ?? '#global';
  if (!/^(#global|\d{1,4})$/.test(r)) throw new UserError(t('Rayon invalide.'), t('Un nombre de blocs, ou « #global ».'));
  parts.push(`r:${r}`);
  return parts.join(' ');
}
