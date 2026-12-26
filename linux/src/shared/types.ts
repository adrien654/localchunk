import { t } from './i18n';
// Types partagés entre le processus principal et l'interface.
// Uniquement des types : rien ici n'est exécuté.

export type ServerType = 'vanilla' | 'paper' | 'purpur' | 'fabric' | 'forge' | 'neoforge';

export const SERVER_TYPES: readonly ServerType[] = ['vanilla', 'paper', 'purpur', 'fabric', 'forge', 'neoforge'];

/**
 * Accès au serveur :
 * - localhost : ce PC uniquement (127.0.0.1) ;
 * - lan : Wi-Fi / réseau local (IP privée), avec une règle de pare-feu « réseaux privés » ;
 * - playit : réseau local + tunnel playit.gg (à activer d'abord dans les Paramètres).
 */
export type NetworkMode = 'localhost' | 'lan' | 'playit' | 'p2p';

export interface AppSettings {
  backupsRoot: string;
  /** playit.gg désactivé par défaut : il faut l'activer explicitement ici. */
  playitEnabled: boolean;
  /** Nombre de backups non épinglés gardés par serveur (les plus anciens sont supprimés). */
  retention: number;
  /** Notifications Windows (plantage, alerte anti-cheat, alerte de sécurité). */
  notifications: boolean;
}

export interface NetworkInfo {
  privateIps: string[];
  /** Catégories Windows des réseaux connectés : Public, Private, DomainAuthenticated. */
  categories: string[];
}

export type ServerStatus = 'stopped' | 'installing' | 'starting' | 'running' | 'stopping' | 'backing-up' | 'restoring' | 'crashed';

export interface ServerConfig {
  id: string;
  name: string;
  type: ServerType;
  mcVersion: string;
  /** Version du loader (Fabric, Forge, NeoForge) ou build (Paper, Purpur). */
  loaderVersion: string | null;
  javaMajor: number;
  ramMb: number;
  port: number;
  /** Dossier du serveur (chemin absolu). */
  dir: string;
  network: NetworkMode;
  /** Règle de pare-feu créée par l'app (port + java), pour savoir quand la refaire. */
  firewall: { port: number; javaExe: string; scopeVersion?: number } | null;
  eulaAcceptedAt: string | null;
  createdAt: string;
  /** Comment lancer le serveur, déterminé à l'installation. */
  launch: LaunchSpec | null;
  /** Dernier démarrage réussi (« Done ») : sert à vérifier qu'un réglage a bien été pris en compte. */
  lastReadyAt?: string;
  /** Plugins réellement activés lors du dernier démarrage (lus dans la console). */
  lastPlugins?: string[];
  anticheat?: { xrayAt?: string; grimAt?: string };
  schedule?: ScheduleTask[];
  /** Serveur hybride (mods + plugins) : Arclight ou Youer. */
  hybrid?: HybridInfo | null;
  /** Dernier test d'hybride sur une copie du monde (obligatoire avant activation). */
  hybridTest?: HybridTestResult | null;
  /** Empreinte du fichier lancé (jar ou fichier d'arguments), vérifiée à chaque démarrage. */
  launchSha256?: string;
  /** Ancienne empreinte globale des bibliothèques (1.2.6 et avant), remplacée par launchDeps. */
  libsSha256?: string;
  /** Empreintes des autres fichiers chargés au lancement : bibliothèques et server.jar de Fabric. */
  launchDeps?: Record<string, string>;
  /** Empreintes des mods/plugins après le dernier changement fait par l'app. */
  contentSnapshot?: Record<string, string>;
  /** Référence d'un mod/plugin au moment où il a été désactivé ('' = il n'était pas accepté). */
  disabledRefs?: Record<string, string>;
  /** Opérateurs connus (ajoutés par l'app ou acceptés par l'utilisateur). */
  knownOps?: string[];
  /** Joueurs à ajouter à la whitelist au prochain démarrage. */
  pendingWhitelist?: string[];
  /** Dernier backup complet. */
  lastBackupAt?: string;
  securityAlerts?: SecurityAlert[];
  /** Notifications Discord (webhook). L'URL complète n'est jamais envoyée à l'interface (masquée). */
  discord?: DiscordSettings;
}

