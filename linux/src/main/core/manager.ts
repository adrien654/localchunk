import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import * as crypto from 'node:crypto';
import { EventEmitter } from 'node:events';
import type {
  BackupMeta,
  BackupVerifyResult,
  CreateServerInput,
  LaunchSpec,
  Protections,
  LogLine,
  ProgressEvent,
  ServerConfig,
  ServerStatus,
  ServerView,
  StartResult,
} from '../../shared/types';
import { SERVER_TYPES } from '../../shared/types';
import { UserError, describeForLog } from './errors';
import { javaArgsFile, jvmGuard } from './jvmGuard';
import { copyDir, isInside, pathExists, readJson, rmrf, safeFolderName, walkFiles, writeFileAtomic, writeJsonAtomic } from './fsSafe';
import { downloadFile } from './download';
import { resolveInstall, assertVersionString, compareVersions, mojangServerArtifact, type ResolvedInstall } from './versions';
import { readZipEntryText } from './zip';
import { JavaManager } from './java';
import { ServerProcess } from './process';
import { applyProperties, creationDefaults, readProperties, secureDefaults } from './properties';
import { ensureFirewallRule, networkCategories, privateAddresses, removeFirewallRule, ruleExists } from './network';
import type { AppSettings, DeployKind, DeploymentRecord, FileEntry, NetworkInfo, NetworkMode, PlayerAction, PlayerLists, PropsForm } from '../../shared/types';
import { DeploymentLog } from './deployments';
import { adoptChanges, contentSnapshot, diffSnapshot, dropRemapped, hashLaunch, launchDeps, legacyLibsHash, isLoopback, listeningPorts, readOps, type OpenPort } from './integrity';
import type { SecurityAlert } from '../../shared/types';
import { hybridOptions as listHybridOptions, resolveHybrid, MOVEMENT_COMBAT_HINTS } from './hybrid';
import type { HybridOption, HybridTestResult } from '../../shared/types';
import { parseDocument } from 'yaml';
import { chooseVersion, contentDir, contentKind, downloadContent, findUpdates, ID_RE, listInstalled, search as modrinthSearch, suspectsFromLogs } from './content';
import type { ScheduleTask } from '../../shared/types';
import type { AntiCheatStatus, CrashSuspect, InstallPlan, InstalledContent, ModrinthHit } from '../../shared/types';
import { applyAntiXray, applyGrimMode, coreProtectArgs, findWorldConfigs, parseGrimAlert, readAntiXray, readGrimMode, GRIM_PUNISHMENTS, type GrimMode } from './anticheat';
import { restorePartialFrom, type BackupPart } from './backups';
import { listDir, readTextFile, writeTextFile, readPlayerLists, PROPS_FIELDS, LOCKED_KEYS, validatePropValue } from './serverFiles';
import { extractZipSafe } from './zip';
import { BackupStore, isExcluded } from './backups';
import { assertWebhookUrl, DiscordNotifier, escapeMd, isWebhookUrl, maskWebhook } from './discord';
import { findFreePort, isJavaPidAlive, isPortFree, RESERVED_RAM_MB, totalRamMb } from './system';
import { validateNote, validatePlayerName, validateServerName } from './validate';
import { applyProtections, readProtections } from './protections';
import { locale, t as tx } from '../../shared/i18n';

export interface ManagerPaths {
  /** Données de l'application (registre des serveurs, Java). */
  dataDir: string;
  serversRoot: string;
  backupsRoot: string;
}

export interface ManagerHooks {
  /** Mise à la corbeille (Electron shell.trashItem) ; en test : suppression. */
  trash: (p: string) => Promise<void>;
  log: (msg: string) => void;
  /** Vrai si un compte playit est lié (sinon un serveur en mode playit ne démarre pas). */
  playitLinked?: () => boolean;
  /** Chiffrement du système (DPAPI, trousseau) pour les secrets de servers.json. Absent ou indisponible : null. */
  seal?: (text: string) => string | null;
  unseal?: (sealed: string) => string | null;
}

/** Préfixe d'un secret chiffré dans servers.json. */
const SEALED = 'enc1:';

const RUNTIME_DIR = '.mcmanager-runtime';

interface FileState {
  target: string | null;
  launch: string | null;
  deps: Record<string, string>;
  content: Record<string, string>;
  ops: string[];
}

const launchFile = (l: LaunchSpec): string => (l.kind === 'jar' ? l.jar : l.argsFile);
export const MIN_RAM_MB = 1024;

export class ServerManager extends EventEmitter {
  private servers = new Map<string, ServerConfig>();
  private procs = new Map<string, ServerProcess>();
  private status = new Map<string, ServerStatus>();
  private orphans = new Map<string, number>();
  private busy = new Set<string>();
  /** Démarrages en préparation (Java, pare-feu, contrôles), avant que le processus n'existe. */
  private launching = new Map<string, { cancelled: boolean }>();
  /** Le serveur a-t-il été démarré en écoutant sur le réseau local ? (server-ip lu une seule fois par Minecraft) */
  private startedOnLan = new Map<string, boolean>();
  private appLogs = new Map<string, LogLine[]>();
  private whitelist = new Map<string, boolean>();
  private crashSuspects = new Map<string, CrashSuspect[]>();
  private alerts = new Map<string, { at: string; player: string; check: string }[]>();
  private extraPorts = new Map<string, OpenPort[]>();
  private lastNotify = new Map<string, number>();
  settings: AppSettings;
  private readonly settingsFile: string;
  readonly java: JavaManager;
  readonly backups: BackupStore;
  readonly deployLog: DeploymentLog;
  private readonly registryFile: string;
  readonly discordOut: DiscordNotifier;

  constructor(
    readonly paths: ManagerPaths,
    private readonly hooks: ManagerHooks,
  ) {
    super();
    this.java = new JavaManager(path.join(paths.dataDir, 'runtimes'), (major) => {
      this.hooks.log(`Java ${major} modifié depuis son installation : réinstallé depuis la source officielle`);
      this.notify(tx('Java réinstallé par sécurité'), tx('Les fichiers de Java {0} avaient été modifiés depuis leur installation. Une copie officielle vérifiée a été réinstallée.', major));
    });
    this.backups = new BackupStore(paths.backupsRoot, path.join(paths.serversRoot, '.travail'));
    this.deployLog = new DeploymentLog(path.join(paths.dataDir, 'deployments'));
    this.registryFile = path.join(paths.dataDir, 'servers.json');
    this.discordOut = new DiscordNotifier((msg) => this.hooks.log(msg));
    this.settingsFile = path.join(paths.dataDir, 'settings.json');
    this.settings = { backupsRoot: paths.backupsRoot, playitEnabled: false, retention: 10, notifications: true };
  }

  // -------------------------------------------------------------------------
  // Registre
  // -------------------------------------------------------------------------
  async load(): Promise<void> {
    const saved = await readJson<Partial<AppSettings>>(this.settingsFile, {});
    if (typeof saved.backupsRoot === 'string' && path.isAbsolute(saved.backupsRoot)) this.settings.backupsRoot = saved.backupsRoot;
    this.settings.playitEnabled = saved.playitEnabled === true;
    if (Number.isInteger(saved.retention) && saved.retention! >= 1 && saved.retention! <= 200) this.settings.retention = saved.retention!;
    this.settings.notifications = saved.notifications !== false;
    // Date du dernier backup complet (affichée dans l'Aperçu).
    this.backups.onCreated = (meta) => {
      const s = this.servers.get(meta.serverId);
      if (s && (meta.scope ?? 'full') === 'full') {
        s.lastBackupAt = meta.createdAt;
        void this.save();
      }
    };
    this.backups.setRoot(this.settings.backupsRoot);
    const list = await readJson<ServerConfig[]>(this.registryFile, []);
    let reseal = false;
    for (const s of list) {
      if (!s || typeof s.id !== 'string' || !SERVER_TYPES.includes(s.type)) continue;
      if (s.discord) reseal = this.unsealDiscord(s) || reseal;
      // Serveurs créés avant l'ajout des modes réseau : on garde « ce PC uniquement ».
      if (!['localhost', 'lan', 'playit', 'p2p'].includes(s.network)) s.network = 'localhost';
      s.firewall ??= null;
      await this.refreshWhitelist(s);
      if (!s.lastBackupAt) {
        // Backups faits avant le suivi de cette date : on la retrouve dans la liste.
        const full = (await this.backups.list(s.id).catch(() => [])).find((b) => (b.scope ?? 'full') === 'full');
        if (full) s.lastBackupAt = full.createdAt;
      }
      this.servers.set(s.id, s);
      this.status.set(s.id, 'stopped');
      const pid = Number((await fsp.readFile(path.join(s.dir, RUNTIME_DIR, 'pid'), 'utf8').catch(() => '')).trim());
      if (pid && (await isJavaPidAlive(pid, s.dir, path.join(this.paths.dataDir, 'runtimes')))) this.orphans.set(s.id, pid);
    }
    await rmrf(path.join(this.paths.serversRoot, '.travail'));
    // Webhook enregistré en clair par une version précédente : réécrit chiffré tout de suite.
    if (reseal) await this.save();
  }

  /** Déchiffre le webhook lu sur le disque. Renvoie true s'il était en clair (à réécrire chiffré). */
  private unsealDiscord(s: ServerConfig): boolean {
    const raw = typeof s.discord?.url === 'string' ? s.discord.url : '';
    if (!raw.startsWith(SEALED)) {
      if (isWebhookUrl(raw)) return true; // onDisk always removes it if encryption fails
      s.discord = undefined;
      return false;
    }
    let url: string | null = null;
    try {
      url = this.hooks.unseal?.(raw.slice(SEALED.length)) ?? null;
    } catch {
      /* chiffré par un autre PC ou un autre compte */
    }
    if (url && isWebhookUrl(url)) s.discord!.url = url;
    else {
      // Illisible ici (configuration copiée d'un autre PC) : à recoller par l'utilisateur.
      s.discord = undefined;
      this.hooks.log(`webhook Discord illisible sur ce PC, retiré du serveur ${s.id}`);
    }
    return false;
  }

  /** Copie à écrire sur le disque : le webhook contient un jeton, il n'y figure que chiffré. */
  private onDisk(s: ServerConfig): ServerConfig {
    if (!s.discord) return s;
    let sealed: string | null = null;
    try {
      sealed = this.hooks.seal?.(s.discord.url) ?? null;
    } catch {
      /* chiffrement indisponible */
    }
    return sealed ? { ...s, discord: { ...s.discord, url: SEALED + sealed } } : { ...s, discord: undefined };
  }

  private async save(): Promise<void> {
    await writeJsonAtomic(this.registryFile, [...this.servers.values()].map((s) => this.onDisk(s)));
  }

  list(): ServerView[] {
    return [...this.servers.values()]
      .sort((a, b) => a.createdAt.localeCompare(b.createdAt))
      .map((s) => this.view(s.id));
  }

  view(id: string): ServerView {
    const s = this.get(id);
    const proc = this.procs.get(id);
    return { ...s, status: this.status.get(id) ?? 'stopped', extraPorts: this.extraPorts.get(id) ?? [], crashSuspects: this.crashSuspects.get(id) ?? [], whitelist: this.whitelist.get(id) ?? true, players: proc ? [...proc.players] : [], orphanPid: this.orphans.get(id) ?? null, networkPending: this.networkPending(id), discord: s.discord ? { ...s.discord, url: maskWebhook(s.discord.url) } : undefined };
  }

  private networkPending(id: string): ServerView['networkPending'] {
    if (!this.isRunning(id)) return null;
    const started = this.startedOnLan.get(id) ?? false;
    const wanted = this.get(id).network === 'lan';
    return started === wanted ? null : started ? 'lan-open' : 'lan-closed';
  }

  get(id: string): ServerConfig {
    const s = this.servers.get(id);
    if (!s) throw new UserError(tx('Serveur introuvable.'), tx('Il a peut-être été supprimé ; actualise la liste.'));
    return s;
  }

  isRunning(id: string): boolean {
    const p = this.procs.get(id);
    return !!p && p.state !== 'exited';
  }

  /** Le serveur accepte des joueurs (« Done » atteint), y compris pendant un backup à chaud. */
  wantsP2P(id: string): boolean {
    return this.get(id).network === 'p2p' && this.procs.get(id)?.state === 'running';
  }

  /** Opérations longues en cours (backup, installation, restauration…). */
  busyCount(): number {
    return this.busy.size;
  }

  runningCount(): number {
    return [...this.procs.values()].filter((p) => p.state !== 'exited').length;
  }

  private setStatus(id: string, st: ServerStatus): void {
    this.status.set(id, st);
    this.emit('changed');
  }

  private progress(serverId: string, step: string, ratio: number | null): void {
    const ev: ProgressEvent = { serverId, step, ratio };
    this.emit('progress', ev);
  }

  /** Message de l'application dans la console d'un serveur. */
  private appLine(id: string, text: string): void {
    const proc = this.procs.get(id);
    if (proc) {
      proc.pushLine(text, 'app');
      return;
    }
    const line: LogLine = { serverId: id, t: Date.now(), text, stream: 'app' };
    const arr = this.appLogs.get(id) ?? [];
    arr.push(line);
    if (arr.length > 500) arr.shift();
    this.appLogs.set(id, arr);
    this.emit('line', line);
  }

  getLogs(id: string): LogLine[] {
    this.get(id);
    const proc = this.procs.get(id);
    return [...(this.appLogs.get(id) ?? []), ...(proc ? proc.getLogs() : [])].sort((a, b) => a.t - b.t);
  }

  /** Une seule opération longue à la fois par serveur. */
  private async exclusive<T>(id: string, fn: () => Promise<T>): Promise<T> {
    if (this.busy.has(id) || this.launching.has(id)) throw new UserError(tx('Une opération est déjà en cours sur ce serveur.'), tx('Attends qu\'elle se termine.'));
    this.busy.add(id);
    try {
      return await fn();
    } finally {
      this.busy.delete(id);
    }
  }

  // -------------------------------------------------------------------------
  // Création
  // -------------------------------------------------------------------------
  ramLimits(): { min: number; max: number } {
    return { min: MIN_RAM_MB, max: Math.max(MIN_RAM_MB, totalRamMb() - RESERVED_RAM_MB) };
  }

  private validateRam(ramMb: number): number {
    const { min, max } = this.ramLimits();
    if (!Number.isInteger(ramMb) || ramMb < min || ramMb > max) {
      throw new UserError(tx('La RAM doit être comprise entre {0} et {1} Go.', min / 1024, Math.floor(max / 1024)), tx('Il faut garder au moins {0} Go pour Windows.', RESERVED_RAM_MB / 1024));
    }
    return ramMb;
  }

  async previewInstall(type: CreateServerInput['type'], mc: string, loader: string | null): Promise<ResolvedInstall> {
    return resolveInstall(type, mc, loader);
  }

  async create(input: CreateServerInput): Promise<ServerView> {
    const name = validateServerName(input.name);
    if (!SERVER_TYPES.includes(input.type)) throw new UserError(tx('Type de serveur inconnu.'), tx('Choisis un type dans la liste.'));
    assertVersionString(input.mcVersion);
    if (input.loaderVersion !== null) assertVersionString(input.loaderVersion);
    const ramMb = this.validateRam(input.ramMb);
    if (!input.acceptEula) throw new UserError(tx('Tu dois accepter l\'EULA de Minecraft pour créer un serveur.'), tx('Lis l\'EULA (lien dans l\'assistant) et coche la case si tu l\'acceptes.'));
    // Webhook Discord facultatif, propre à ce serveur (vérifié AVANT le téléchargement des fichiers).
    const webhook = input.discordWebhook?.trim() ? assertWebhookUrl(input.discordWebhook) : null;
    if (webhook && !this.hooks.seal?.(webhook)) throw new UserError(tx('Stockage sécurisé indisponible : webhook non enregistré.'), '');

    const resolved = await resolveInstall(input.type, input.mcVersion, input.loaderVersion);
    const id = crypto.randomUUID();
    await fsp.mkdir(this.paths.serversRoot, { recursive: true });
    const dir = path.join(this.paths.serversRoot, `${safeFolderName(name)}-${id.slice(0, 8)}`);
    if (!isInside(this.paths.serversRoot, dir)) throw new Error(tx('dossier hors racine'));
    const taken = new Set([...this.servers.values()].map((s) => s.port));
    const port = await findFreePort(taken);

    const cfg: ServerConfig = {
      id,
      name,
      type: input.type,
      mcVersion: resolved.mcVersion,
      loaderVersion: resolved.loaderVersion,
      javaMajor: resolved.javaMajor,
      ramMb,
      port,
      dir,
      eulaAcceptedAt: new Date().toISOString(),
      createdAt: new Date().toISOString(),
      launch: null,
      // Par défaut : Wi-Fi local (IP privée). playit n'est jamais activé par défaut.
      network: 'lan',
      firewall: null,
      ...(webhook ? { discord: { url: webhook, players: true, status: true } } : {}),
    };
    this.servers.set(id, cfg);
    this.status.set(id, 'installing');
    await this.save();
    this.emit('changed');

    try {
      await this.exclusive(id, () => this.install(cfg, resolved));
      this.setStatus(id, 'stopped');
      await this.refreshReferences(cfg);
      this.appLine(id, tx('Installation terminée. Tu peux démarrer le serveur.'));
      await this.creationPoint(cfg).catch((e) => this.hooks.log(`point de sauvegarde de création: ${describeForLog(e)}`));
      return this.view(id);
    } catch (e) {
      this.hooks.log(`installation échouée: ${describeForLog(e)}`);
      this.servers.delete(id);
      this.status.delete(id);
      await rmrf(dir);
      await this.save();
      this.emit('changed');
      throw e;
    }
  }

