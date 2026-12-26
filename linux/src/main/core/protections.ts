import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { parseDocument } from 'yaml';
import type { Protections, ServerType } from '../../shared/types';
import { UserError } from './errors';
import { pathExists, writeFileAtomic } from './fsSafe';
import { applyProperties, readProperties } from './properties';
import { t } from '../../shared/i18n';

/**
 * Protections anti-triche « à cocher ». Chaque option écrit UNE clé officielle (server.properties,
 * ou configs Paper vérifiées sur Paper/Purpur 26.4), et l'état affiché est toujours RELU depuis les fichiers.
 */
const PAPER_GLOBAL = 'config/paper-global.yml';
const PAPER_WORLD = 'config/paper-world-defaults.yml';

export const paperLike = (t: ServerType) => t === 'paper' || t === 'purpur';

async function editYaml(file: string, fn: (doc: ReturnType<typeof parseDocument>) => void): Promise<void> {
  const doc = parseDocument(await fsp.readFile(file, 'utf8'));
  if (doc.errors.length) throw new UserError(t('Le fichier {0} n\'est pas un YAML valide.', path.basename(file)), t('Corrige-le dans l\'onglet Fichiers ou restaure un backup.'));
  fn(doc);
  await writeFileAtomic(file, doc.toString());
}

async function readYaml(file: string): Promise<ReturnType<typeof parseDocument> | null> {
  try {
    const doc = parseDocument(await fsp.readFile(file, 'utf8'));
    return doc.errors.length ? null : doc;
  } catch {
    return null;
  }
}

export async function readProtections(dir: string, type: ServerType): Promise<Protections> {
  const p = await readProperties(dir);
  const idle = Number(p.get('player-idle-timeout') || '0');
  const out: Protections = {
    antiAfk: { enabled: idle > 0, minutes: idle > 0 ? idle : 15 },
    antiFly: p.get('allow-flight') !== 'true',
    secureChat: p.get('enforce-secure-profile') !== 'false',
    hideOnlinePlayers: p.get('hide-online-players') === 'true',
    itemObfuscation: null,
    packetLimiter: null,
    antiSeedCracking: null,
    paperConfigReady: false,
  };
  if (!paperLike(type)) return out;
  const g = await readYaml(path.join(dir, PAPER_GLOBAL));
  const w = await readYaml(path.join(dir, PAPER_WORLD));
  out.paperConfigReady = !!g && !!w;
  if (g) {
    out.itemObfuscation = g.getIn(['anticheat', 'obfuscation', 'items', 'enable-item-obfuscation']) === true;
    const rate = Number(g.getIn(['packet-limiter', 'all-packets', 'max-packet-rate']));
    out.packetLimiter = Number.isFinite(rate) && rate > 0;
  }
  // Décorations (minerais, arbres) ET structures (villages, forteresses) : les deux doivent être aléatoires.
  if (w) out.antiSeedCracking = w.getIn(['feature-seeds', 'generate-random-seeds-for-all']) === true && w.getIn(['structure-seeds', 'generate-random-seeds-for-all']) === true;
  return out;
}

/** Écrit les protections demandées. Les options Paper exigent que le serveur ait démarré une fois (fichiers créés). */
export async function applyProtections(dir: string, type: ServerType, want: Protections): Promise<string[]> {
  const minutes = Math.round(want.antiAfk.minutes);
  if (want.antiAfk.enabled && (!Number.isInteger(minutes) || minutes < 1 || minutes > 1440)) {
    throw new UserError(t('Délai anti-AFK invalide.'), t('Choisis entre 1 et 1440 minutes.'));
  }
  const changes: string[] = [];
  await applyProperties(dir, {
    'player-idle-timeout': want.antiAfk.enabled ? String(minutes) : '0',
    'allow-flight': want.antiFly ? 'false' : 'true',
    'enforce-secure-profile': want.secureChat ? 'true' : 'false',
    'hide-online-players': want.hideOnlinePlayers ? 'true' : 'false',
  });
  changes.push(t('server.properties : anti-AFK {0}, anti-vol {1}, chat signé {2}, liste des joueurs {3}', want.antiAfk.enabled ? `${minutes} min` : t('désactivé'), want.antiFly ? t('activé') : t('désactivé'), want.secureChat ? t('obligatoire') : t('facultatif'), want.hideOnlinePlayers ? t('cachée') : t('visible')));

  if (type === 'purpur') {
    // Purpur : un joueur inactif est seulement marqué « AFK » si kick-if-idle=false. On aligne sur le choix.
    const purpur = path.join(dir, 'purpur.yml');
    if (await pathExists(purpur)) {
      await editYaml(purpur, (d) => d.setIn(['world-settings', 'default', 'gameplay-mechanics', 'player', 'idle-timeout', 'kick-if-idle'], want.antiAfk.enabled));
      changes.push(t('purpur.yml : expulsion des joueurs AFK {0}', want.antiAfk.enabled ? t('activée') : t('désactivée')));
    }
  }

  if (!paperLike(type)) return changes;
  const g = path.join(dir, PAPER_GLOBAL);
  const w = path.join(dir, PAPER_WORLD);
  const ready = (await pathExists(g)) && (await pathExists(w));
  const paperWanted = want.itemObfuscation !== null || want.packetLimiter !== null || want.antiSeedCracking !== null;
  if (!ready) {
    if (paperWanted) changes.push(t('Options Paper non appliquées : démarre le serveur une première fois pour créer ses fichiers de configuration.'));
    return changes;
  }
  await editYaml(g, (d) => {
    if (want.itemObfuscation !== null) d.setIn(['anticheat', 'obfuscation', 'items', 'enable-item-obfuscation'], want.itemObfuscation);
    if (want.packetLimiter !== null) {
      // Valeurs par défaut de Paper (500 paquets / 7 s, expulsion). -1 = limiteur coupé.
      d.setIn(['packet-limiter', 'all-packets', 'action'], 'KICK');
      d.setIn(['packet-limiter', 'all-packets', 'interval'], 7.0);
      d.setIn(['packet-limiter', 'all-packets', 'max-packet-rate'], want.packetLimiter ? 500.0 : -1.0);
    }
  });
  if (want.antiSeedCracking !== null) {
    await editYaml(w, (d) => {
      d.setIn(['feature-seeds', 'generate-random-seeds-for-all'], want.antiSeedCracking);
      d.setIn(['structure-seeds', 'generate-random-seeds-for-all'], want.antiSeedCracking);
    });
  }
  changes.push(t('configs Paper : masquage des objets {0}, limiteur de paquets {1}, anti-seed-cracking {2}', want.itemObfuscation ? t('activé') : t('désactivé'), want.packetLimiter ? t('activé') : t('désactivé'), want.antiSeedCracking ? t('activé') : t('désactivé')));
  return changes;
}

/** Comparaison relue/écrite (null = option non concernée). */
export function sameProtections(a: Protections, b: Protections): boolean {
  const k = (p: Protections) => [p.antiAfk.enabled, p.antiAfk.enabled ? p.antiAfk.minutes : 0, p.antiFly, p.secureChat, p.hideOnlinePlayers, p.itemObfuscation, p.packetLimiter, p.antiSeedCracking].join('|');
  return k(a) === k(b);
}