export interface DiscordSettings {
  url: string;
  /** Arrivées et départs de joueurs, avec le nombre de connectés. */
  players: boolean;
  /** Serveur allumé, arrêté ou planté. */
  status: boolean;
}

export type LaunchSpec =
  | { kind: 'jar'; jar: string }
  | { kind: 'argsfile'; argsFile: string };

export interface ServerView extends ServerConfig {
  status: ServerStatus;
  /** Après un plantage : mods ou plugins probablement en cause (d'après les logs). */
  crashSuspects: CrashSuspect[];
  /** Ports ouverts par le serveur EN PLUS du port Minecraft (plugins, mods). */
  extraPorts: { proto: 'TCP' | 'UDP'; address: string; port: number }[];
  whitelist: boolean;
  players: string[];
  orphanPid: number | null;
  /**
   * Mode réseau changé pendant que le serveur tourne (Minecraft ne lit son adresse d'écoute qu'au démarrage) :
   * 'lan-open' = encore ouvert au réseau local, 'lan-closed' = pas encore ouvert, null = mode appliqué.
   */
  networkPending: 'lan-open' | 'lan-closed' | null;
}

export interface VersionOption {
  id: string;
  /** true = version stable (release), false = snapshot / pré-version / bêta. */
  stable: boolean;
  note?: string;
}

export interface BackupMeta {
  id: string;
  serverId: string;
  serverName: string;
  createdAt: string;
  kind: 'manual' | 'before-delete' | 'before-restore' | 'before-import' | 'scheduled' | 'deployment';
  label: string;
  note: string;
  pinned: boolean;
  sizeBytes: number;
  sha256: string;
  fileCount: number;
  hot: boolean;
  /** full = tout le serveur ; configs = fichiers de configuration seulement (déploiements de config). */
  scope?: 'full' | 'configs';
  server: { type: ServerType; mcVersion: string; loaderVersion: string | null; javaMajor: number };
  file: string;
}

export interface BackupVerifyResult {
  ok: boolean;
  message: string;
}

export interface CreateServerInput {
  name: string;
  type: ServerType;
  mcVersion: string;
  loaderVersion: string | null;
  ramMb: number;
  acceptEula: boolean;
  /** Webhook Discord facultatif (notifications de ce serveur uniquement). */
  discordWebhook?: string | null;
}

export interface AppInfo {
  version: string;
  totalRamMb: number;
  reservedRamMb: number;
  serversRoot: string;
  backupsRoot: string;
  elevated: boolean;
  settings: AppSettings;
  /** système (win32, linux) — certaines options n'existent que sous Windows. */
  platform: string;
}

export interface StartResult {
  ok: boolean;
  /** Avertissement nécessitant une confirmation (ex : RAM). */
  confirm?: string;
}

/** Erreur présentée à l'utilisateur : message clair + quoi faire. */
export interface UserFacingError {
  message: string;
  hint: string;
}

export type IpcResult<T> = { ok: true; data: T } | { ok: false; error: UserFacingError };

export interface LogLine {
  serverId: string;
  t: number;
  text: string;
  stream: 'out' | 'err' | 'app';
}

export interface ProgressEvent {
  serverId: string;
  step: string;
  /** 0..1, ou null si inconnu */
  ratio: number | null;
}

export const SERVER_TYPE_INFO: Record<ServerType, { label: string; description: string; plugins: boolean; mods: boolean }> = {
  vanilla: {
    label: 'Vanilla',
    description: t('Le serveur officiel de Mojang, sans aucune modification. Le plus fidèle au jeu, mais sans plugins ni mods.'),
    plugins: false,
    mods: false,
  },
  paper: {
    label: 'Paper',
    description: t('Serveur optimisé et très populaire, compatible avec les plugins Bukkit/Spigot/Paper. Le meilleur choix pour la plupart des serveurs entre amis.'),
    plugins: true,
    mods: false,
  },
  purpur: {
    label: 'Purpur',
    description: t('Basé sur Paper, avec beaucoup d\'options de gameplay en plus. Compatible avec les plugins Paper. Builds parfois marqués expérimentaux.'),
    plugins: true,
    mods: false,
  },
  fabric: {
    label: 'Fabric',
    description: t('Chargeur de mods léger et rapide à suivre les nouvelles versions. Les joueurs doivent souvent installer les mêmes mods.'),
    plugins: false,
    mods: true,
  },
  forge: {
    label: 'Forge',
    description: t('Le chargeur de mods historique, avec un très grand catalogue de mods (surtout sur les anciennes versions).'),
    plugins: false,
    mods: true,
  },
  neoforge: {
    label: 'NeoForge',
    description: t('Le successeur moderne de Forge, utilisé par la plupart des gros mods récents.'),
    plugins: false,
    mods: true,
  },
};