  private async install(cfg: ServerConfig, r: ResolvedInstall): Promise<void> {
    await fsp.mkdir(cfg.dir, { recursive: true });
    await this.installBinaries(cfg, r);
    await this.firstTimeFiles(cfg);
  }

  /** Java + fichiers du serveur (jar ou installeur officiel). Utilisé à la création et au changement de version. */
  private async installBinaries(cfg: ServerConfig, r: ResolvedInstall): Promise<void> {
    for (const w of r.warnings) this.appLine(cfg.id, tx('Avertissement : {0}', w));
    const javaExe = await this.java.ensure(r.javaMajor, (step, ratio) => this.progress(cfg.id, step, ratio));
    // téléchargements en parallèle (4 à la fois) — chaque fichier reste vérifié avant usage.
    const queue = [...r.artifacts];
    const worker = async () => {
      for (let a = queue.shift(); a; a = queue.shift()) {
        const file = a.file;
        const res = await downloadFile({
          url: a.url,
          dest: path.join(cfg.dir, ...file.split('/')),
          expected: a.expected,
          expectedSize: a.size,
          onProgress: (ratio) => this.progress(cfg.id, tx('Téléchargement de {0}', path.basename(file)), ratio),
        });
        const algo = a.expected?.algo.toUpperCase();
        const how = res.verification === 'strong' ? tx('empreinte {0} vérifiée', algo) : res.verification === 'weak' ? tx('empreinte {0} vérifiée (vérification faible)', algo) : tx('AUCUNE empreinte officielle disponible');
        this.appLine(cfg.id, tx('Téléchargé : {0} — {1} (SHA-256 : {2}).', file, how, res.sha256));
      }
    };
    await Promise.all(Array.from({ length: Math.min(4, r.artifacts.length) }, worker));

    if (r.mode === 'installer') {
      this.progress(cfg.id, tx('Exécution de l\'installeur officiel'), null);
      const installer = r.artifacts[0]!.file;
      await this.prefetchMojangJarForInstaller(cfg, installer);
      // Deux essais : l'installeur télécharge beaucoup de bibliothèques et garde celles déjà reçues.
      let exit = { code: -1 as number | null };
      for (let attempt = 1; attempt <= 2 && exit.code !== 0; attempt++) {
        if (attempt > 1) this.appLine(cfg.id, tx('L\'installeur a échoué (souvent une coupure réseau) : nouvel essai…'));
        const proc = new ServerProcess(cfg.id);
        proc.on('line', (l: LogLine) => this.emit('line', l));
        proc.start(javaExe, ['-jar', installer, '--installServer'], cfg.dir);
        exit = await proc.waitExit();
      }
      if (exit.code !== 0) throw new UserError(tx('L\'installeur officiel a échoué.'), tx('Regarde la console pour le détail ; vérifie ta connexion Internet puis recrée le serveur.'));
      await fsp.rm(path.join(cfg.dir, installer), { force: true });
      cfg.launch = await detectForgeLaunch(cfg);
    } else if (r.fabric) {
      // Fabric : fichier d'arguments écrit par l'app (chemins relatifs au dossier du serveur, sans espace).
      const lines = [...r.fabric.jvmArgs, '-Dfabric.gameJarPath=server.jar', '-cp', r.fabric.classpath.join(path.delimiter), r.fabric.mainClass];
      await writeFileAtomic(path.join(cfg.dir, 'localchunk-fabric-args.txt'), `${lines.join('\n')}\n`);
      await fsp.rm(path.join(cfg.dir, 'fabric-server-launch.jar'), { force: true });
      cfg.launch = { kind: 'argsfile', argsFile: 'localchunk-fabric-args.txt' };
    } else {
      cfg.launch = { kind: 'jar', jar: r.artifacts[0]!.file };
    }
    await this.refreshLaunch(cfg);
  }

  private async firstTimeFiles(cfg: ServerConfig): Promise<void> {
    await writeFileAtomic(path.join(cfg.dir, 'eula.txt'), `# EULA acceptée dans l'application le ${cfg.eulaAcceptedAt}\n# https://aka.ms/MinecraftEULA\neula=true\n`);
    await applyProperties(cfg.dir, { ...creationDefaults(cfg.name), ...secureDefaults(cfg.port, cfg.network) });
    this.whitelist.set(cfg.id, true);
    // Personne n'est opérateur par défaut.
    await writeFileAtomic(path.join(cfg.dir, 'ops.json'), '[]\n');
    if (!(await pathExists(path.join(cfg.dir, 'whitelist.json')))) await writeFileAtomic(path.join(cfg.dir, 'whitelist.json'), '[]\n');
    await this.save();
  }

  /**
   * L'installeur Forge/NeoForge télécharge le serveur Mojang avec un délai très court, qui échoue
   * sur une connexion lente. On le télécharge nous-mêmes (SHA-1 Mojang vérifié, nouvelles tentatives)
   * à l'endroit exact indiqué par le profil d'installation officiel : l'installeur le réutilise.
   */
  private async prefetchMojangJarForInstaller(cfg: ServerConfig, installer: string): Promise<void> {
    let profile: { serverJarPath?: unknown } | null = null;
    try {
      const text = await readZipEntryText(path.join(cfg.dir, installer), 'install_profile.json');
      profile = text ? (JSON.parse(text) as { serverJarPath?: unknown }) : null;
    } catch {
      return; // l'installeur fera le téléchargement lui-même
    }
    if (typeof profile?.serverJarPath !== 'string') return;
    const rel = profile.serverJarPath.replace('{LIBRARY_DIR}', 'libraries').replaceAll('{MINECRAFT_VERSION}', cfg.mcVersion);
    if (!/^libraries\/[A-Za-z0-9_.\-/]+\.jar$/.test(rel) || rel.includes('..')) return;
    const dest = path.join(cfg.dir, ...rel.split('/'));
    if (!isInside(cfg.dir, dest)) return;
    const art = await mojangServerArtifact(cfg.mcVersion, 'server.jar');
    await downloadFile({ url: art.url, dest, expected: art.expected, expectedSize: art.size, onProgress: (ratio) => this.progress(cfg.id, tx('Téléchargement du serveur Mojang'), ratio) });
  }

  // -------------------------------------------------------------------------
  // Démarrage / arrêt
  // -------------------------------------------------------------------------
  async start(id: string, force = false): Promise<StartResult> {
    this.get(id);
    if (this.isRunning(id) || this.launching.has(id)) return { ok: true }; // double clic : un seul lancement
    const launching = { cancelled: false };
    this.launching.set(id, launching);
    try {
      return await this.launch(id, force, launching);
    } finally {
      this.launching.delete(id);
    }
  }

  private async launch(id: string, force: boolean, launching: { cancelled: boolean }): Promise<StartResult> {
    const cfg = this.get(id);
    if (this.busy.has(id)) throw new UserError(tx('Une opération est en cours sur ce serveur.'), tx('Attends qu\'elle se termine.'));
    if (!cfg.eulaAcceptedAt) throw new UserError(tx('L\'EULA n\'a pas été acceptée.'), tx('Accepte l\'EULA dans les réglages du serveur.'));
    if (!cfg.launch) throw new UserError(tx('Ce serveur n\'est pas complètement installé.'), tx('Supprime-le et recrée-le.'));
    const orphan = this.orphans.get(id);
    if (orphan) {
      if (await isJavaPidAlive(orphan, cfg.dir, path.join(this.paths.dataDir, 'runtimes'))) {
        throw new UserError(tx('Ce serveur tourne encore en arrière-plan (lancé avant un plantage de l\'application).'), tx('Utilise « Forcer l\'arrêt » sur ce serveur, ou redémarre ton PC.'));
      }
      this.orphans.delete(id);
    }

    const running = [...this.procs.entries()].filter(([, p]) => p.state !== 'exited').map(([sid]) => this.get(sid).ramMb);
    const used = running.reduce((a, b) => a + b, 0);
    const budget = totalRamMb() - RESERVED_RAM_MB;
    if (!force && used + cfg.ramMb > budget) {
      return {
        ok: false,
        confirm: tx('Avec ce serveur, {0} Go de RAM seraient réservés aux serveurs, alors qu\'il faut garder {1} Go pour Windows (maximum conseillé : {2} Go). Ton PC risque de ralentir fortement. Démarrer quand même ?', ((used + cfg.ramMb) / 1024).toFixed(1), RESERVED_RAM_MB / 1024, (budget / 1024).toFixed(1)),
      };
    }
    if (!(await isPortFree(cfg.port))) {
      throw new UserError(tx('Le port {0} est déjà utilisé par un autre programme.', cfg.port), tx('Ferme le programme qui l\'utilise, ou change le port du serveur dans ses réglages.'));
    }

    // Réglages de sécurité imposés à chaque démarrage, même si quelqu'un a modifié le fichier.
    if (cfg.network === 'playit') {
      if (!this.settings.playitEnabled) throw new UserError(tx('playit.gg est désactivé dans les Paramètres.'), tx('Active playit dans les Paramètres, ou choisis un autre mode de connexion pour ce serveur.'));
      if (!this.hooks.playitLinked?.()) throw new UserError(tx('Aucun compte playit n\'est lié.'), tx('Lie ton compte dans Paramètres › playit.gg, ou choisis un autre mode de connexion.'));
      // Ouvert sur Internet : whitelist obligatoire (règle de sécurité).
      await this.refreshWhitelist(cfg);
      if (this.whitelist.get(id) === false) throw new UserError(tx('La whitelist est désactivée : le tunnel playit ne sera pas ouvert.'), tx('Réactive la whitelist dans l\'onglet Aperçu avant de démarrer en mode playit.'));
    }
    const defaults = secureDefaults(cfg.port, cfg.network);
    if (process.platform === 'linux' && cfg.network === 'lan') {
      const address = privateAddresses()[0];
      if (!address) throw new UserError(tx('Aucune adresse IPv4 privée disponible pour le réseau local.'), '');
      defaults['server-ip'] = address;
      // Linux has no automatic firewall: require Minecraft account whitelist too.
      await this.refreshWhitelist(cfg);
      if (!this.whitelist.get(id)) throw new UserError(tx('La liste blanche doit être activée pour le réseau local sous Linux.'), '');
    }
    this.startedOnLan.set(id, defaults['server-ip'] !== '127.0.0.1');
    await applyProperties(cfg.dir, defaults);
    if (cfg.hybrid?.kind === 'youer') await hardenYouer(cfg.dir);

    this.setStatus(id, 'starting');
    let javaExe: string;
    try {
      javaExe = await this.java.ensure(cfg.javaMajor, (step, r) => this.progress(id, step, r));
      // Pare-feu seulement pour le Wi-Fi local : playit et P2P arrivent par 127.0.0.1.
      if (cfg.network === 'lan') await this.ensureFirewall(cfg, javaExe);
    } catch (e) {
      this.setStatus(id, 'stopped');
      throw e;
    }
    let launch: LaunchSpec;
    let guard: string[];
    try {
      launch = await validateLaunch(cfg);
      guard = await jvmGuard(cfg.type, cfg.mcVersion, path.join(this.paths.dataDir, 'protection'));
      await this.integrityChecks(cfg, launch);
      if (contentKind(cfg.type) === 'plugin' || cfg.hybrid) await dropRemapped(cfg.dir);
    } catch (e) {
      this.setStatus(id, 'stopped');
      throw e;
    }
    if (launching.cancelled) {
      this.setStatus(id, 'stopped'); // « Arrêter » pendant la préparation
      return { ok: true };
    }
    const xms = Math.min(1024, cfg.ramMb);
    const args = [
      `-Xms${xms}M`,
      `-Xmx${cfg.ramMb}M`,
      '-XX:+UseG1GC',
      '-XX:+ParallelRefProcEnabled',
      '-XX:MaxGCPauseMillis=200',
      '-Dfile.encoding=UTF-8',
      '-Dstdout.encoding=UTF-8',
      '-Dstderr.encoding=UTF-8',
      // Java 25 lit la console dans l'encodage de Windows : sans ceci, « é » arrive illisible chez les joueurs.
      '-Dstdin.encoding=UTF-8',
      ...guard,
      ...(launch.kind === 'jar' ? ['-jar', launch.jar] : javaArgsFile(launch.argsFile, cfg.javaMajor, cfg.dir)),
      'nogui',
    ];

    const proc = new ServerProcess(id);
    this.procs.set(id, proc);
    this.appLogs.delete(id);
    proc.on('line', (l: LogLine) => this.emit('line', l));
    this.crashSuspects.delete(id);
    const pendingDeploy = (await this.deployLog.list(id)).find((d) => d.startCheck === 'pending');
    let reachedReady = false;
    const enabledNow = new Set<string>();
    proc.on('line', (l: LogLine) => {
      // Paper : « [X] Enabling X v1 » ; Youer (journal traduit) : « [X]: Activation de X v1 ».
      const en = /\[([A-Za-z0-9_.-]{2,40})\]:? (?:Enabling|Activation de) \1 v/.exec(l.text);
      if (en) enabledNow.add(en[1]!);
      const alert = parseGrimAlert(l.text);
      if (alert) void this.recordAlert(id, alert);
    });
    proc.on('line', (l: LogLine) => {
      if (proc.state !== 'starting') return;
      const step = startupStep(l.text);
      if (step) this.progress(id, step.step, step.ratio);
    });
    let watch: NodeJS.Timeout | null = null;
    proc.on('ready', () => {
      reachedReady = true;
      cfg.lastReadyAt = new Date().toISOString();
      cfg.lastPlugins = [...enabledNow];
      // Joueurs ajoutés à la whitelist pendant que le serveur était éteint.
      for (const p of cfg.pendingWhitelist ?? []) {
        try {
          proc.send(`whitelist add ${p}`);
        } catch {
          /* arrêté entre-temps */
        }
      }
      if (cfg.pendingWhitelist?.length) proc.pushLine(tx('Ajoutés à la whitelist : {0}.', cfg.pendingWhitelist.join(', ')), 'app');
      cfg.pendingWhitelist = [];
      void this.save();
      this.setStatus(id, 'running');
      // Surveillance pendant que le serveur tourne : nouveaux opérateurs, ports ouverts en plus.
      const scan = async () => {
        if (proc.state !== 'running') return;
        await this.checkOps(cfg);
        const ports = proc.pid ? (await listeningPorts(proc.pid)).filter((p) => !(p.proto === 'TCP' && p.port === cfg.port)) : [];
        const before = JSON.stringify(this.extraPorts.get(id) ?? []);
        this.extraPorts.set(id, ports);
        if (JSON.stringify(ports) !== before) {
          const exposed = ports.filter((p) => !isLoopback(p.address));
          if (exposed.length) proc.pushLine(tx('Ce serveur ouvre aussi : {0} (un plugin ou un mod, par exemple une carte web ou un chat vocal).', exposed.map((p) => `${p.proto} ${p.port}`).join(', ')), 'app');
          this.emit('changed');
        }
      };
      setTimeout(() => void scan(), 20_000);
      watch = setInterval(() => void scan(), 60_000);
      if (pendingDeploy) void this.deployLog.update(id, pendingDeploy.id, { startCheck: 'ok' });
    });
    proc.on('exit', (exit) => {
      if (!exit.requested && contentKind(cfg.type)) {
        // Plantage : on cherche dans les logs le mod ou plugin probablement en cause.
        void listInstalledLocal(cfg).then((items) => {
          const sus = suspectsFromLogs(proc.getLogs().map((l) => l.text), items);
          if (sus.length) {
            this.crashSuspects.set(id, sus);
            proc.pushLine(tx('Cause probable du plantage : {0}. Tu peux le désactiver depuis l\'onglet {1}.', sus.map((x) => x.label).join(', '), contentKind(cfg.type) === 'plugin' ? tx('Plugins') : tx('Mods')), 'app');
            this.emit('changed');
          }
        });
      }
      if (!reachedReady && !exit.requested && pendingDeploy) {
        void this.deployLog.update(id, pendingDeploy.id, { startCheck: 'failed' });
        proc.pushLine(tx('Le serveur ne démarre plus depuis le déploiement « {0} ». Tu peux revenir à l\'état d\'avant en un clic (onglet Monde › Déploiements).', pendingDeploy.summary), 'app');
      }
    });
    proc.on('players', (ev?: { kind: 'join' | 'leave'; name: string }) => {
      this.emit('changed');
      if (ev && cfg.discord?.players) {
        const n = proc.players.size;
        const msg = ev.kind === 'join' ? tx('🟢 **{0}** a rejoint le serveur · {1} connecté(s)', escapeMd(ev.name), n) : tx('🔴 **{0}** a quitté le serveur · {1} connecté(s)', escapeMd(ev.name), n);
        this.discordOut.post(cfg.discord.url, { description: msg, color: ev.kind === 'join' ? 0x5bb450 : 0x9c5a54 }, cfg.name);
      }
    });
    proc.on('ready', () => {
      if (cfg.discord?.status) this.discordOut.post(cfg.discord.url, { description: tx('✅ **{0}** est en ligne', escapeMd(cfg.name)), color: 0x6fb3a0 }, `${cfg.type} ${cfg.mcVersion}`);
    });
    proc.on('exit', (exit: { requested: boolean }) => {
      if (!cfg.discord?.status) return;
      const msg = exit.requested ? tx('⏹️ **{0}** est arrêté', escapeMd(cfg.name)) : tx('⚠️ **{0}** s\'est arrêté de façon inattendue', escapeMd(cfg.name));
      this.discordOut.post(cfg.discord.url, { description: msg, color: exit.requested ? 0x7a7f8a : 0xc9a13b }, `${cfg.type} ${cfg.mcVersion}`);
    });
    proc.on('exit', (exit) => {
      if (watch) clearInterval(watch);
      this.extraPorts.delete(id);
      if (!exit.requested) this.notify(tx('{0} s\'est arrêté de façon inattendue', cfg.name), tx('Ouvre l\'application pour voir la cause probable dans la console.'), id);
    });
    proc.on('exit', (exit) => {
      void fsp.rm(path.join(cfg.dir, RUNTIME_DIR, 'pid'), { force: true });
      const crashed = !exit.requested;
      if (crashed) proc.pushLine(tx('Le serveur s\'est arrêté de façon inattendue (code {0}). Regarde les dernières lignes ci-dessus pour comprendre pourquoi.', exit.code), 'app');
      else proc.pushLine(tx('Serveur arrêté.'), 'app');
      this.setStatus(id, crashed ? 'crashed' : 'stopped');
      this.emit('running-count', this.runningCount());
    });
    proc.pushLine(tx('Démarrage avec Java {0}, {1} Go de RAM, port {2} ({3}).', cfg.javaMajor, cfg.ramMb / 1024, cfg.port, cfg.network === 'localhost' ? tx('accessible uniquement depuis ce PC') : cfg.network === 'lan' ? tx('accessible depuis ton Wi-Fi') : cfg.network === 'p2p' ? tx('LocalChunk P2P (code)') : 'playit.gg'), 'app');
    proc.start(javaExe, args, cfg.dir);
    if (proc.pid) {
      await fsp.mkdir(path.join(cfg.dir, RUNTIME_DIR), { recursive: true });
      await writeFileAtomic(path.join(cfg.dir, RUNTIME_DIR, 'pid'), String(proc.pid));
    }
    this.emit('running-count', this.runningCount());
    return { ok: true };
  }

  async stop(id: string): Promise<void> {
    this.get(id);
    const launching = this.launching.get(id);
    if (launching) {
      launching.cancelled = true;
      this.setStatus(id, 'stopping');
    }
    const proc = this.procs.get(id);
    if (!proc || proc.state === 'exited') return;
    this.setStatus(id, 'stopping');
    await proc.stop();
  }

  async restart(id: string): Promise<StartResult> {
    await this.stop(id);
    return this.start(id, true);
  }

  /** Arrêt propre de tous les serveurs (fermeture de l'app, arrêt de Windows). */
  async stopAll(): Promise<void> {
    await Promise.all([...this.procs.keys()].map((id) => this.stop(id).catch((e) => this.hooks.log(`stopAll ${id}: ${describeForLog(e)}`))));
  }

  /** Arrêt forcé d'un serveur orphelin (lancé avant un plantage de l'app). */
  async killOrphan(id: string): Promise<void> {
    const pid = this.orphans.get(id);
    if (!pid) return;
    if (await isJavaPidAlive(pid, this.get(id).dir, path.join(this.paths.dataDir, 'runtimes'))) {
      try {
        process.kill(pid);
      } catch {
        throw new UserError(tx('Impossible d\'arrêter ce processus.'), tx('Redémarre ton PC pour l\'arrêter.'));
      }
    }
    this.orphans.delete(id);
    await fsp.rm(path.join(this.get(id).dir, RUNTIME_DIR, 'pid'), { force: true });
    this.emit('changed');
  }

  sendCommand(id: string, command: string): void {
    const proc = this.procs.get(id);
    if (!proc || proc.state === 'exited') throw new UserError(tx('Le serveur est éteint.'), tx('Démarre le serveur pour envoyer des commandes.'));
    // Derrière playit, tous les joueurs arrivent avec la même adresse IP (celle de l'agent) :
    // un ban-ip bannirait tout le monde, y compris toi.
    const net0 = this.get(id).network;
    if ((net0 === 'playit' || net0 === 'p2p') && /^\/?(minecraft:)?ban-ip\b/i.test(command.trim())) {
      throw new UserError(tx('ban-ip est bloqué en mode playit/P2P : tous les joueurs passent par la même adresse IP, tu bannirais tout le monde.'), tx('Utilise « ban Pseudo » (bannissement du compte), qui fonctionne normalement.'));
    }
    proc.send(command);
    this.trackOpCommand(this.get(id), command);
  }

  // -------------------------------------------------------------------------
  // Gestion
  // -------------------------------------------------------------------------
  async rename(id: string, name: string): Promise<void> {
    const cfg = this.get(id);
    cfg.name = validateServerName(name);
    await this.save();
    this.emit('changed');
  }

  async setRam(id: string, ramMb: number): Promise<void> {
    const cfg = this.get(id);
    cfg.ramMb = this.validateRam(ramMb);
    await this.save();
    this.emit('changed');
  }