export interface MetricsSample {
  t: number;
  /** CPU total du PC, en %. */
  cpu: number;
  ramUsedMb: number;
  ramTotalMb: number;
  /** GPU (moteur 3D le plus chargé), en % ; null si Windows ne fournit pas la mesure. */
  gpu: number | null;
  /** Par serveur allumé : CPU en % du PC entier, RAM réellement utilisée par Java. */
  servers: Record<string, { cpu: number; ramMb: number }>;
}

export interface PlayitTunnel {
  id: string;
  /** Adresse publique à donner aux joueurs. */
  address: string;
  /** Port local visé (celui d'un serveur de l'app). */
  port: number;
  disabled: boolean;
  reason: string | null;
}

export interface PlayitView {
  linked: boolean;
  phase: 'off' | 'starting' | 'running' | 'invalid-secret' | 'over-limit' | 'error' | 'blocked';
  message: string | null;
  accountStatus: string | null;
  tunnels: PlayitTunnel[];
  pending: string[];
  notices: string[];
  /** Adresse playit.gg à ouvrir pendant la liaison du compte. */
  claimUrl: string | null;
  agentVersion: string;
}

export interface FileEntry {
  name: string;
  dir: boolean;
  size: number;
  mtime: number;
  editable: boolean;
  viewable: boolean;
}

export interface PlayerLists {
  online: string[];
  whitelist: string[];
  ops: string[];
  banned: { name: string; reason: string; created: string }[];
}

export type PlayerAction = 'whitelist-add' | 'whitelist-remove' | 'op' | 'deop' | 'kick' | 'ban' | 'pardon';

export interface PropsField {
  key: string;
  label: string;
  kind: 'text' | 'int' | 'bool' | 'enum';
  min?: number;
  max?: number;
  options?: string[];
  labels?: string[];
  help?: string;
}

export interface PropsForm {
  fields: PropsField[];
  values: Record<string, string>;
  locked: Record<string, string>;
  hasIcon: boolean;
}

export type DeployKind = 'creation' | 'version' | 'mod-add' | 'mod-update' | 'mod-remove' | 'mod-toggle' | 'pack' | 'config' | 'anticheat' | 'hybrid';

export interface DeploymentRecord {
  id: string;
  at: string;
  kind: DeployKind;
  summary: string;
  changes: string[];
  /** Backup fait juste avant (null pour une création). */
  before: string | null;
  /** Point de sauvegarde après réussite. */
  after: string | null;
  scope: 'full' | 'configs';
  status: 'ok' | 'failed' | 'rolled-back';
  /** Résultat du premier démarrage après le déploiement. */
  startCheck: 'pending' | 'ok' | 'failed' | 'n/a';
  sizeBytes: number;
  note: string;
  error?: string;
  /** Calculé à l'affichage : le backup d'avant existe encore (la rétention a pu le supprimer). */
  canRollback?: boolean;
}

export type ContentKind = 'mod' | 'plugin';
/** server = serveur uniquement ; both = à installer aussi chez les joueurs ; optional = facultatif chez les joueurs. */
export type SideInfo = 'server' | 'both' | 'optional' | 'unknown';

export interface ModrinthHit {
  id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  downloads: number;
  updated: string;
  side: SideInfo;
}

export interface ModrinthVersionChoice {
  projectId: string;
  title: string;
  versionId: string;
  versionNumber: string;
  versionType: 'release' | 'beta' | 'alpha';
  filename: string;
  url: string;
  sha512: string;
  size: number;
  side: SideInfo;
  requiredDeps: string[];
  incompatible: string[];
  /** Popularité et activité du projet (signaux de confiance, pas une garantie). */
  downloads?: number;
  updated?: string;
}

export interface InstallPlan {
  main: ModrinthVersionChoice;
  deps: ModrinthVersionChoice[];
  /** Dépendances introuvables pour cette version / ce loader. */
  missingDeps: string[];
  /** Contenu déjà installé déclaré incompatible. */
  conflicts: string[];
  /** Signaux de prudence : projet peu utilisé, abandonné, version non stable. */
  risks: string[];
}