  async duplicate(id: string, name: string): Promise<ServerView> {
    const src = this.get(id);
    const newName = validateServerName(name);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de le dupliquer.'), tx('Une copie faite pendant qu\'il tourne pourrait être incohérente.'));
    return this.exclusive(id, async () => {
      const newId = crypto.randomUUID();
      const dir = path.join(this.paths.serversRoot, `${safeFolderName(newName)}-${newId.slice(0, 8)}`);
      const taken = new Set([...this.servers.values()].map((s) => s.port));
      const port = await findFreePort(taken);
      this.progress(id, tx('Copie du serveur'), null);
      try {
        await copyDir(src.dir, dir, isExcluded);
        await applyProperties(dir, secureDefaults(port, src.network));
      } catch (e) {
        await rmrf(dir);
        throw e;
      }
      const cfg: ServerConfig = { ...structuredClone(src), id: newId, name: newName, dir, port, firewall: null, createdAt: new Date().toISOString(), lastBackupAt: undefined };
      this.whitelist.set(newId, this.whitelist.get(id) ?? true);
      this.servers.set(newId, cfg);
      this.status.set(newId, 'stopped');
      await this.save();
      this.emit('changed');
      return this.view(newId);
    });
  }

  /** Suppression : backup obligatoire avant, puis dossier envoyé à la corbeille. Les backups sont conservés. */
  async remove(id: string): Promise<BackupMeta> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de le supprimer.'), tx('Clique sur Arrêter, puis recommence.'));
    return this.exclusive(id, async () => {
      this.setStatus(id, 'backing-up');
      let meta: BackupMeta;
      try {
        meta = await this.backups.create(cfg, { kind: 'before-delete', label: tx('Avant suppression'), proc: null, onProgress: (s, r) => this.progress(id, s, r) });
      } catch (e) {
        this.setStatus(id, 'stopped');
        throw new UserError(tx('Suppression annulée : le backup de sécurité a échoué ({0}).', (e as Error).message), tx('Règle le problème de backup (disque, place libre) puis réessaie. Rien n\'a été supprimé.'));
      }
      meta.pinned = true; // le dernier état d'un serveur supprimé n'est jamais supprimé automatiquement
      await this.backups.update(meta);
      try {
        await this.hooks.trash(cfg.dir);
      } catch (e) {
        this.hooks.log(`corbeille impossible : ${describeForLog(e)}`);
        this.setStatus(id, 'stopped');
        throw new UserError(tx('Le dossier du serveur n\'a pas pu être mis à la corbeille : le serveur est conservé.'), tx('Ferme les programmes qui utilisent les fichiers du serveur, puis réessaie.'));
      }
      if (cfg.firewall) {
        // Retire la règle de pare-feu du serveur (nouvelle fenêtre Windows) ; sans gravité si refusé.
        await removeFirewallRule(id).catch((e) => this.hooks.log(`règle pare-feu non supprimée: ${describeForLog(e)}`));
      }
      this.servers.delete(id);
      this.status.delete(id);
      this.procs.delete(id);
      await this.save();
      this.emit('changed');
      return meta;
    });
  }

  // -------------------------------------------------------------------------
  // Réseau, whitelist, paramètres
  // -------------------------------------------------------------------------
  private async refreshWhitelist(cfg: ServerConfig): Promise<void> {
    const p = await readProperties(cfg.dir);
    this.whitelist.set(cfg.id, p.get('white-list')?.toLowerCase() === 'true' && p.get('enforce-whitelist')?.toLowerCase() === 'true');
  }

  private async ensureFirewall(cfg: ServerConfig, javaExe: string): Promise<void> {
    const ok = cfg.firewall && cfg.firewall.scopeVersion === 2 && cfg.firewall.port === cfg.port && cfg.firewall.javaExe === javaExe && (await ruleExists(cfg.id));
    if (ok) return;
    this.progress(cfg.id, tx('Autorisation du pare-feu Windows : accepte la fenêtre « administrateur » qui s\'ouvre'), null);
    this.appLine(cfg.id, tx('Création d\'une règle de pare-feu : Java, port TCP {0}, réseaux privés uniquement. Windows va demander ton accord.', cfg.port));
    await fsp.mkdir(path.join(this.paths.dataDir, 'logs'), { recursive: true });
    await ensureFirewallRule(cfg.id, cfg.port, javaExe, path.join(this.paths.dataDir, 'runtimes'), path.join(this.paths.dataDir, 'logs', 'pare-feu.log'));
    cfg.firewall = { port: cfg.port, javaExe, scopeVersion: 2 };
    await this.save();
  }

  async networkInfo(): Promise<NetworkInfo> {
    return { privateIps: privateAddresses(), categories: await networkCategories() };
  }

  async setNetwork(id: string, mode: NetworkMode): Promise<void> {
    const cfg = this.get(id);
    if (!['localhost', 'lan', 'playit', 'p2p'].includes(mode)) throw new UserError(tx('Mode de connexion inconnu.'), tx('Choisis un mode dans la liste.'));
    if (mode === 'playit') {
      if (!this.settings.playitEnabled) throw new UserError(tx('playit.gg est désactivé.'), tx('Active-le d\'abord dans les Paramètres.'));
      if (this.whitelist.get(id) === false) throw new UserError(tx('La whitelist est désactivée.'), tx('Réactive-la avant de passer en mode playit : un serveur ouvert sur Internet doit avoir une whitelist.'));
    }
    cfg.network = mode;
    await this.save();
    this.emit('changed');
  }

  async setWhitelist(id: string, enabled: boolean): Promise<void> {
    const cfg = this.get(id);
    if (!enabled && cfg.network === 'playit') {
      throw new UserError(tx('La whitelist ne peut pas être coupée quand le serveur est ouvert sur Internet (playit).'), tx('Repasse le serveur en mode local pour la couper.'));
    }
    if (!enabled && this.networkPending(id) === 'lan-open') {
      throw new UserError(tx('Ce serveur est encore accessible depuis ton réseau local.'), tx('Redémarre le serveur pour appliquer les changements.'));
    }
    await applyProperties(cfg.dir, { 'white-list': String(enabled), 'enforce-whitelist': String(enabled) });
    const proc = this.procs.get(id);
    if (proc && proc.state !== 'exited') proc.send(enabled ? 'whitelist on' : 'whitelist off');
    this.whitelist.set(id, enabled);
    this.appLine(id, enabled ? tx('Whitelist activée : seuls les joueurs ajoutés peuvent entrer.') : tx('Whitelist désactivée : tout joueur qui connaît l\'adresse peut entrer.'));
    this.emit('changed');
  }

  /** Ports des serveurs réglés en mode playit (seuls ports autorisés dans un tunnel). */
  playitPorts(): Set<number> {
    return new Set([...this.servers.values()].filter((s) => s.network === 'playit').map((s) => s.port));
  }

  /** Vrai si un serveur en mode playit est allumé (l'agent doit alors tourner). */
  playitWanted(): boolean {
    return [...this.servers.values()].some((s) => s.network === 'playit' && this.isRunning(s.id));
  }

  /** PID Java de chaque serveur allumé (pour les mesures CPU / RAM). */
  runningPids(): Map<string, number> {
    const m = new Map<string, number>();
    for (const [id, p] of this.procs) if (p.state !== 'exited' && p.pid) m.set(id, p.pid);
    return m;
  }

  private async saveSettings(): Promise<void> {
    await writeJsonAtomic(this.settingsFile, this.settings);
  }

  async setBackupsRoot(dir: string): Promise<void> {
    if (!path.isAbsolute(dir)) throw new UserError(tx('Dossier invalide.'), tx('Choisis un dossier avec le bouton.'));
    if (isInside(this.paths.serversRoot, dir)) throw new UserError(tx('Le dossier de backup ne peut pas être dans le dossier des serveurs.'), tx('Choisis un autre dossier (idéalement un disque externe).'));
    await fsp.mkdir(dir, { recursive: true }).catch(() => {
      throw new UserError(tx('Impossible d\'utiliser ce dossier.'), tx('Vérifie que le disque est branché et que tu peux y écrire.'));
    });
    this.settings.backupsRoot = dir;
    this.backups.setRoot(dir);
    await this.saveSettings();
  }

  async setPlayitEnabled(enabled: boolean): Promise<void> {
    if (enabled && process.platform !== 'win32') throw new UserError(tx('playit.gg n\'est intégré que dans la version Windows.'), tx('Utilise le mode LocalChunk P2P : il fonctionne aussi sous Linux.'));
    if (!enabled && [...this.servers.values()].some((s) => s.network === 'playit' && this.isRunning(s.id))) {
      throw new UserError(tx('Un serveur utilise playit en ce moment.'), tx('Arrête-le ou change son mode de connexion avant de désactiver playit.'));
    }
    this.settings.playitEnabled = enabled;
    await this.saveSettings();
    this.emit('changed');
  }

  // -------------------------------------------------------------------------
  // Joueurs
  // -------------------------------------------------------------------------
  async playerLists(id: string): Promise<PlayerLists> {
    const cfg = this.get(id);
    const proc = this.procs.get(id);
    return { online: proc && proc.state !== 'exited' ? [...proc.players] : [], ...(await readPlayerLists(cfg.dir)) };
  }

  /**
   * Serveur allumé : commandes officielles (le serveur retrouve lui-même l'identifiant du compte).
   * Serveur éteint : seuls les retraits sont possibles (modification directe des fichiers JSON).
   */
  async playerAction(id: string, action: PlayerAction, name: string, reason: string): Promise<void> {
    const cfg = this.get(id);
    const player = validatePlayerName(name);
    const why = validateNote(reason).slice(0, 100).trim();
    if (action === 'whitelist-remove' && cfg.pendingWhitelist?.some((p) => p.toLowerCase() === player.toLowerCase())) {
      cfg.pendingWhitelist = cfg.pendingWhitelist.filter((p) => p.toLowerCase() !== player.toLowerCase());
      await this.save();
      this.emit('changed');
    }
    const proc = this.procs.get(id);
    const running = !!proc && proc.state === 'running';
    if (running) {
      const cmd = {
        'whitelist-add': `whitelist add ${player}`,
        'whitelist-remove': `whitelist remove ${player}`,
        op: `op ${player}`,
        deop: `deop ${player}`,
        kick: why ? `kick ${player} ${why}` : `kick ${player}`,
        ban: why ? `ban ${player} ${why}` : `ban ${player}`,
        pardon: `pardon ${player}`,
      }[action];
      proc!.send(cmd);
      this.trackOpCommand(cfg, cmd);
      await new Promise((r) => setTimeout(r, 1200)); // laisse le serveur écrire ses fichiers
      return;
    }
    if (action === 'whitelist-add') {
      // Serveur éteint : ajout mémorisé, appliqué automatiquement au prochain démarrage.
      const pend = new Set([...(cfg.pendingWhitelist ?? [])]);
      pend.add(player);
      cfg.pendingWhitelist = [...pend].slice(0, 200);
      await this.save();
      this.appLine(id, tx('{0} sera ajouté à la whitelist au prochain démarrage.', player));
      this.emit('changed');
      return;
    }
    const file = { 'whitelist-remove': 'whitelist.json', deop: 'ops.json', pardon: 'banned-players.json' }[action as 'whitelist-remove' | 'deop' | 'pardon'];
    if (!file) throw new UserError(tx('Le serveur doit être allumé pour cette action.'), tx('Démarre le serveur : il retrouvera lui-même le compte Minecraft du joueur.'));
    const p = path.join(cfg.dir, file);
    const list = await readJson<unknown[]>(p, []);
    const kept = Array.isArray(list) ? list.filter((e) => String((e as { name?: unknown })?.name ?? '').toLowerCase() !== player.toLowerCase()) : [];
    await writeJsonAtomic(p, kept);
    this.appLine(id, tx('{0} retiré de {1}.', player, file));
  }

  // -------------------------------------------------------------------------
  // Fichiers et réglages
  // -------------------------------------------------------------------------
  listFiles(id: string, rel: string): Promise<FileEntry[]> {
    return listDir(this.get(id).dir, rel);
  }

  readFile(id: string, rel: string): Promise<string> {
    return readTextFile(this.get(id).dir, rel);
  }

  async writeFile(id: string, rel: string, content: string): Promise<void> {
    const cfg = this.get(id);
    await this.deploy(id, 'config', tx('Modification de {0}', rel.slice(0, 120)), 'configs', async () => {
      await writeTextFile(cfg.dir, rel, content);
      return [tx('{0} modifié', rel.slice(0, 200))];
    }, { allowRunning: true });
    this.appLine(id, tx('Fichier modifié depuis l\'application : {0}', rel.slice(0, 200)));
    if (/(^|\/)server\.properties$/.test(rel.replace(/\\/g, '/'))) await this.refreshWhitelist(cfg);
  }

  async propsForm(id: string): Promise<PropsForm> {
    const cfg = this.get(id);
    const p = await readProperties(cfg.dir);
    const values: Record<string, string> = {};
    // Seuls les réglages présents dans le fichier de CETTE version de Minecraft sont proposés.
    const fields = PROPS_FIELDS.filter((f) => p.get(f.key) !== undefined).map((f) => ({ ...f, label: tx(f.label), help: f.help === undefined ? undefined : tx(f.help), labels: f.labels?.map((l) => tx(l)) }));
    for (const f of fields) values[f.key] = p.get(f.key)!;
    const locked: Record<string, string> = {};
    for (const k of LOCKED_KEYS) locked[k] = p.get(k) ?? '';
    return { fields, values, locked, hasIcon: await pathExists(path.join(cfg.dir, 'server-icon.png')) };
  }

  async setProps(id: string, values: Record<string, string>): Promise<void> {
    const cfg = this.get(id);
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(values)) {
      const field = PROPS_FIELDS.find((f) => f.key === k);
      if (field && (await readProperties(cfg.dir)).get(k) === undefined) throw new UserError(tx('Le réglage « {0} » n\'existe pas dans cette version de Minecraft.', tx(field.label)), tx('Démarre le serveur une première fois pour générer tous ses réglages.'));
      if (!field) throw new UserError(tx('Le réglage « {0} » ne peut pas être modifié ici.', k), tx('Les réglages de sécurité sont imposés par l\'application.'));
      out[k] = validatePropValue(field, v);
    }
    const before = await readProperties(cfg.dir);
    const changes = Object.entries(out).map(([k, v]) => `${k} : ${before.get(k) || tx('(vide)')} → ${v || tx('(vide)')}`);
    await this.deploy(id, 'config', tx('Réglages du serveur'), 'configs', async () => {
      await applyProperties(cfg.dir, out);
      return changes;
    }, { allowRunning: true });
    this.appLine(id, this.isRunning(id) ? tx('Réglages enregistrés : ils s\'appliquent au prochain redémarrage.') : tx('Réglages enregistrés.'));
  }

  async setPort(id: string, port: number): Promise<void> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de changer son port.'), tx('Clique sur Arrêter, puis recommence.'));
    if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new UserError(tx('Le port doit être un nombre entre 1024 et 65535.'), tx('La valeur habituelle de Minecraft est 25565.'));
    if ([...this.servers.values()].some((s) => s.id !== id && s.port === port)) throw new UserError(tx('Le port {0} est déjà attribué à un autre de tes serveurs.', port), tx('Choisis un autre port.'));
    if (!(await isPortFree(port))) throw new UserError(tx('Le port {0} est déjà utilisé par un autre programme.', port), tx('Choisis un autre port.'));
    cfg.port = port;
    await applyProperties(cfg.dir, secureDefaults(port, cfg.network));
    await this.save();
    this.emit('changed');
  }

  async setIcon(id: string, png: Buffer): Promise<void> {
    const cfg = this.get(id);
    if (png.length > 512 * 1024 || !png.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))) throw new UserError(tx('Image invalide.'), tx('Choisis une image PNG ou JPEG.'));
    await writeFileAtomic(path.join(cfg.dir, 'server-icon.png'), png);
    this.appLine(id, tx('Icône du serveur modifiée (visible après redémarrage).'));
  }

  async setRetention(n: number): Promise<void> {
    if (!Number.isInteger(n) || n < 1 || n > 200) throw new UserError(tx('La rétention doit être comprise entre 1 et 200 backups.'), tx('Choisis une valeur dans cet intervalle.'));
    this.settings.retention = n;
    await this.saveSettings();
  }

  /** Supprime les backups non épinglés les plus anciens au-delà de la rétention réglée. */
  private async applyRetention(id: string): Promise<void> {
    // Comptée séparément pour les backups complets et les backups de configuration
    // (de nombreux petits backups de config ne doivent pas chasser les backups de monde).
    const all = (await this.backups.list(id)).filter((b) => !b.pinned);
    for (const scope of ['full', 'configs'] as const) {
      const list = all.filter((b) => (b.scope ?? 'full') === scope);
      for (const b of list.slice(this.settings.retention)) {
        await this.backups.remove(b).catch((e) => this.hooks.log(`rétention: ${describeForLog(e)}`));
      }
    }
  }

  // -------------------------------------------------------------------------
  // Anti-cheat (Paper / Purpur)
  // -------------------------------------------------------------------------
  private async recordAlert(id: string, a: { player: string; check: string }): Promise<void> {
    // Journal des sessions précédentes relu d'abord : sinon la première alerte l'effacerait.
    const list = [...(await this.loadAlerts(id).catch(() => []))];
    list.unshift({ at: new Date().toISOString(), ...a });
    this.alerts.set(id, list.slice(0, 1000));
    void writeJsonAtomic(path.join(this.paths.dataDir, 'anticheat', `${id}.json`), this.alerts.get(id)).catch(() => undefined);
    this.emit('alert', { serverId: id, ...a });
    this.notify(tx('Alerte anti-cheat'), `${this.servers.get(id)?.name ?? ''} : ${a.player} — ${a.check}`, id);
  }

  private async loadAlerts(id: string): Promise<{ at: string; player: string; check: string }[]> {
    if (!this.alerts.has(id)) {
      const l = await readJson<{ at: string; player: string; check: string }[]>(path.join(this.paths.dataDir, 'anticheat', `${id}.json`), []);
      if (!this.alerts.has(id)) this.alerts.set(id, Array.isArray(l) ? l.slice(0, 1000) : []);
    }
    return this.alerts.get(id)!;
  }

  async clearAlerts(id: string): Promise<void> {
    this.get(id);
    this.alerts.set(id, []);
    await writeJsonAtomic(path.join(this.paths.dataDir, 'anticheat', `${id}.json`), []);
  }

  private levelName = async (cfg: ServerConfig) => ((await readProperties(cfg.dir)).get('level-name') || 'world').replace(/[^A-Za-z0-9_\- ]/g, '') || 'world';

  async antiCheatStatus(id: string): Promise<AntiCheatStatus> {
    const cfg = this.get(id);
    const running = this.isRunning(id);
    const alerts = await this.loadAlerts(id);
    const empty: AntiCheatStatus = {
      supported: false,
      reason: null,
      running,
      xray: { overworld: null, nether: null, needsFirstStart: false, active: false, pendingRestart: false },
      grim: { installed: false, file: null, loaded: null, mode: null, configExists: false, active: false, pendingRestart: false },
      coreprotect: { installed: false, file: null, loaded: null, active: false },
      alerts,
      hybrid: cfg.hybrid?.kind ?? null,
      xrayAvailable: cfg.type === 'paper' || cfg.type === 'purpur',
      warnings: [],
      riskyMods: [],
      alternatives: [],
    };
    const modded = cfg.type === 'fabric' || cfg.type === 'forge' || cfg.type === 'neoforge';
    if (modded) {
      const mods = await listInstalledLocal(cfg).catch(() => [] as InstalledContent[]);
      empty.riskyMods = mods.filter((x) => MOVEMENT_COMBAT_HINTS.test(`${x.modId ?? ''} ${x.name ?? ''} ${x.file}`)).map((x) => x.name ?? x.modId ?? x.file);
      if (empty.riskyMods.length) empty.warnings.push(tx('Ces mods modifient les mouvements ou les combats : un anti-cheat risque de signaler à tort des joueurs honnêtes (faux positifs) : {0}. Garde les sanctions en « alertes uniquement ».', empty.riskyMods.join(', ')));
    }
    if (cfg.type === 'vanilla') return { ...empty, reason: tx('Le serveur Vanilla n\'a ni anti-xray ni plugins : passe-le sur Paper (onglet Plugins) pour activer ces protections.') };
    if (modded && !cfg.hybrid) {
      const mods = await fsp.readdir(path.join(cfg.dir, 'mods')).catch(() => [] as string[]);
      const alts: AntiCheatStatus['alternatives'] = [];
      if (cfg.type === 'fabric') {
        alts.push({ id: 'grim-fabric', label: tx('GrimAC pour Fabric'), description: tx('Même anti-cheat que sur Paper, en version mod. Uniquement en version alpha (pas encore stable) sur Modrinth : à tester avec prudence, en alertes seules.'), installed: mods.some((f) => /^grim/i.test(f)) });
        alts.push({ id: 'ledger', label: tx('Ledger (équivalent de CoreProtect)'), description: tx('Mod côté serveur qui enregistre qui pose ou casse chaque bloc, avec retour arrière (commandes /ledger en jeu).'), installed: mods.some((f) => /^ledger/i.test(f)) });
      }
      alts.push({ id: 'hybrid', label: tx('Activer les plugins (serveur hybride)'), description: tx('Permet d\'utiliser GrimAC et CoreProtect en plugins, avec tes mods. Compatibilité non garantie : test obligatoire sur une copie du monde (onglet Plugins).'), installed: false });
      return { ...empty, alternatives: alts, reason: cfg.type === 'fabric' ? tx('Serveur Fabric : l\'anti-xray de Paper n\'existe pas ici. Alternatives possibles ci-dessous.') : tx('Serveur {0} : aucun anti-cheat fiable n\'existe en mod pour ce loader. La seule option est d\'activer les plugins (serveur hybride).', cfg.type === 'forge' ? 'Forge' : 'NeoForge') };
    }
    if (cfg.hybrid) {
      empty.warnings.unshift(tx('Serveur hybride ({0}) : GrimAC et CoreProtect peuvent fonctionner, mais leur compatibilité avec les mods n\'est pas garantie. CoreProtect n\'enregistre pas toujours les blocs modifiés par des mods (machines, explosions moddées…). L\'anti-xray de Paper n\'est pas disponible.', cfg.hybrid.kind === 'arclight' ? 'Arclight' : 'Youer'));
    }
    const files = await findWorldConfigs(cfg.dir, await this.levelName(cfg));
    const xr = await readAntiXray(cfg.dir, files);
    const ready = cfg.lastReadyAt ? Date.parse(cfg.lastReadyAt) : 0;
    const xrayAt = cfg.anticheat?.xrayAt ? Date.parse(cfg.anticheat.xrayAt) : 0;
    const xrayOn = (xr.overworld ?? 0) > 0 && (xr.nether === null || (xr.nether ?? 0) > 0);
    const plugins = await fsp.readdir(path.join(cfg.dir, 'plugins')).catch(() => [] as string[]);
    const grimFile = plugins.find((p) => /^grim.*\.jar$/i.test(p)) ?? null;
    const cpFile = plugins.find((p) => /^coreprotect.*\.jar$/i.test(p)) ?? null;
    const lastPlugins = new Set((cfg.lastPlugins ?? []).map((p) => p.toLowerCase()));
    const grimAt = cfg.anticheat?.grimAt ? Date.parse(cfg.anticheat.grimAt) : 0;
    const grimMode = await readGrimMode(cfg.dir);
    const grimLoaded = grimFile ? (ready ? lastPlugins.has('grimac') : null) : null;
    const cpLoaded = cpFile ? (ready ? lastPlugins.has('coreprotect') : null) : null;
    return {
      ...empty,
      supported: true,
      reason: null,
      running,
      xray: { overworld: xr.overworld, nether: xr.nether, needsFirstStart: !files.overworld, active: xrayOn && ready > xrayAt, pendingRestart: xrayOn && ready <= xrayAt },
      grim: {
        installed: !!grimFile,
        file: grimFile,
        loaded: grimLoaded,
        mode: grimMode,
        configExists: await pathExists(path.join(cfg.dir, ...GRIM_PUNISHMENTS.split('/'))),
        active: !!grimFile && grimLoaded === true && grimMode !== null && ready > grimAt,
        pendingRestart: !!grimFile && (grimLoaded !== true || ready <= grimAt),
      },
      coreprotect: { installed: !!cpFile, file: cpFile, loaded: cpLoaded, active: !!cpFile && cpLoaded === true },
      alerts,
      xrayAvailable: !cfg.hybrid,
    };
  }

  async setAntiXray(id: string, mode: 0 | 1 | 2): Promise<void> {
    const cfg = this.get(id);
    if ((cfg.type !== 'paper' && cfg.type !== 'purpur') || cfg.hybrid) throw new UserError(tx('L\'anti-xray intégré n\'existe que sur Paper et Purpur.'), tx('Passe le serveur sur Paper.'));
    const files = await findWorldConfigs(cfg.dir, await this.levelName(cfg));
    if (!files.overworld) throw new UserError(tx('Les fichiers de configuration du monde n\'existent pas encore.'), tx('Démarre le serveur une première fois, arrête-le, puis réessaie.'));
    await this.deploy(id, 'anticheat', mode === 0 ? tx('Désactivation de l\'anti-xray') : tx('Anti-xray mode {0}', mode), 'full', async () => {
      const ch = await applyAntiXray(cfg.dir, files, mode);
      const back = await readAntiXray(cfg.dir, files);
      if ((back.overworld ?? -1) !== mode || (files.nether && (back.nether ?? -1) !== mode)) throw new UserError(tx('La configuration relue ne correspond pas à ce qui a été écrit.'), tx('Vérifie les fichiers paper-world.yml dans l\'onglet Fichiers.'));
      cfg.anticheat = { ...cfg.anticheat, xrayAt: new Date().toISOString() };
      await this.save();
      return ch;
    });
  }

  // protections à cocher (relues après écriture, appliquées au prochain démarrage).
  protectionsStatus(id: string): Promise<Protections> {
    const cfg = this.get(id);
    return readProtections(cfg.dir, cfg.type);
  }

  async setProtections(id: string, want: Protections): Promise<void> {
    const cfg = this.get(id);
    await this.deploy(id, 'anticheat', tx('Protections anti-triche'), 'full', async () => {
      const ch = await applyProtections(cfg.dir, cfg.type, want);
      const back = await readProtections(cfg.dir, cfg.type);
      const bad = back.antiAfk.enabled !== want.antiAfk.enabled || (want.antiAfk.enabled && back.antiAfk.minutes !== Math.round(want.antiAfk.minutes)) || back.antiFly !== want.antiFly || back.secureChat !== want.secureChat || back.hideOnlinePlayers !== want.hideOnlinePlayers
        || (back.paperConfigReady && ((want.itemObfuscation !== null && back.itemObfuscation !== want.itemObfuscation) || (want.packetLimiter !== null && back.packetLimiter !== want.packetLimiter) || (want.antiSeedCracking !== null && back.antiSeedCracking !== want.antiSeedCracking)));
      if (bad) throw new UserError(tx('La configuration relue ne correspond pas à ce qui a été écrit.'), tx('Vérifie server.properties et config/ dans l\'onglet Fichiers.'));
      if (this.isRunning(id)) ch.push(tx('Redémarre le serveur pour appliquer les changements.'));
      return ch;
    });
  }

  async setGrimMode(id: string, mode: GrimMode, threshold: number): Promise<void> {
    const cfg = this.get(id);
    await this.deploy(id, 'anticheat', `GrimAC : ${mode === 'alert' ? tx('alertes uniquement') : mode === 'kick' ? tx('expulsion automatique') : tx('bannissement automatique')}`, 'full', async () => {
      const ch = await applyGrimMode(cfg.dir, mode, threshold);
      if ((await readGrimMode(cfg.dir)) !== mode) throw new UserError(tx('La configuration relue de GrimAC ne correspond pas.'), tx('Vérifie plugins/GrimAC/punishments.yml.'));
      cfg.anticheat = { ...cfg.anticheat, grimAt: new Date().toISOString() };
      await this.save();
      return ch;
    });
  }

  /** Commande CoreProtect (recherche ou rollback) : paramètres validés, réponse lue dans la console pendant 3 s. */
  async coreProtect(id: string, action: 'lookup' | 'rollback', params: { user?: string; time: string; radius?: string }): Promise<string[]> {
    const proc = this.procs.get(id);
    if (!proc || proc.state !== 'running') throw new UserError(tx('Le serveur doit être allumé.'), tx('Démarre le serveur pour consulter ou annuler des modifications.'));
    // Constaté en vrai : CoreProtect refuse une recherche sans joueur (« Please specify a user or block »).
    if (!params.user) throw new UserError(tx('Indique le pseudo du joueur.'), tx('CoreProtect a besoin d\'un joueur pour chercher ou annuler des modifications.'));
    const args = coreProtectArgs(params);
    // Lignes relevées à leur arrivée : la mémoire de la console est limitée à 3000 lignes, compter ne suffit pas.
    const answer: LogLine[] = [];
    const collect = (l: LogLine) => answer.push(l);
    proc.on('line', collect);
    try {
      proc.send(`co ${action} ${args}`);
      await new Promise((r) => setTimeout(r, 3000));
    } finally {
      proc.off('line', collect);
    }
    return answer
      .map((l) => l.text.replace(/^\[[^\]]*\]:?\s*/, ''))
      .filter((t) => t.trim())
      .slice(0, 300);
  }

  // -------------------------------------------------------------------------
  // Intégrité et surveillance de sécurité
  // -------------------------------------------------------------------------
  notify(title: string, body: string, serverId?: string): void {
    if (!this.settings.notifications) return;
    const key = `${serverId ?? ''}|${title}`;
    const last = this.lastNotify.get(key) ?? 0;
    if (Date.now() - last < 60_000) return; // pas plus d'une notification identique par minute
    this.lastNotify.set(key, Date.now());
    this.emit('notify', { title, body, serverId });
  }

  private addSecurityAlert(cfg: ServerConfig, kind: SecurityAlert['kind'], message: string, detail: string[], files?: Record<string, string>): void {
    const list = (cfg.securityAlerts ?? []).filter((a) => !(a.kind === kind && a.message === message));
    list.unshift({ id: crypto.randomBytes(4).toString('hex'), kind, at: new Date().toISOString(), message, detail: detail.length > 30 ? [...detail.slice(0, 30), `… +${detail.length - 30}`] : detail, ...(files ? { files } : {}) });
    cfg.securityAlerts = list.slice(0, 20);
    void this.save();
    this.appLine(cfg.id, tx('ALERTE SÉCURITÉ : {0}', message));
    this.notify(tx('Alerte de sécurité'), `${cfg.name} : ${message}`, cfg.id);
    this.emit('changed');
  }

  /** Prend l'état actuel comme référence complète : seulement après une installation ou une restauration complète. */
  private async refreshReferences(cfg: ServerConfig): Promise<void> {
    cfg.contentSnapshot = await contentSnapshot(cfg.dir);
    await this.refreshLaunch(cfg);
    cfg.disabledRefs = undefined;
    cfg.knownOps = await readOps(cfg.dir);
    await this.save();
  }

  private async refreshLaunch(cfg: ServerConfig): Promise<void> {
    cfg.launchSha256 = cfg.launch ? ((await hashLaunch(cfg.dir, cfg.launch)) ?? undefined) : undefined;
    cfg.launchDeps = await launchDeps(cfg.dir, cfg.launch);
    cfg.libsSha256 = undefined;
  }

  /**
   * Empreintes à un instant donné, pour savoir ce qu'une opération de l'app a réellement changé.
   * Les opérateurs sont lus en dernier avant l'opération et en premier après : la fenêtre pendant laquelle
   * un mod pourrait glisser son propre changement reste la plus courte possible.
   */
  private async fileState(cfg: ServerConfig, withContent: boolean, after = false): Promise<FileState> {
    const early = after ? await readOps(cfg.dir) : null;
    const content = withContent ? await contentSnapshot(cfg.dir) : {};
    const deps = await launchDeps(cfg.dir, cfg.launch);
    return {
      target: cfg.launch ? launchFile(cfg.launch) : null,
      launch: cfg.launch ? await hashLaunch(cfg.dir, cfg.launch) : null,
      deps,
      content,
      ops: early ?? (await readOps(cfg.dir)),
    };
  }

  /**
   * Met à jour les références après un changement fait par l'app, SANS valider ce qui avait déjà été
   * modifié en dehors d'elle. withContent = false : l'opération n'écrit que des configurations, parfois
   * serveur allumé ; un .jar qui change à ce moment-là ne vient donc jamais de l'app.
   */
  private async adoptAppChanges(cfg: ServerConfig, before: FileState, withContent: boolean): Promise<void> {
    const after = await this.fileState(cfg, withContent, true);
    // Fichier lancé différent (hybride) : l'opération a posé elle-même ses références vérifiées.
    if (before.target === after.target) {
      this.migrateLibsHash(cfg, before.deps);
      if (before.launch !== after.launch && (withContent || cfg.launch?.kind === 'argsfile')) cfg.launchSha256 = after.launch ?? undefined;
      if (withContent) cfg.launchDeps = adoptChanges(cfg.launchDeps ?? {}, before.deps, after.deps);
      // Fichier d'arguments modifié à la main dans l'app : seules les bibliothèques nouvellement citées sont acceptées.
      else for (const [f, h] of Object.entries(after.deps)) if (!(f in before.deps)) cfg.launchDeps![f] ??= h;
    }
    if (withContent && cfg.contentSnapshot) cfg.contentSnapshot = adoptChanges(cfg.contentSnapshot, before.content, after.content);
    if (cfg.knownOps) {
      const was = new Set(before.ops);
      const now = new Set(after.ops);
      cfg.knownOps = [...new Set([...cfg.knownOps.filter((o) => now.has(o)), ...after.ops.filter((o) => !was.has(o))])];
    }
    await this.save();
  }

  /** Serveur d'une version précédente : l'empreinte globale des bibliothèques devient une empreinte par fichier. */
  private migrateLibsHash(cfg: ServerConfig, deps: Record<string, string>): void {
    if (cfg.launchDeps) return;
    const intact = !cfg.libsSha256 || cfg.libsSha256 === legacyLibsHash(deps);
    // Bibliothèques déjà modifiées : elles restent sans référence, donc signalées.
    cfg.launchDeps = Object.fromEntries(Object.entries(deps).filter(([f]) => intact || !f.startsWith('libraries/')));
    cfg.libsSha256 = undefined;
  }

  /** Contrôles avant chaque démarrage. Fichier du serveur modifié ou jar de mod/plugin modifié = démarrage refusé. */
  private async integrityChecks(cfg: ServerConfig, launch: LaunchSpec): Promise<void> {
    // Toutes les anomalies sont signalées d'un coup ; la première bloque le démarrage.
    const errors: UserError[] = [];
    const main: Record<string, string> = {};
    const libs: Record<string, string> = {};
    const h = (await hashLaunch(cfg.dir, launch)) ?? 'absent';
    if (!cfg.launchSha256) cfg.launchSha256 = h; // serveur créé avant cette version : référence actuelle
    else if (h !== cfg.launchSha256) main[launchFile(launch)] = h;
    const deps = await launchDeps(cfg.dir, launch);
    this.migrateLibsHash(cfg, deps);
    for (const [f, v] of Object.entries(deps)) if (cfg.launchDeps![f] !== v) (f.startsWith('libraries/') ? libs : main)[f] = v;
    if (Object.keys(main).length) {
      this.addSecurityAlert(cfg, 'tampered', tx('Le fichier principal du serveur a été modifié depuis son installation.'), Object.keys(main), main);
      errors.push(new UserError(tx('Démarrage bloqué : le fichier principal du serveur a été modifié depuis son installation (logiciel malveillant ou modification manuelle).'), tx('Réinstalle la version (onglet Gestion › Version) ou restaure un backup. Si c\'est toi qui l\'as remplacé, accepte la modification dans l\'alerte de l\'Aperçu.')));
    }
    if (Object.keys(libs).length) {
      this.addSecurityAlert(cfg, 'tampered', tx('Des bibliothèques du serveur (dossier libraries) ont été modifiées depuis leur installation.'), Object.keys(libs), libs);
      errors.push(new UserError(tx('Démarrage bloqué : des bibliothèques du serveur ont été modifiées depuis leur installation.'), tx('Réinstalle la version (onglet Gestion › Version) ou restaure un backup.')));
    }
    const snap = await contentSnapshot(cfg.dir);
    if (!cfg.contentSnapshot) cfg.contentSnapshot = snap;
    else {
      const ref = cfg.contentSnapshot;
      // Contenu déjà accepté sous un autre nom : Bukkit a installé un fichier de plugins/update.
      const accepted = new Set(Object.values(ref));
      for (const [k, v] of Object.entries(snap)) if (accepted.has(v)) ref[k] = v;
      const d = diffSnapshot(ref, snap);
      const pick = (keys: string[]) => Object.fromEntries(keys.map((k) => [k, snap[k]!]));
      if (d.changed.length) {
        this.addSecurityAlert(cfg, 'content-changed', tx('Des mods ou plugins ont été MODIFIÉS en dehors de l\'application.'), d.changed, pick(d.changed));
        errors.push(new UserError(tx('Démarrage bloqué : des fichiers de mods ou plugins ont été modifiés en dehors de l\'application.'), tx('Un mod malveillant peut en modifier d\'autres. Restaure un backup, ou accepte la modification dans l\'alerte de l\'Aperçu si c\'est toi.')));
      }
      if (d.added.length) {
        this.addSecurityAlert(cfg, 'content-changed', tx('Des mods ou plugins ont été ajoutés en dehors de l\'application (sans vérification).'), d.added, pick(d.added));
        errors.push(new UserError(tx('Démarrage bloqué : des mods ou plugins ont été ajoutés sans vérification.'), tx('Si tu les as ajoutés toi-même, accepte la modification dans l\'alerte de l\'onglet Aperçu, puis redémarre.')));
      }
      // Fichiers retirés à la main : simple mise à jour de la référence.
      if (errors.length === 0) for (const k of Object.keys(ref)) if (!(k in snap)) delete ref[k];
    }
    if (errors.length) {
      await this.save();
      throw errors[0]!;
    }
    await this.checkOps(cfg);
    await this.save();
  }

  /** « C'est moi » : accepte les fichiers de l'alerte, et seulement s'ils n'ont pas encore changé depuis. */
  private async trustFiles(cfg: ServerConfig, a: SecurityAlert): Promise<void> {
    // Alerte d'une version précédente (sans empreintes) : elle est retirée, le prochain démarrage en crée une précise.
    if (!a.files) return;
    if (a.kind === 'content-changed') {
      const snap = await contentSnapshot(cfg.dir);
      cfg.contentSnapshot ??= {};
      for (const [f, h] of Object.entries(a.files)) if (snap[f] === h) cfg.contentSnapshot[f] = h;
    } else if (a.kind === 'tampered' && cfg.launch) {
      const target = launchFile(cfg.launch);
      if (a.files[target] && a.files[target] === (await hashLaunch(cfg.dir, cfg.launch))) cfg.launchSha256 = a.files[target];
      const deps = await launchDeps(cfg.dir, cfg.launch);
      cfg.launchDeps ??= {};
      for (const [f, h] of Object.entries(a.files)) if (deps[f] === h) cfg.launchDeps[f] = h;
    }
  }

  private async checkOps(cfg: ServerConfig): Promise<void> {
    const ops = await readOps(cfg.dir);
    if (!cfg.knownOps) {
      cfg.knownOps = ops;
      return;
    }
    const known = new Set(cfg.knownOps);
    const fresh = ops.filter((o) => !known.has(o));
    if (fresh.length) {
      cfg.knownOps = [...known, ...fresh];
      this.addSecurityAlert(cfg, 'new-op', tx('Nouvel opérateur ajouté sans passer par l\'application : {0}.', fresh.join(', ')), fresh);
    }
  }

  private trackOpCommand(cfg: ServerConfig, command: string): void {
    const m = /^\/?(?:minecraft:)?(op|deop)\s+([A-Za-z0-9_]{3,16})\b/i.exec(command.trim());
    if (!m) return;
    const name = m[2]!.toLowerCase();
    const set = new Set(cfg.knownOps ?? []);
    if (m[1]!.toLowerCase() === 'op') set.add(name);
    else set.delete(name);
    cfg.knownOps = [...set];
    void this.save();
  }

  /** Réponse à une alerte : « c'est normal » (trust) ou « annuler » (revert, pour un nouvel op). */
  async resolveSecurityAlert(id: string, alertId: string, decision: 'trust' | 'revert'): Promise<void> {
    const cfg = this.get(id);
    const a = (cfg.securityAlerts ?? []).find((x) => x.id === alertId);
    if (!a) return;
    if (a.kind === 'new-op' && decision === 'revert') {
      const bad = a.detail.filter((p) => /^[a-z0-9_]{3,16}$/.test(p));
      // Serveur allumé : « deop » (cas d'un op ajouté par une commande ou un plugin)…
      if (this.isRunning(id)) for (const p of bad) await this.playerAction(id, 'deop', p, '').catch(() => undefined);
      // … et dans tous les cas, retrait direct du fichier (cas d'un fichier modifié à la main ou par un mod).
      const file = path.join(cfg.dir, 'ops.json');
      const list = await readJson<unknown[]>(file, []);
      if (Array.isArray(list)) await writeJsonAtomic(file, list.filter((e) => !bad.includes(String((e as { name?: unknown })?.name ?? '').toLowerCase())));
      cfg.knownOps = (cfg.knownOps ?? []).filter((o) => !bad.includes(o));
    } else if (decision === 'trust') {
      await this.trustFiles(cfg, a);
    }
    cfg.securityAlerts = (cfg.securityAlerts ?? []).filter((x) => x.id !== alertId);
    await this.save();
    this.emit('changed');
  }

  async setNotifications(on: boolean): Promise<void> {
    this.settings.notifications = on;
    await this.saveSettings();
  }

  // -------------------------------------------------------------------------
  // Serveurs hybrides (mods + plugins) : Arclight / Youer
  // -------------------------------------------------------------------------
  hybridOptions(id: string): Promise<HybridOption[]> {
    const cfg = this.get(id);
    return listHybridOptions(cfg.type, cfg.mcVersion);
  }

  /**
   * Test obligatoire avant activation : le serveur est COPIÉ (monde compris) dans un dossier de travail,
   * l'hybride y est installé et démarré ; la copie est supprimée ensuite. Le vrai serveur n'est jamais touché.
   */
  async testHybrid(id: string, key: string): Promise<HybridTestResult> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant le test : il faut copier le monde dans un état cohérent.'), tx('Clique sur Arrêter, puis recommence.'));
    const build = await resolveHybrid(cfg.type, cfg.mcVersion, key).catch((e) => {
      throw new UserError(tx('Cette version hybride n\'est plus disponible.'), tx('Actualise la liste des options ({0}).', (e as Error).message));
    });
    return this.exclusive(id, async () => {
      const work = path.join(this.paths.serversRoot, '.travail', `test-hybride-${crypto.randomBytes(4).toString('hex')}`);
      const t0 = Date.now();
      const tail: string[] = [];
      let ok = false;
      this.setStatus(id, 'installing');
      try {
        this.progress(id, tx('Copie du serveur et du monde pour le test'), null);
        await copyDir(cfg.dir, work, isExcluded);
        const jar = `${build.kind}-server.jar`;
        this.progress(id, tx('Téléchargement de {0}', build.kind === 'arclight' ? 'Arclight' : 'Youer'), 0);
        await downloadFile({ url: build.url, dest: path.join(work, jar), expected: { algo: 'sha256', value: build.sha256 }, expectedSize: build.size ?? undefined, maxBytes: 300 * 1024 * 1024, onProgress: (r) => this.progress(id, tx('Téléchargement de l\'hybride'), r) });
        const taken = new Set([...this.servers.values()].map((s) => s.port));
        const port = await findFreePort(taken, 25700, 25799);
        await applyProperties(work, secureDefaults(port, 'localhost'));
        if (build.kind === 'youer') await hardenYouer(work);
        const javaExe = await this.java.ensure(cfg.javaMajor, (s, r) => this.progress(id, s, r));
        this.progress(id, tx('Démarrage de test (le premier démarrage d\'un hybride peut prendre plusieurs minutes)'), null);
        this.appLine(id, tx('[test hybride] Démarrage de {0} {1} sur une COPIE du serveur (port {2}, ce PC uniquement).', build.kind, build.version, port));
        const proc = new ServerProcess(`${id}`);
        proc.on('line', (l: LogLine) => {
          tail.push(l.text);
          if (tail.length > 60) tail.shift();
          if (/ERROR|Exception|FATAL|Done \(|Enabling/.test(l.text)) this.appLine(id, tx('[test hybride] {0}', l.text.slice(0, 300)));
        });
        proc.start(javaExe, [`-Xms${Math.min(1024, cfg.ramMb)}M`, `-Xmx${cfg.ramMb}M`, '-Dfile.encoding=UTF-8', '-Dstdout.encoding=UTF-8', ...(await jvmGuard(cfg.type, cfg.mcVersion, path.join(this.paths.dataDir, 'protection'))), '-jar', jar, 'nogui'], work);
        const ready = await Promise.race([
          new Promise<boolean>((r) => proc.once('ready', () => r(true))),
          proc.waitExit().then(() => false),
          new Promise<boolean>((r) => setTimeout(() => r(false), 15 * 60_000)),
        ]);
        if (ready) {
          await new Promise((r) => setTimeout(r, 5000));
          ok = true;
        }
        await proc.stop(60_000);
        const result: HybridTestResult = { key, ok, seconds: Math.round((Date.now() - t0) / 1000), pluginsDir: await pathExists(path.join(work, 'plugins')), tail: tail.slice(-40), at: new Date().toISOString() };
        cfg.hybridTest = result;
        await this.save();
        this.appLine(id, ok ? tx('[test hybride] Réussi en {0} s : le serveur démarre avec tes mods et le monde copié.', result.seconds) : tx('[test hybride] ÉCHEC : le serveur n\'a pas démarré. Regarde les dernières lignes dans l\'onglet Plugins.'));
        return result;
      } finally {
        await rmrf(work);
        this.setStatus(id, 'stopped');
        this.emit('changed');
      }
    });
  }

  async applyHybrid(id: string, key: string): Promise<void> {
    const cfg = this.get(id);
    const t = cfg.hybridTest;
    if (!t || t.key !== key || !t.ok || Date.now() - Date.parse(t.at) > 7 * 24 * 3600_000) {
      throw new UserError(tx('Teste d\'abord cette version hybride sur une copie du monde.'), tx('Clique sur « Tester sur une copie » : ton vrai serveur n\'est pas touché pendant le test.'));
    }
    const build = await resolveHybrid(cfg.type, cfg.mcVersion, key);
    const jar = `${build.kind}-server.jar`;
    await this.deploy(id, 'hybrid', tx('Activation des plugins avec {0} {1}', build.kind === 'arclight' ? 'Arclight' : 'Youer', build.version), 'full', async () => {
      await downloadFile({ url: build.url, dest: path.join(cfg.dir, jar), expected: { algo: 'sha256', value: build.sha256 }, expectedSize: build.size ?? undefined, maxBytes: 300 * 1024 * 1024 });
      await fsp.mkdir(path.join(cfg.dir, 'plugins'), { recursive: true });
      cfg.hybrid = { kind: build.kind, version: build.version, sha256: build.sha256, jar, previousLaunch: cfg.hybrid?.previousLaunch ?? cfg.launch, previousSha: cfg.hybrid?.previousSha ?? cfg.launchSha256 ?? null, previousDeps: cfg.hybrid ? cfg.hybrid.previousDeps : cfg.launchDeps };
      cfg.launch = { kind: 'jar', jar };
      cfg.launchSha256 = build.sha256.toLowerCase();
      cfg.launchDeps = {};
      cfg.libsSha256 = undefined;
      await this.save();
      return [tx('+ {0} (SHA-256 {1}… vérifié)', jar, build.sha256.slice(0, 12)), tx('dossier plugins/ activé')];
    });
  }

  async disableHybrid(id: string): Promise<void> {
    const cfg = this.get(id);
    if (!cfg.hybrid) return;
    const h = cfg.hybrid;
    await this.deploy(id, 'hybrid', tx('Désactivation de {0}', h.kind === 'arclight' ? 'Arclight' : 'Youer'), 'full', async () => {
      cfg.launch = h.previousLaunch;
      cfg.hybrid = null;
      cfg.launchSha256 = h.previousSha ?? undefined;
      cfg.launchDeps = h.previousDeps;
      cfg.libsSha256 = undefined;
      await fsp.rm(path.join(cfg.dir, h.jar), { force: true });
      await this.save();
      return [`- ${h.jar}`, tx('retour au lancement d\'origine (le dossier plugins/ est conservé mais ignoré)')];
    });
  }

  // -------------------------------------------------------------------------
  // Changement de version / de type (déploiement)
  // -------------------------------------------------------------------------
  /** Changements autorisés : même type (version ou loader), Vanilla → Paper/Purpur, Paper ↔ Purpur. */
  static allowedTypeChange(from: CreateServerInput['type'], to: CreateServerInput['type']): boolean {
    if (from === to) return true;
    if (from === 'vanilla' && (to === 'paper' || to === 'purpur')) return true;
    return (from === 'paper' && to === 'purpur') || (from === 'purpur' && to === 'paper');
  }

  async changeVersion(id: string, type: CreateServerInput['type'], mc: string, loader: string | null): Promise<void> {
    const cfg = this.get(id);
    if (cfg.hybrid) throw new UserError(tx('Désactive d\'abord les plugins (serveur hybride) avant de changer de version.'), tx('L\'hybride est lié à une version précise de Minecraft et du loader.'));
    if (!ServerManager.allowedTypeChange(cfg.type, type)) {
      throw new UserError(tx('Passer de {0} à {1} n\'est pas pris en charge sur un serveur existant.', cfg.type, type), tx('Crée un nouveau serveur de ce type (tu peux y importer ta map).'));
    }
    assertVersionString(mc);
    if (loader !== null) assertVersionString(loader);
    if (compareVersions(mc, cfg.mcVersion) < 0) {
      if (type !== cfg.type) {
        throw new UserError(tx('{0} n\'existe pas encore pour Minecraft {1} (ton serveur) : la version la plus récente proposée est {2}.', type, cfg.mcVersion, mc), tx('Attends que {0} sorte pour {1} (souvent quelques jours ou semaines après Mojang), ou passe sur Paper s\'il est déjà à jour.', type, cfg.mcVersion));
      }
      throw new UserError(tx('Revenir de Minecraft {0} à {1} n\'est pas possible : un monde ne peut pas être rétrogradé sans risque de corruption.', cfg.mcVersion, mc), tx('Pour revenir en arrière, restaure un backup fait avant la mise à jour (onglet Monde).'));
    }
    const r = await resolveInstall(type, mc, loader);
    const summary = tx('Passage de {0} {1}{2} à {3} {4}{5}', cfg.type, cfg.mcVersion, cfg.loaderVersion ? ` (${cfg.loaderVersion})` : '', type, r.mcVersion, r.loaderVersion ? ` (${r.loaderVersion})` : '');
    await this.deploy(id, 'version', summary, 'full', async () => {
      const next: ServerConfig = { ...cfg, type, mcVersion: r.mcVersion, loaderVersion: r.loaderVersion, javaMajor: r.javaMajor };
      await this.installBinaries(next, r);
      Object.assign(cfg, { type: next.type, mcVersion: next.mcVersion, loaderVersion: next.loaderVersion, javaMajor: next.javaMajor, launch: next.launch, launchSha256: next.launchSha256, launchDeps: next.launchDeps, libsSha256: undefined });
      await this.save();
      return [summary, `Java ${r.javaMajor}`, ...r.warnings.map((w) => tx('Avertissement : {0}', w))];
    });
  }

  // -------------------------------------------------------------------------
  // Mods et plugins (Modrinth) — chaque changement est un déploiement
  // -------------------------------------------------------------------------
  /** Contexte mods/plugins : un serveur hybride a les deux. */
  private ctxFor(cfg: ServerConfig, kind?: 'mod' | 'plugin'): { kind: 'mod' | 'plugin'; hybrid: 'arclight' | 'youer' | null } {
    const native = contentKind(cfg.type);
    const k = kind ?? native;
    if (!k) throw new UserError(tx('Ce type de serveur n\'accepte ni mods ni plugins.'), tx('Passe sur Paper pour utiliser des plugins.'));
    if (k !== native && !(k === 'plugin' && cfg.hybrid)) throw new UserError(tx('Ce serveur n\'accepte pas ce type de contenu.'), k === 'plugin' ? tx('Active les plugins (serveur hybride) dans l\'onglet Plugins.') : tx('Les mods demandent un serveur Fabric, Forge ou NeoForge.'));
    return { kind: k, hybrid: cfg.hybrid?.kind ?? null };
  }

  contentSearch(id: string, query: string, offset: number, kind?: 'mod' | 'plugin'): Promise<{ hits: ModrinthHit[]; total: number }> {
    const cfg = this.get(id);
    return modrinthSearch(cfg.type, cfg.mcVersion, query, offset, this.ctxFor(cfg, kind));
  }

  /** Prépare une installation : version choisie, dépendances requises, conflits. Rien n'est installé ici. */
  async contentPlan(id: string, projectId: string, kind?: 'mod' | 'plugin'): Promise<InstallPlan> {
    const cfg = this.get(id);
    const ctx = this.ctxFor(cfg, kind);
    const main = await chooseVersion(cfg.type, cfg.mcVersion, projectId, ctx);
    const installed = await listInstalled(cfg.dir, cfg.type, ctx);
    const have = new Set(installed.map((i) => i.projectId).filter(Boolean));
    // Une autre version du même projet est déjà là : deux fichiers du même mod empêchent le serveur de démarrer.
    if (have.has(main.projectId)) throw new UserError(tx('« {0} » est déjà installé.', main.title), tx('Utilise « Mettre à jour » ou supprime l\'ancien fichier.'));
    const deps: Awaited<ReturnType<typeof chooseVersion>>[] = [];
    const missingDeps: string[] = [];
    // Dépendances des dépendances comprises (JEI → MezzConfig → Fabric API) : sans elles, le serveur ne démarre pas.
    const queue = [...main.requiredDeps];
    const seen = new Set([main.projectId]);
    while (queue.length && seen.size <= 40) {
      const d = queue.shift()!;
      if (have.has(d) || seen.has(d)) continue;
      seen.add(d);
      try {
        const v = await chooseVersion(cfg.type, cfg.mcVersion, d, ctx);
        if (v.projectId !== d && (have.has(v.projectId) || seen.has(v.projectId))) continue;
        seen.add(v.projectId);
        deps.push(v);
        queue.push(...v.requiredDeps);
      } catch {
        missingDeps.push(d);
      }
    }
    missingDeps.push(...queue.filter((d) => !have.has(d) && !seen.has(d))); // au-delà de 40 : refusé plutôt qu'installé à moitié
    const refused = new Set([main, ...deps].flatMap((v) => v.incompatible));
    const conflicts = installed.filter((i) => i.projectId && refused.has(i.projectId)).map((i) => i.title ?? i.file);
    return { main, deps, missingDeps, conflicts, risks: [main, ...deps].flatMap(riskSignals) };
  }

  async contentInstall(id: string, projectId: string, kind?: 'mod' | 'plugin'): Promise<void> {
    const cfg = this.get(id);
    const ctx = this.ctxFor(cfg, kind);
    const plan = await this.contentPlan(id, projectId, ctx.kind);
    if (plan.missingDeps.length) throw new UserError(tx('« {0} » a besoin d\'autres mods/plugins introuvables pour cette version.', plan.main.title), tx('Choisis une autre version de Minecraft ou un autre mod/plugin.'));
    if (plan.conflicts.length) throw new UserError(tx('« {0} » est incompatible avec : {1}.', plan.main.title, plan.conflicts.join(', ')), tx('Supprime d\'abord le contenu incompatible.'));
    const kindLabel = ctx.kind;
    await this.deploy(id, 'mod-add', tx('Ajout du {0} {1} {2}', kindLabel, plan.main.title, plan.main.versionNumber), 'full', async () => {
      const changes: string[] = [];
      for (const v of [...plan.deps, plan.main]) {
        await downloadContent(cfg.dir, cfg.type, v, ctx);
        changes.push(tx('+ {0} ({1} {2}, SHA-512 vérifié)', v.filename, v.title, v.versionNumber));
      }
      return changes;
    });
  }

  async contentList(id: string, withUpdates: boolean, kind?: 'mod' | 'plugin'): Promise<InstalledContent[]> {
    const cfg = this.get(id);
    const ctx = this.ctxFor(cfg, kind);
    const items = await listInstalled(cfg.dir, cfg.type, ctx);
    if (withUpdates) {
      const ups = await findUpdates(items, cfg.type, cfg.mcVersion, ctx).catch(() => ({}) as Record<string, never>);
      for (const it of items) {
        const u = (ups as Record<string, { versionNumber: string; versionType: string }>)[it.file];
        if (u) it.update = { versionNumber: u.versionNumber, versionType: u.versionType };
      }
    }
    return items;
  }

  private contentPath(cfg: ServerConfig, file: string, kind?: 'mod' | 'plugin'): string {
    if (!/^[A-Za-z0-9 ._+()[\]-]{1,120}\.jar(\.disabled)?$/.test(file)) throw new UserError(tx('Fichier invalide.'), tx('Choisis un fichier dans la liste.'));
    const dir = path.join(cfg.dir, contentDir(cfg.type, this.ctxFor(cfg, kind)));
    const p = path.join(dir, file);
    if (!isInside(dir, p)) throw new UserError(tx('Fichier invalide.'), tx('Choisis un fichier dans la liste.'));
    return p;
  }

  /** Clé d'un mod/plugin dans les empreintes, qu'il soit actif ou désactivé. */
  private contentKey(cfg: ServerConfig, abs: string): string {
    return path.relative(cfg.dir, abs).replace(/\\/g, '/').replace(/\.disabled$/, '');
  }

  async contentUpdate(id: string, file: string, kind?: 'mod' | 'plugin'): Promise<void> {
    const cfg = this.get(id);
    const ctx = this.ctxFor(cfg, kind);
    const p = this.contentPath(cfg, file, ctx.kind);
    const items = await listInstalled(cfg.dir, cfg.type, ctx);
    const ups = await findUpdates(items.filter((i) => i.file === file), cfg.type, cfg.mcVersion, ctx);
    const u = ups[file];
    if (!u) throw new UserError(tx('Aucune mise à jour disponible pour ce fichier.'), tx('Actualise la liste.'));
    await this.deploy(id, 'mod-update', tx('Mise à jour de {0} → {1}', u.title, u.versionNumber), 'full', async () => {
      // Ancien fichier mis de côté d'abord : beaucoup de projets gardent le même nom d'une version à l'autre.
      const aside = `${p}.remplace`;
      await fsp.rename(p, aside);
      try {
        const added = await downloadContent(cfg.dir, cfg.type, u, ctx);
        if (file.endsWith('.disabled')) await fsp.rename(added, `${added}.disabled`); // désactivé avant, désactivé après
      } catch (e) {
        await fsp.rename(aside, p);
        throw e;
      }
      await fsp.rm(aside, { force: true });
      return [`- ${file}`, tx('+ {0} (SHA-512 vérifié)', u.filename)];
    });
  }

  async contentRemove(id: string, file: string, kind?: 'mod' | 'plugin'): Promise<void> {
    const cfg = this.get(id);
    const p = this.contentPath(cfg, file, kind);
    if (!(await pathExists(p))) throw new UserError(tx('Fichier introuvable.'), tx('Actualise la liste.'));
    await this.deploy(id, 'mod-remove', tx('Suppression de {0}', file), 'full', async () => {
      await fsp.rm(p, { force: true });
      delete cfg.disabledRefs?.[this.contentKey(cfg, p)];
      return [`- ${file}${this.ctxFor(cfg, kind).kind === 'plugin' ? tx(' (son dossier de données est conservé)') : ''}`];
    });
    this.crashSuspects.delete(id);
  }

  async contentToggle(id: string, file: string, enable: boolean, kind?: 'mod' | 'plugin'): Promise<void> {
    const cfg = this.get(id);
    const p = this.contentPath(cfg, file, kind);
    const target = enable ? p.replace(/\.disabled$/, '') : p.endsWith('.disabled') ? p : `${p}.disabled`;
    if (target === p) return;
    if (await pathExists(target)) throw new UserError(tx('Un fichier du même nom existe déjà.'), tx('Supprime le doublon d\'abord.'));
    // Désactiver puis réactiver un fichier altéré ne doit pas le faire accepter : sa référence est gardée de côté.
    const key = this.contentKey(cfg, p);
    const ref = enable ? cfg.disabledRefs?.[key] : cfg.contentSnapshot && (cfg.contentSnapshot[key] ?? '');
    await this.deploy(id, 'mod-toggle', tx(enable ? 'Réactivation de {0}' : 'Désactivation de {0}', file.replace(/\.disabled$/, '')), 'full', async () => {
      await fsp.rename(p, target);
      return [`${path.basename(p)} → ${path.basename(target)}`];
    });
    if (ref !== undefined) {
      if (!enable) cfg.disabledRefs = { ...cfg.disabledRefs, [key]: ref };
      else {
        delete cfg.disabledRefs![key];
        if (ref) cfg.contentSnapshot![key] = ref;
        else delete cfg.contentSnapshot![key];
      }
      await this.save();
    }
    this.crashSuspects.delete(id);
    this.emit('changed');
  }

  // -------------------------------------------------------------------------
  // Déploiements : backup avant (sinon annulé) → changement → point de sauvegarde après
  // -------------------------------------------------------------------------
  async deploy(
    id: string,
    kind: DeployKind,
    summary: string,
    scope: 'full' | 'configs',
    apply: () => Promise<string[]>,
    opts: { allowRunning?: boolean; locked?: boolean } = {},
  ): Promise<DeploymentRecord> {
    const cfg = this.get(id);
    if (!opts.allowRunning && this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant ce changement.'), tx('Clique sur Arrêter, puis recommence : un backup sera fait automatiquement avant.'));
    const run = async (): Promise<DeploymentRecord> => {
      const prev = this.status.get(id) ?? 'stopped';
      if (!this.isRunning(id)) this.setStatus(id, 'backing-up');
      try {
        let before: BackupMeta;
        try {
          before = await this.backups.create(cfg, { kind: 'deployment', label: tx('Avant : {0}', summary), proc: null, scope, onProgress: (s, r) => this.progress(id, tx('Backup avant changement — {0}', s), r) });
        } catch (e) {
          throw new UserError(tx('Changement annulé : le backup de sécurité a échoué ({0}).', (e as Error).message), tx('Règle le problème de backup (disque branché, place libre) puis réessaie. Rien n\'a été modifié.'));
        }
        let changes: string[];
        try {
          const state = await this.fileState(cfg, scope === 'full');
          changes = await apply();
          await this.adoptAppChanges(cfg, state, scope === 'full');
        } catch (e) {
          await this.deployLog.add(id, { kind, summary, changes: [], before: before.id, after: null, scope, status: 'failed', startCheck: 'n/a', sizeBytes: before.sizeBytes, note: '', error: (e as Error).message.slice(0, 300) });
          this.appLine(id, tx('Le changement « {0} » a échoué. Tu peux revenir à l\'état d\'avant en un clic (onglet Monde › Déploiements).', summary));
          throw e;
        }
        let after: BackupMeta | null = null;
        try {
          after = await this.backups.create(cfg, { kind: 'deployment', label: tx('Après : {0}', summary), proc: null, scope, onProgress: (s, r) => this.progress(id, tx('Point de sauvegarde — {0}', s), r) });
        } catch (e) {
          this.hooks.log(`point de sauvegarde après déploiement: ${describeForLog(e)}`);
        }
        await this.applyRetention(id);
        const rec = await this.deployLog.add(id, { kind, summary, changes, before: before.id, after: after?.id ?? null, scope, status: 'ok', startCheck: scope === 'full' ? 'pending' : 'n/a', sizeBytes: after?.sizeBytes ?? before.sizeBytes, note: '' });
        this.emit('changed');
        return rec;
      } finally {
        if (!this.isRunning(id)) this.setStatus(id, prev === 'crashed' ? 'crashed' : 'stopped');
      }
    };
    return opts.locked ? run() : this.exclusive(id, run);
  }

  private async creationPoint(cfg: ServerConfig): Promise<void> {
    // Création : pas de backup avant (rien à sauvegarder), seulement un point de sauvegarde après.
    const after = await this.backups.create(cfg, { kind: 'deployment', label: tx('Création du serveur'), proc: null, onProgress: (s, r) => this.progress(cfg.id, tx('Point de sauvegarde — {0}', s), r) });
    await this.deployLog.add(cfg.id, {
      kind: 'creation',
      summary: tx('Création ({0} {1}{2}, Java {3})', cfg.type, cfg.mcVersion, cfg.loaderVersion ? ` / ${cfg.loaderVersion}` : '', cfg.javaMajor),
      changes: [],
      before: null,
      after: after.id,
      scope: 'full',
      status: 'ok',
      startCheck: 'pending',
      sizeBytes: after.sizeBytes,
      note: '',
    });
  }

  async listDeployments(id: string): Promise<DeploymentRecord[]> {
    this.get(id);
    const kept = new Set((await this.backups.list(id).catch(() => [])).map((b) => b.id));
    return (await this.deployLog.list(id)).map((d) => ({ ...d, canRollback: !!d.before && kept.has(d.before) }));
  }

  async setDeploymentNote(id: string, depId: string, note: string): Promise<void> {
    this.get(id);
    await this.deployLog.update(id, depId, { note: validateNote(note) });
  }

  /** Retour à l'état d'avant un déploiement, en un clic (serveur arrêté). */
  async rollback(id: string, depId: string): Promise<void> {
    const cfg = this.get(id);
    const rec = await this.deployLog.get(id, depId);
    if (!rec || !rec.before) throw new UserError(tx('Ce déploiement n\'a pas d\'état précédent à restaurer.'), tx('Choisis un autre déploiement ou un backup.'));
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de revenir en arrière.'), tx('Clique sur Arrêter, puis recommence.'));
    if (rec.scope === 'full') {
      await this.restore(id, rec.before);
    } else {
      await this.restorePartial(id, rec.before, ['configs']);
    }
    // Une restauration complète annule aussi tous les déploiements faits après celui-ci.
    for (const d of await this.deployLog.list(id)) {
      if (d.id === depId || (rec.scope === 'full' && d.at >= rec.at && d.status === 'ok')) await this.deployLog.update(id, d.id, { status: 'rolled-back' });
    }
    this.appLine(id, tx('Retour à l\'état d\'avant « {0} » effectué.', rec.summary));
    this.emit('changed');
    void cfg;
  }

  /** Restauration partielle : monde seul, mods seuls ou configs seules (backup de l'état actuel avant). */
  async restorePartial(id: string, backupId: string, parts: BackupPart[]): Promise<number> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de restaurer.'), tx('Clique sur Arrêter, puis recommence.'));
    if (parts.length === 0 || parts.some((p) => !['world', 'mods', 'configs'].includes(p))) throw new UserError(tx('Choisis ce qu\'il faut restaurer.'), tx('Monde, mods/plugins ou configs.'));
    const meta = await this.backups.get(id, backupId);
    if ((meta.scope ?? 'full') === 'configs' && parts.some((p) => p !== 'configs')) throw new UserError(tx('Ce backup ne contient que les configurations.'), tx('Choisis un backup complet pour restaurer le monde ou les mods.'));
    return this.exclusive(id, async () => {
      this.setStatus(id, 'restoring');
      try {
        try {
          await this.backups.create(cfg, { kind: 'before-restore', label: tx('Avant restauration partielle'), proc: null, scope: parts.every((p) => p === 'configs') ? 'configs' : 'full', onProgress: (s, r) => this.progress(id, s, r) });
        } catch (e) {
          throw new UserError(tx('Restauration annulée : le backup de l\'état actuel a échoué ({0}).', (e as Error).message), tx('Règle le problème de backup puis réessaie. Rien n\'a été modifié.'));
        }
        const state = await this.fileState(cfg, true);
        const n = await restorePartialFrom(this.backups, meta, cfg.dir, parts, path.join(this.paths.serversRoot, '.travail'), (s, r) => this.progress(id, s, r));
        await applyProperties(cfg.dir, secureDefaults(cfg.port, cfg.network));
        await this.refreshWhitelist(cfg);
        await this.adoptAppChanges(cfg, state, true);
        if (parts.includes('mods')) {
          cfg.lastPlugins = [];
          cfg.lastReadyAt = undefined;
          await this.save();
        }
        this.appLine(id, tx('Restauration partielle ({0}) : {1} fichier(s) remis.', parts.join(', '), n));
        return n;
      } finally {
        this.setStatus(id, 'stopped');
      }
    });
  }

  // -------------------------------------------------------------------------
  // Imports (map, server pack) : serveur arrêté, backup obligatoire avant
  // -------------------------------------------------------------------------
  private async backupBeforeImport(cfg: ServerConfig, label: string): Promise<BackupMeta> {
    try {
      const meta = await this.backups.create(cfg, { kind: 'before-import', label, proc: null, onProgress: (s, r) => this.progress(cfg.id, s, r) });
      await this.applyRetention(cfg.id);
      return meta;
    } catch (e) {
      throw new UserError(tx('Import annulé : le backup de sécurité a échoué ({0}).', (e as Error).message), tx('Règle le problème de backup (disque, place libre) puis réessaie. Rien n\'a été modifié.'));
    }
  }

  private async extractToStaging(cfg: ServerConfig, zip: string): Promise<string> {
    const work = path.join(this.paths.serversRoot, '.travail', `import-${crypto.randomBytes(4).toString('hex')}`);
    await rmrf(work);
    this.progress(cfg.id, tx('Extraction protégée de l\'archive'), 0);
    await extractZipSafe(zip, work, undefined, (r) => this.progress(cfg.id, tx('Extraction protégée de l\'archive'), r));
    return work;
  }

  async importMap(id: string, zip: string): Promise<string> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant d\'importer une map.'), tx('Clique sur Arrêter, puis recommence.'));
    return this.exclusive(id, async () => {
      this.setStatus(id, 'restoring');
      let work: string | null = null;
      try {
        await this.backupBeforeImport(cfg, tx('Avant import de map'));
        work = await this.extractToStaging(cfg, zip);
        const found = await findWorldRoot(work);
        if (!found) throw new UserError(tx('Aucun monde Minecraft trouvé dans cette archive (pas de fichier level.dat).'), tx('Choisis le .zip d\'un dossier de sauvegarde Minecraft.'));
        const level = ((await readProperties(cfg.dir)).get('level-name') || 'world').replace(/[^A-Za-z0-9_\- ]/g, '') || 'world';
        for (const d of [level, `${level}_nether`, `${level}_the_end`]) await rmrf(path.join(cfg.dir, d));
        await copyDir(found, path.join(cfg.dir, level), isExcluded);
        this.appLine(id, tx('Map importée dans « {0} ». L\'ancien monde est dans le backup « Avant import de map ».', level));
        return level;
      } finally {
        if (work) await rmrf(work);
        this.setStatus(id, 'stopped');
      }
    });
  }

  /**
   * Import de server pack : seuls les dossiers de contenu connus sont copiés (mods, config, plugins…).
   * Jamais de scripts de lancement (.bat, .sh…), d'exécutables, de jars serveur, de server.properties ni d'eula.
   */
  async importPack(id: string, zip: string): Promise<{ copied: number; skipped: string[] }> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant d\'importer un server pack.'), tx('Clique sur Arrêter, puis recommence.'));
    let result = { copied: 0, skipped: [] as string[] };
    await this.deploy(id, 'pack', tx('Import du server pack {0}', path.basename(zip).slice(0, 80)), 'full', async () => {
      let work: string | null = null;
      try {
        work = await this.extractToStaging(cfg, zip);
        let root = work;
        const top = await fsp.readdir(root, { withFileTypes: true });
        if (top.length === 1 && top[0]!.isDirectory() && !PACK_DIRS.has(top[0]!.name.toLowerCase())) root = path.join(root, top[0]!.name);
        const skipped: string[] = [];
        let copied = 0;
        for (const e of await fsp.readdir(root, { withFileTypes: true })) {
          const lower = e.name.toLowerCase();
          if (e.isDirectory() && PACK_DIRS.has(lower)) {
            const files = await walkFiles(path.join(root, e.name), (rel, isDir) => {
              const bad = !isDir && BLOCKED_EXT.test(rel);
              if (bad) skipped.push(`${e.name}/${rel}`);
              return bad;
            });
            for (const f of files) {
              if (await isProgram(f.abs)) {
                skipped.push(`${e.name}/${f.rel}`);
                continue;
              }
              const dest = path.join(cfg.dir, e.name, ...f.rel.split('/'));
              await fsp.mkdir(path.dirname(dest), { recursive: true });
              await fsp.copyFile(f.abs, dest);
              await fsp.chmod(dest, 0o644); // jamais exécutable
              copied++;
            }
          } else if (!e.isDirectory() && lower === 'server-icon.png') {
            await fsp.copyFile(path.join(root, e.name), path.join(cfg.dir, 'server-icon.png'));
            copied++;
          } else {
            skipped.push(e.name);
          }
        }
        this.appLine(id, tx('Server pack importé : {0} fichier(s) copié(s).{1}', copied, skipped.length ? tx(' Ignorés par sécurité ou inutiles : {0}.', skipped.slice(0, 20).join(', ')) : ''));
        result = { copied, skipped };
        return [tx('{0} fichier(s) copié(s)', copied), ...(skipped.length ? [tx('ignorés : {0}', skipped.slice(0, 20).join(', '))] : [])];
      } finally {
        if (work) await rmrf(work);
      }
    });
    return result;
  }

  // -------------------------------------------------------------------------
  // Backups
  // -------------------------------------------------------------------------
  // -------------------------------------------------------------------------
  // Planning (redémarrages et backups programmés, quand l'application est ouverte)
  // -------------------------------------------------------------------------
  private scheduleTimer: NodeJS.Timeout | null = null;

  startScheduler(): void {
    if (this.scheduleTimer) return;
    this.scheduleTimer = setInterval(() => void this.schedulerTick(), 20_000);
  }

  stopScheduler(): void {
    if (this.scheduleTimer) clearInterval(this.scheduleTimer);
    this.scheduleTimer = null;
  }

  /** Notifications Discord du serveur. url : nouvelle adresse, null = garder l'actuelle, '' = désactiver. */
  async setDiscord(id: string, p: { url: string | null; players: boolean; status: boolean }): Promise<void> {
    const cfg = this.get(id);
    if (p.url === '') cfg.discord = undefined;
    else {
      const url = p.url === null ? cfg.discord?.url : assertWebhookUrl(p.url);
      if (!url) throw new UserError(tx('Colle d\'abord l\'URL du webhook Discord.'), tx('Dans Discord : Paramètres du salon › Intégrations › Webhooks › Nouveau webhook › Copier l\'URL du webhook.'));
      if (!this.hooks.seal?.(url)) throw new UserError(tx('Stockage sécurisé indisponible : webhook non enregistré.'), '');
      cfg.discord = { url, players: !!p.players, status: !!p.status };
    }
    await this.save();
    this.emit('changed');
  }

  /** Message de test vers le webhook enregistré (ou une nouvelle URL pas encore enregistrée). */
  async testDiscord(id: string, url: string | null): Promise<void> {
    const cfg = this.get(id);
    const target = url ?? cfg.discord?.url;
    if (!target) throw new UserError(tx('Colle d\'abord l\'URL du webhook Discord.'), tx('Dans Discord : Paramètres du salon › Intégrations › Webhooks › Nouveau webhook › Copier l\'URL du webhook.'));
    await this.discordOut.test(target, tx('✅ LocalChunk est bien connecté à ce salon pour le serveur « {0} ».', escapeMd(cfg.name)));
  }

  async setSchedule(id: string, tasks: ScheduleTask[]): Promise<void> {
    const cfg = this.get(id);
    if (!Array.isArray(tasks) || tasks.length > 20) throw new UserError(tx('Trop de tâches programmées.'), tx('20 au maximum par serveur.'));
    const clean: ScheduleTask[] = [];
    for (const t of tasks) {
      if (!['restart', 'backup'].includes(t.kind) || !/^([01]\d|2[0-3]):[0-5]\d$/.test(t.time) || !Array.isArray(t.days) || t.days.length === 0 || t.days.some((d) => !Number.isInteger(d) || d < 0 || d > 6)) {
        throw new UserError(tx('Tâche programmée invalide.'), tx('Choisis au moins un jour et une heure valide (HH:MM).'));
      }
      const prev = cfg.schedule?.find((p) => p.id === t.id);
      clean.push({ id: /^[a-f0-9]{8}$/.test(t.id) ? t.id : crypto.randomBytes(4).toString('hex'), kind: t.kind, days: [...new Set(t.days)].sort(), time: t.time, enabled: !!t.enabled, lastRun: prev?.lastRun, lastResult: prev?.lastResult });
    }
    cfg.schedule = clean;
    await this.save();
    this.emit('changed');
  }

  async schedulerTick(now = new Date()): Promise<void> {
    const hhmm = `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`;
    const stamp = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')} ${hhmm}`; // date locale, comme l'heure
    for (const cfg of this.servers.values()) {
      for (const t of cfg.schedule ?? []) {
        if (!t.enabled || t.time !== hhmm || !t.days.includes(now.getDay()) || t.lastRun === stamp) continue;
        t.lastRun = stamp;
        await this.save();
        void this.runTask(cfg, t);
      }
    }
  }

  private async runTask(cfg: ServerConfig, t: ScheduleTask): Promise<void> {
    const id = cfg.id;
    const done = async (r: string) => {
      // Planning modifié entre-temps : la tâche a été recréée, on note le résultat sur l'actuelle.
      (cfg.schedule?.find((x) => x.id === t.id) ?? t).lastResult = r.slice(0, 200);
      await this.save();
      this.appLine(id, tx('Tâche programmée ({0} de {1}) : {2}', t.kind === 'restart' ? tx('redémarrage') : 'backup', t.time, r));
      this.emit('changed');
    };
    try {
      if (t.kind === 'backup') {
        if (this.busy.has(id)) return void (await done(tx('ignorée, une autre opération était en cours')));
        await this.backupNow(id, tx('Backup programmé {0}', t.time), 'scheduled');
        return void (await done(tx('backup réussi')));
      }
      const proc = this.procs.get(id);
      if (!proc || proc.state !== 'running') return void (await done(tx('ignoré, le serveur était éteint')));
      proc.send(`say ${tx('Redémarrage automatique du serveur dans 60 secondes.')}`);
      await new Promise((r) => setTimeout(r, 50_000));
      if (proc.state !== 'running') return void (await done(tx('annulé, le serveur s\'est arrêté entre-temps')));
      proc.send(`say ${tx('Redémarrage dans 10 secondes…')}`);
      await new Promise((r) => setTimeout(r, 10_000));
      await this.restart(id);
      await done(tx('redémarrage effectué'));
    } catch (e) {
      await done(tx('échec : {0}', e instanceof UserError ? e.message : tx('erreur inattendue')));
    }
  }

  async backupNow(id: string, note: string, kind: 'manual' | 'scheduled' = 'manual'): Promise<BackupMeta> {
    const cfg = this.get(id);
    return this.exclusive(id, async () => {
      const before = this.status.get(id) ?? 'stopped';
      this.setStatus(id, 'backing-up');
      try {
        const proc = this.procs.get(id) ?? null;
        const meta = await this.backups.create(cfg, {
          kind,
          label: kind === 'scheduled' ? tx('Backup programmé') : tx('Backup manuel'),
          note: validateNote(note),
          proc: proc && proc.state === 'running' ? proc : null,
          onProgress: (s, r) => this.progress(id, s, r),
        });
        this.appLine(id, tx('Backup créé ({0} fichiers, empreinte SHA-256 {1}…).', meta.fileCount, meta.sha256.slice(0, 12)));
        await this.applyRetention(id);
        return meta;
      } finally {
        this.setStatus(id, this.isRunning(id) ? (this.procs.get(id)!.state === 'running' ? 'running' : before) : before === 'crashed' ? 'crashed' : 'stopped');
      }
    });
  }

  async verifyBackup(id: string, backupId: string): Promise<BackupVerifyResult> {
    this.get(id);
    return this.backups.verify(await this.backups.get(id, backupId));
  }

  async setBackupNote(id: string, backupId: string, note: string, pinned: boolean): Promise<void> {
    const meta = await this.backups.get(id, backupId);
    meta.note = validateNote(note);
    meta.pinned = !!pinned;
    await this.backups.update(meta);
  }

  async deleteBackup(id: string, backupId: string): Promise<void> {
    await this.backups.remove(await this.backups.get(id, backupId));
  }

  /** Restauration complète : serveur arrêté, backup de l'état actuel avant. */
  async restore(id: string, backupId: string): Promise<BackupMeta> {
    const cfg = this.get(id);
    if (this.isRunning(id)) throw new UserError(tx('Arrête le serveur avant de restaurer un backup.'), tx('Clique sur Arrêter, puis recommence.'));
    const meta = await this.backups.get(id, backupId);
    return this.exclusive(id, async () => {
      this.setStatus(id, 'restoring');
      try {
        this.progress(id, tx('Backup de l\'état actuel'), null);
        let safety: BackupMeta;
        try {
          safety = await this.backups.create(cfg, { kind: 'before-restore', label: tx('Avant restauration'), proc: null, onProgress: (s, r) => this.progress(id, s, r) });
        } catch (e) {
          throw new UserError(tx('Restauration annulée : le backup de l\'état actuel a échoué ({0}).', (e as Error).message), tx('Règle le problème de backup (disque, place libre) puis réessaie. Rien n\'a été modifié.'));
        }
        const restoredCfg = await this.backups.restore(meta, cfg.dir, (s, r) => this.progress(id, s, r));
        // On reprend version/loader/Java/lancement du backup, mais on garde nom, dossier et port actuels.
        cfg.type = restoredCfg.type;
        cfg.mcVersion = restoredCfg.mcVersion;
        cfg.loaderVersion = restoredCfg.loaderVersion;
        cfg.javaMajor = restoredCfg.javaMajor;
        cfg.launch = restoredCfg.launch;
        // Sinon l'app croirait encore les plugins activés (ou désactivés) alors que les fichiers sont ceux du backup.
        cfg.hybrid = restoredCfg.hybrid && /^(arclight|youer)-server\.jar$/.test(restoredCfg.hybrid.jar) ? restoredCfg.hybrid : null;
        cfg.lastPlugins = [];
        cfg.lastReadyAt = undefined;
        await this.refreshReferences(cfg);
        await applyProperties(cfg.dir, secureDefaults(cfg.port, cfg.network));
        await this.refreshWhitelist(cfg);
        await this.save();
        this.appLine(id, tx('Backup du {0} restauré. L\'état précédent a été sauvegardé (« Avant restauration »).', new Date(meta.createdAt).toLocaleString(locale())));
        return safety;
      } finally {
        this.setStatus(id, 'stopped');
      }
    });
  }
}

// ---------------------------------------------------------------------------
// Lancement Forge / NeoForge
// ---------------------------------------------------------------------------
/** Forge/NeoForge écrivent win_args.txt (séparateur ;) ou unix_args.txt (séparateur :) selon le système. */
const ARGS_FILE = process.platform === 'win32' ? 'win_args.txt' : 'unix_args.txt';

async function detectForgeLaunch(cfg: ServerConfig): Promise<LaunchSpec> {
  const candidates =
    cfg.type === 'forge'
      ? [`libraries/net/minecraftforge/forge/${cfg.mcVersion}-${cfg.loaderVersion}/${ARGS_FILE}`]
      : [`libraries/net/neoforged/neoforge/${cfg.loaderVersion}/${ARGS_FILE}`];
  for (const c of candidates) {
    if (await pathExists(path.join(cfg.dir, ...c.split('/')))) return { kind: 'argsfile', argsFile: c };
  }
  // Certaines versions de Forge produisent un jar exécutable à la racine.
  const files = await fsp.readdir(cfg.dir);
  const jar = files.find((f) => /^forge-.*-shim\.jar$/i.test(f)) ?? files.find((f) => /^(forge|neoforge)-[0-9.\-]+\.jar$/i.test(f) && !/installer/i.test(f));
  if (jar) return { kind: 'jar', jar };
  throw new UserError(tx('Impossible de trouver comment lancer ce serveur après l\'installation.'), tx('Cette version du loader n\'est peut-être pas encore prise en charge ; essaie une autre version.'));
}