export interface InstalledContent {
  file: string;
  enabled: boolean;
  size: number;
  sha1: string;
  modId: string | null;
  name: string | null;
  projectId: string | null;
  title: string | null;
  versionNumber: string | null;
  side: SideInfo;
  update: { versionNumber: string; versionType: string } | null;
}

export interface CrashSuspect {
  file: string;
  label: string;
  evidence: string;
}

export interface AntiCheatStatus {
  supported: boolean;
  reason: string | null;
  running: boolean;
  xray: {
    /** Mode lu dans les fichiers (0 = désactivé, null = fichier absent/illisible). */
    overworld: number | null;
    nether: number | null;
    needsFirstStart: boolean;
    /** Vrai seulement si les fichiers relus sont configurés ET que le serveur a redémarré depuis. */
    active: boolean;
    pendingRestart: boolean;
  };
  grim: { installed: boolean; file: string | null; loaded: boolean | null; mode: 'alert' | 'kick' | 'ban' | null; configExists: boolean; active: boolean; pendingRestart: boolean };
  coreprotect: { installed: boolean; file: string | null; loaded: boolean | null; active: boolean };
  alerts: { at: string; player: string; check: string }[];
  /** Serveur hybride : protections par plugins possibles, mais compatibilité non garantie. */
  hybrid: HybridKind | null;
  /** L'anti-xray intégré n'existe que sur Paper / Purpur. */
  xrayAvailable: boolean;
  warnings: string[];
  /** Mods installés connus pour provoquer des faux positifs (mouvements / combats modifiés). */
  riskyMods: string[];
  alternatives: { id: 'grim-fabric' | 'ledger' | 'hybrid'; label: string; description: string; installed: boolean }[];
}

export interface ScheduleTask {
  id: string;
  kind: 'restart' | 'backup';
  /** Jours de la semaine (0 = dimanche … 6 = samedi). */
  days: number[];
  /** Heure locale « HH:MM ». */
  time: string;
  enabled: boolean;
  lastRun?: string;
  lastResult?: string;
}

export type HybridKind = 'arclight' | 'youer';

export interface HybridOption {
  key: string;
  kind: HybridKind;
  label: string;
  available: boolean;
  prerelease: boolean;
  /** Pourquoi la combinaison est impossible (affichée grisée). */
  reason: string | null;
  sha256: string | null;
  date: string | null;
}

export interface HybridInfo {
  kind: HybridKind;
  version: string;
  sha256: string;
  jar: string;
  previousLaunch: LaunchSpec | null;
  previousSha?: string | null;
  previousDeps?: Record<string, string>;
}

export interface HybridTestResult {
  key: string;
  ok: boolean;
  seconds: number;
  pluginsDir: boolean;
  tail: string[];
  at: string;
}

export interface SecurityAlert {
  id: string;
  kind: 'new-op' | 'content-changed' | 'tampered';
  at: string;
  message: string;
  detail: string[];
  /** Fichiers concernés et leur empreinte au moment de l'alerte : « accepter » ne vaut que pour eux. */
  files?: Record<string, string>;
}

// ---------------------------------------------------------------------------
// Protections à cocher (anti-AFK, anti-vol, etc.). null = option absente pour ce type de serveur.
// ---------------------------------------------------------------------------
export interface Protections {
  antiAfk: { enabled: boolean; minutes: number };
  antiFly: boolean;
  secureChat: boolean;
  hideOnlinePlayers: boolean;
  itemObfuscation: boolean | null;
  packetLimiter: boolean | null;
  antiSeedCracking: boolean | null;
  /** Paper/Purpur : fichiers config/ créés (après un 1er démarrage). */
  paperConfigReady?: boolean;
}

// ---------------------------------------------------------------------------
// LocalChunk P2P (hôte)
// ---------------------------------------------------------------------------
export interface P2PPeer {
  key: string;
  short: string;
  name: string | null;
  since: string;
  streams: number;
}
export interface P2PInfo {
  code: string;
  link: string;
  keyShort: string;
  online: boolean;
  starting: boolean;
  accepting: boolean;
  peers: P2PPeer[];
  banned: { key: string; short: string }[];
  warning: string | null;
}