/** Le fichier de lancement doit être un chemin relatif simple, à l'intérieur du dossier du serveur. */
async function validateLaunch(cfg: ServerConfig): Promise<LaunchSpec> {
  const l = cfg.launch!;
  const rel = l.kind === 'jar' ? l.jar : l.argsFile;
  if (!/^[A-Za-z0-9_.\-/]+$/.test(rel) || rel.includes('..') || rel.startsWith('/')) throw new UserError(tx('Configuration de lancement invalide.'), tx('Recrée le serveur.'));
  const abs = path.join(cfg.dir, ...rel.split('/'));
  if (!isInside(cfg.dir, abs) || !(await pathExists(abs))) throw new UserError(tx('Le fichier de lancement du serveur est introuvable.'), tx('Restaure un backup ou recrée le serveur.'));
  return l;
}

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------
/** Dossiers de contenu acceptés depuis un server pack. */
const PACK_DIRS = new Set(['mods', 'config', 'defaultconfigs', 'kubejs', 'plugins', 'resourcepacks', 'global_packs', 'openloader', 'scripts', 'packmenu']);
/** Jamais copiés : scripts et exécutables. */
const BLOCKED_EXT = /\.(bat|cmd|sh|bash|ps1|psm1|vbs|vbe|wsf|hta|exe|msi|dll|com|scr|pif|cpl|lnk|reg|so(\.\d+)*|dylib|run|appimage|desktop|deb|rpm|py|pl)$/i;

/** Programme reconnu à son contenu, quel que soit son nom : Windows (MZ), Linux (ELF), macOS, script « #! ». */
export async function isProgram(file: string): Promise<boolean> {
  const f = await fsp.open(file, 'r');
  try {
    const b = Buffer.alloc(4);
    const { bytesRead } = await f.read(b, 0, 4, 0);
    const head = b.subarray(0, bytesRead).toString('latin1');
    return head.startsWith('MZ') || head.startsWith('#!') || ['\x7fELF', '\xcf\xfa\xed\xfe', '\xce\xfa\xed\xfe'].includes(head);
  } finally {
    await f.close();
  }
}

/** Dossier contenant level.dat (profondeur 3 max). */
async function findWorldRoot(dir: string, depth = 0): Promise<string | null> {
  if (await pathExists(path.join(dir, 'level.dat'))) return dir;
  if (depth >= 3) return null;
  for (const e of await fsp.readdir(dir, { withFileTypes: true })) {
    if (!e.isDirectory() || e.name.startsWith('__MACOSX')) continue;
    const r = await findWorldRoot(path.join(dir, e.name), depth + 1);
    if (r) return r;
  }
  return null;
}

/** Liste locale du contenu installé, sans appel réseau (pour le diagnostic de crash). */
async function listInstalledLocal(cfg: ServerConfig): Promise<InstalledContent[]> {
  const { jarIdentity } = await import('./content');
  const dir = path.join(cfg.dir, contentDir(cfg.type));
  const names = (await fsp.readdir(dir).catch(() => [] as string[])).filter((n) => /\.jar$/i.test(n)).slice(0, 500);
  const out: InstalledContent[] = [];
  for (const n of names) {
    const ident = await jarIdentity(path.join(dir, n));
    out.push({ file: n, enabled: true, size: 0, sha1: '', modId: ident.id, name: ident.name, projectId: null, title: null, versionNumber: null, side: 'unknown', update: null });
  }
  return out;
}
void ID_RE;

/** Youer : pas de vérification de mise à jour vers l'extérieur, fonction IA désactivée (réimposé à chaque démarrage). */
async function hardenYouer(dir: string): Promise<void> {
  const f = path.join(dir, 'youer-config', 'youer.yml');
  if (!(await pathExists(f))) return;
  try {
    const doc = parseDocument(await fsp.readFile(f, 'utf8'));
    if (doc.errors.length) return;
    doc.setIn(['youer', 'check_update'], false);
    if (doc.hasIn(['deepseek', 'enable'])) doc.setIn(['deepseek', 'enable'], false);
    await writeFileAtomic(f, doc.toString());
  } catch {
    /* fichier illisible : laissé tel quel */
  }
}
void MOVEMENT_COMBAT_HINTS;

/** Étape de démarrage lisible, d'après la console (pour la barre de progression). */
function startupStep(line: string): { step: string; ratio: number | null } | null {
  const pct = /Preparing spawn area: (\d{1,3})%/.exec(line);
  if (pct) return { step: tx('Préparation du monde'), ratio: Math.min(1, Number(pct[1]) / 100) };
  const mods = /Loading (\d+) mods/.exec(line);
  if (mods) return { step: tx('Chargement de {0} mods', mods[1]), ratio: null };
  if (/Preparing level|Preparing start region/.test(line)) return { step: tx('Préparation du monde'), ratio: null };
  if (/Loading libraries|Downloading/i.test(line)) return { step: tx('Préparation des bibliothèques'), ratio: null };
  const plug = /\[([A-Za-z0-9_.-]{2,40})\]:? (?:Loading|Chargement)/.exec(line);
  if (plug) return { step: tx('Chargement des plugins ({0})', plug[1]), ratio: null };
  if (/Starting minecraft server|Starting Minecraft server/.test(line)) return { step: tx('Lancement du serveur'), ratio: null };
  return null;
}

/** Signaux de prudence avant d'installer du code tiers (popularité, activité, stabilité). */
export function riskSignals(v: { title: string; downloads?: number; updated?: string; versionType: string }): string[] {
  const out: string[] = [];
  if (typeof v.downloads === 'number' && v.downloads < 5000) out.push(tx('« {0} » est très peu utilisé ({1} téléchargements) : moins de personnes ont pu repérer un problème.', v.title, v.downloads));
  if (v.updated) {
    const months = (Date.now() - Date.parse(v.updated)) / (30 * 24 * 3600_000);
    if (months > 18) out.push(tx('« {0} » n\'a plus été mis à jour depuis {1} an(s) : il est peut-être abandonné.', v.title, Math.floor(months / 12)));
  }
  if (v.versionType === 'alpha') out.push(tx('« {0} » : version alpha (expérimentale), risque de bugs ou de plantages.', v.title));
  return out;
}
