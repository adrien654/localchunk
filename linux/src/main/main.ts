import { app, BrowserWindow, dialog, Menu, Notification, powerSaveBlocker, safeStorage, session, shell, type IpcMainInvokeEvent } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { pathToFileURL } from 'node:url';
import type { LogLine, ProgressEvent } from '../shared/types';
import { ServerManager } from './core/manager';
import { MetricsSampler } from './core/metrics';
import { backupAppConfigIfUpgraded } from './core/appConfig';
import { PlayitService, type SecretBox } from './core/playit';
import { P2PService } from './p2p/service';
import { secureStorageAvailable } from './core/secureStorage';
import { DiscordPresence } from './core/discordPresence';
import { portableExePath, Updater } from './update/updater';
import { UserError } from './core/errors';
import { isElevated, RESERVED_RAM_MB, totalRamMb } from './core/system';
import { registerIpc } from './ipc';
import { t as tx } from '../shared/i18n';
import { initLang, registerLangSync, saveLang } from './langStore';
import { warnIfUnsandboxed } from './sandboxNotice';

// ---------------------------------------------------------------------------
// Durcissement global (avant tout)
// ---------------------------------------------------------------------------
app.enableSandbox(); // tous les rendus sont sandboxés
app.commandLine.appendSwitch('disable-features', 'HardwareMediaKeyHandling');
Menu.setApplicationMenu(null);
app.setAppUserModelId('local.localchunk.serveur'); // nécessaire aux notifications Windows

// Développement uniquement : données (et verrou d'instance unique) séparées de l'app installée.
if (!app.isPackaged && process.env.MCM_TEST_ROOT) {
  app.setPath('userData', path.join(process.env.MCM_TEST_ROOT, 'electron-userdata'));
}

// Une seule instance : deux instances géreraient les mêmes serveurs en même temps.
// La seconde s'arrête IMMÉDIATEMENT, sans rien initialiser (l'autre fenêtre est mise au premier plan).
const gotLock = app.requestSingleInstanceLock();
if (!gotLock) app.exit(0);

const RENDERER_INDEX = path.join(__dirname, '..', 'renderer', 'index.html');
const RENDERER_URL = pathToFileURL(RENDERER_INDEX).toString();

// Journal interne de l'application (jamais de secret dedans).
let logFile = '';
function log(msg: string): void {
  try {
    if (!logFile) {
      const dir = path.join(app.getPath('userData'), 'logs');
      fs.mkdirSync(dir, { recursive: true });
      logFile = path.join(dir, 'app.log');
      if (fs.existsSync(logFile) && fs.statSync(logFile).size > 5 * 1024 * 1024) fs.renameSync(logFile, `${logFile}.1`);
    }
    fs.appendFileSync(logFile, `${new Date().toISOString()} ${msg.replace(/[\r\n]+/g, ' ')}\n`);
  } catch {
    /* le journal ne doit jamais faire planter l'app */
  }
}

function resolvePaths() {
  // Racine de test (mondes jetables) : uniquement en développement, jamais dans l'app installée.
  const testRoot = !app.isPackaged ? process.env.MCM_TEST_ROOT : undefined;
  if (testRoot) {
    return {
      dataDir: path.join(testRoot, 'data'),
      serversRoot: path.join(testRoot, 'serveurs'),
      backupsRoot: path.join(testRoot, 'backups'),
    };
  }
  const docs = app.getPath('documents');
  return {
    dataDir: app.getPath('userData'),
    serversRoot: path.join(docs, 'Serveurs Minecraft'),
    backupsRoot: path.join(docs, 'Serveurs Minecraft - Backups'),
  };
}

let mainWindow: BrowserWindow | null = null;
let manager: ServerManager;
let elevated = false;
let blockerId: number | null = null;
let quitting = false;
let stopPlayit: (() => Promise<void>) | null = null;
let stopP2P: (() => Promise<void>) | null = null;
let updater: Updater | null = null;
let forceUpdate = false;

/** Mise à jour prête (et automatique, ou demandée) : installée juste avant de quitter. */
async function applyUpdateIfWanted(): Promise<void> {
  if (updater?.isReady() && (forceUpdate || updater.getView().auto)) await updater.apply().catch((e: unknown) => log(`mise à jour impossible : ${String(e)}`));
}

function isTrustedSender(e: IpcMainInvokeEvent): boolean {
  const frame = e.senderFrame;
  return !!frame && !!mainWindow && e.sender === mainWindow.webContents && frame === mainWindow.webContents.mainFrame && frame.url === RENDERER_URL;
}

function send(channel: string, data: unknown): void {
  if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, data);
}

function hardenSession(): void {
  const ses = session.defaultSession;
  // Aucune permission (caméra, micro, notifications, géoloc…).
  ses.setPermissionRequestHandler((_wc, _perm, cb) => cb(false));
  ses.setPermissionCheckHandler(() => false);
  // L'interface ne fait AUCUNE requête réseau : tout passe par le processus principal.
  ses.webRequest.onBeforeRequest((details, cb) => {
    const ok = details.url.startsWith('file://') || details.url.startsWith('devtools://');
    if (!ok) log(`requête réseau bloquée depuis l'interface: ${new URL(details.url).origin}`);
    cb({ cancel: !ok });
  });
}

app.on('web-contents-created', (_e, contents) => {
  contents.on('will-navigate', (ev, url) => {
    if (url !== RENDERER_URL) ev.preventDefault();
  });
  contents.on('will-redirect', (ev) => ev.preventDefault());
  contents.setWindowOpenHandler(() => ({ action: 'deny' }));
  contents.on('will-attach-webview', (ev) => ev.preventDefault());
});

function createWindow(): void {
  mainWindow = new BrowserWindow({
    width: 1280,
    height: 820,
    minWidth: 960,
    minHeight: 600,
    backgroundColor: '#0f1115',
    title: tx('LocalChunk Serveur'),
    show: false,
    webPreferences: {
      preload: path.join(__dirname, '..', 'preload', 'preload.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      nodeIntegrationInWorker: false,
      webSecurity: true,
      allowRunningInsecureContent: false,
      spellcheck: false,
      devTools: !app.isPackaged,
    },
  });
  // Scénario de test (dev) : fenêtre invisible pour ne pas être perturbée par la souris.
  mainWindow.once('ready-to-show', () => (!app.isPackaged && process.env.MCM_DEV_E2E ? undefined : mainWindow?.show()));
  if (!app.isPackaged) {
    // Outils de développement uniquement (jamais dans l'app installée).
    mainWindow.webContents.on('console-message', (e) => log(`[interface] ${e.level}: ${e.message}`));
    mainWindow.webContents.on('preload-error', (_e, p, err) => log(`[preload] ${p}: ${err.message}`));
    const shot = process.env.MCM_SCREENSHOT;
    if (shot) {
      mainWindow.webContents.on('did-finish-load', () => {
        setTimeout(() => {
          void mainWindow?.webContents.capturePage().then((img) => fs.writeFileSync(shot, img.toPNG()));
        }, Number(process.env.MCM_SCREENSHOT_DELAY ?? 2500));
      });
    }
    if (process.env.MCM_DEV_TOUR) {
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      (require('./devTour') as typeof import('./devTour')).runDevTour(mainWindow, process.env.MCM_DEV_TOUR, log);
    }
    if (process.env.MCM_DEV_E2E) {
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      (require('./devE2E') as typeof import('./devE2E')).runDevE2E(mainWindow, process.env.MCM_DEV_E2E, log);
    }
  }
  void mainWindow.loadFile(RENDERER_INDEX);

  // Fermeture de la fenêtre : confirmation, puis arrêt propre de tous les serveurs.
  mainWindow.on('close', (e) => {
    if (quitting) return;
    // Processus vivant, quel que soit l'état affiché (un serveur en plein backup reste allumé).
    const running = manager.list().filter((s) => manager.isRunning(s.id));
    if (running.length === 0 && manager.busyCount() > 0) {
      const stay = dialog.showMessageBoxSync(mainWindow!, {
        type: 'warning',
        title: tx('Fermer LocalChunk Serveur ?'),
        message: tx('Une opération est en cours (backup, installation ou restauration).'),
        detail: tx('Fermer maintenant l\'interrompt et peut laisser un serveur incomplet. Attends qu\'elle se termine si tu peux.'),
        buttons: [tx('Fermer quand même'), tx('Annuler')],
        defaultId: 1,
        cancelId: 1,
        noLink: true,
      });
      if (stay !== 0) e.preventDefault();
      return;
    }
    if (running.length > 0) {
      e.preventDefault();
      const players = running.reduce((a, s) => a + s.players.length, 0);
      const choice = dialog.showMessageBoxSync(mainWindow!, {
        type: 'question',
        title: tx('Fermer LocalChunk Serveur ?'),
        message: tx('{0} serveur(s) en marche : {1}.', running.length, running.map((s) => s.name).join(', ')),
        detail: tx('{0}Les serveurs vont être arrêtés proprement (le monde est sauvegardé) avant la fermeture.', players ? tx('{0} joueur(s) connecté(s) seront déconnectés. ', players) : ''),
        buttons: [tx('Arrêter les serveurs et fermer'), tx('Annuler')],
        defaultId: 1,
        cancelId: 1,
        noLink: true,
      });
      if (choice === 0) void shutdown();
    }
  });

  // Arrêt / déconnexion de Windows : on demande un délai et on arrête proprement.
  mainWindow.on('query-session-end', (e) => {
    if (manager.runningCount() > 0) {
      e.preventDefault();
      void shutdown();
    }
  });
}

async function shutdown(): Promise<void> {
  if (quitting) return;
  quitting = true;
  log('arrêt de l\'application : arrêt propre des serveurs');
  send('app:shutdown', { running: manager.runningCount() });
  // Garde-fou : quoi qu'il arrive, l'application ne reste jamais bloquée en arrière-plan.
  const watchdog = setTimeout(() => {
    log('arrêt : délai maximum dépassé (3 min), fermeture forcée de l\'application');
    app.exit(1);
  }, 180_000);
  try {
    await manager.stopAll();
    await stopPlayit?.();
    await stopP2P?.();
    await applyUpdateIfWanted();
  } finally {
    clearTimeout(watchdog);
    app.exit(0);
  }
}

function updatePowerBlocker(running: number): void {
  // Pas de mise en veille tant qu'au moins un serveur tourne (l'écran peut s'éteindre).
  if (running > 0 && blockerId === null) {
    blockerId = powerSaveBlocker.start('prevent-app-suspension');
    log('mise en veille bloquée');
  } else if (running === 0 && blockerId !== null) {
    powerSaveBlocker.stop(blockerId);
    blockerId = null;
    log('mise en veille autorisée');
  }
}

app.on('second-instance', () => {
  if (mainWindow) {
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.focus();
  }
});

app.on('before-quit', (e) => {
  if (!quitting && manager && manager.runningCount() > 0) {
    e.preventDefault();
    void shutdown();
  }
});

app.on('window-all-closed', () => {
  app.quit();
  // Filet de sécurité : si quelque chose retient la fermeture, on sort quand même.
  setTimeout(() => {
    log('fermeture retenue plus de 15 s : sortie forcée');
    app.exit(0);
  }, 15_000).unref();
});

app.whenReady().then(startApp).catch((e: unknown) => {
  // Démarrage raté : jamais d'application invisible qui reste en mémoire.
  log(`échec du démarrage : ${e instanceof Error ? `${e.name}: ${e.message}` : String(e)}`);
  dialog.showErrorBox(tx('LocalChunk Serveur n\'a pas pu démarrer'), tx('{0}\n\nRelance l\'application. Si ça recommence, le détail est dans le journal :\n{1}', e instanceof Error ? e.message : String(e), logFile || tx('dossier de l\'application › logs')));
  app.exit(1);
});

async function startApp(): Promise<void> {
  if (!gotLock) return;
  const t0 = Date.now();
  log(`démarrage v${app.getVersion()}`);
  log(`langue : ${initLang()}`);
  registerLangSync();
  hardenSession();
  const paths = resolvePaths();
  // Clé playit : chiffrée par Windows (DPAPI via safeStorage), jamais envoyée à l'interface ni écrite dans les logs.
  const secretFile = path.join(paths.dataDir, 'playit', 'secret.bin');
  const box: SecretBox = {
    async save(secret) {
      if (!secureStorageAvailable()) throw new UserError(tx('Le chiffrement Windows n\'est pas disponible : la clé playit ne peut pas être enregistrée.'), tx('Redémarre ton PC puis réessaie.'));
      fs.mkdirSync(path.dirname(secretFile), { recursive: true });
      fs.writeFileSync(`${secretFile}.tmp`, safeStorage.encryptString(secret));
      fs.renameSync(`${secretFile}.tmp`, secretFile);
    },
    async load() {
      if (!fs.existsSync(secretFile) || !secureStorageAvailable()) return null;
      return safeStorage.decryptString(fs.readFileSync(secretFile));
    },
    async clear() {
      fs.rmSync(secretFile, { force: true });
    },
  };
  let playit: PlayitService;
  manager = new ServerManager(paths, {
    trash: (p) => shell.trashItem(p),
    log,
    playitLinked: () => playit.getView().linked,
    // Webhooks Discord : chiffrés par le système dans servers.json (et donc dans les sauvegardes de configuration).
    seal: (s) => (secureStorageAvailable() ? safeStorage.encryptString(s).toString('base64') : null),
    unseal: (s) => (secureStorageAvailable() ? safeStorage.decryptString(Buffer.from(s, 'base64')) : null),
  });
  playit = new PlayitService(path.join(paths.dataDir, 'playit'), box, () => manager.playitPorts(), log);
  stopPlayit = () => playit.stop();
  // LocalChunk P2P. Graine d'identité + code chiffrés par Windows (DPAPI).
  const p2p = new P2PService(
    path.join(paths.dataDir, 'p2p'),
    {
      encrypt: (t) => {
        if (secureStorageAvailable()) return safeStorage.encryptString(t);
        // Linux: a missing keyring must not downgrade encryption.
        // Fail closed: no persistent identity without a real keyring.
        throw new UserError(tx('Trousseau sécurisé indisponible.'), tx('Active le trousseau de clés du système.'));
      },
      decrypt: (b) => {
        if (!secureStorageAvailable()) throw new UserError(tx('Trousseau sécurisé indisponible.'), tx('Active le trousseau de clés du système.'));
        return b.subarray(0, 9).toString('latin1') === 'LCPLAIN1:' ? b.subarray(9).toString('utf8') : safeStorage.decryptString(b);
      },
    },
    log,
  );
  stopP2P = () => p2p.stopAll();
  updater = new Updater({ app: 'serveur', current: app.getVersion(), dataDir: paths.dataDir, log, portableExe: portableExePath() });
  const up = updater;
  const presence = new DiscordPresence(paths.dataDir, log);
  up.on('changed', (v: unknown) => send('update:changed', v));

  // Démarrage rapide : la fenêtre se charge PENDANT l'initialisation. Toute requête de l'interface
  // attend « ready » (donc rien ne se passe avant le contrôle administrateur ni le chargement des serveurs).
  const ready = (async () => {
    const [isAdmin] = await Promise.all([isElevated(), playit.init(), manager.load()]);
    elevated = isAdmin;
    if (elevated) {
      log('lancement refusé : droits administrateur');
      dialog.showErrorBox(
        tx('Lancé en administrateur'),
        tx('Pour ta sécurité, LocalChunk refuse de fonctionner avec les droits administrateur : les serveurs (et les mods) auraient alors un accès total à ton PC.\n\nFerme-le et relance-le normalement (sans « Exécuter en tant qu\'administrateur »).'),
      );
      app.exit(1);
      await new Promise(() => undefined); // ne rend jamais la main
    }
    // Mise à jour : la config est sauvegardée AVANT toute action de l'utilisateur (quelques Ko, rapide).
    try {
      const saved = await backupAppConfigIfUpgraded(paths.dataDir, manager.settings.backupsRoot, app.getVersion());
      if (saved) log(`configuration de l'application sauvegardée avant mise à jour : ${saved}`);
    } catch (e) {
      log(`sauvegarde de configuration avant mise à jour impossible : ${String(e)}`);
    }
  })();

  void ready.then(() => warnIfUnsandboxed(log), () => undefined);

  const metrics = new MetricsSampler(() => manager.runningPids());
  registerIpc(manager, {
    setLang: (l) => {
      saveLang(l);
    },
    isTrustedSender,
    log,
    metrics: () => metrics.getHistory(),
    playit,
    p2p,
    ready,
    updater: up,
    presence,
    installUpdate: async () => {
      if (!up.isReady()) return false;
      forceUpdate = true;
      // Serveurs allumés : arrêt propre d'abord (le monde est sauvegardé), puis installation.
      if (manager.runningCount() > 0) void shutdown();
      else {
        await applyUpdateIfWanted();
        app.exit(0);
      }
      return true;
    },
    window: () => mainWindow,
    appInfo: async () => ({
      version: app.getVersion(),
      totalRamMb: totalRamMb(),
      reservedRamMb: RESERVED_RAM_MB,
      serversRoot: manager.paths.serversRoot,
      backupsRoot: manager.settings.backupsRoot,
      elevated,
      settings: manager.settings,
      platform: process.platform,
    }),
  });
  createWindow();
  await ready;
  log(`application prête en ${Date.now() - t0} ms`);

  manager.startScheduler();
  app.on('will-quit', () => manager.stopScheduler());

  // Les lignes de console sont regroupées toutes les 100 ms pour ne pas saturer l'interface.
  let pending: LogLine[] = [];
  setInterval(() => {
    if (pending.length) {
      send('server:lines', pending);
      pending = [];
    }
  }, 100);
  // Hôte P2P : actif seulement quand le serveur est allumé (« Done ») en mode P2P.
  const syncP2P = () => {
    for (const s of manager.list()) {
      const want = manager.wantsP2P(s.id);
      if (want && !p2p.isRunning(s.id)) void p2p.start(s.id, s.port, s.name);
      else if (!want && p2p.isRunning(s.id)) void p2p.stop(s.id);
    }
  };
  manager.on('line', (l: LogLine) => pending.push(l));
  manager.on('changed', () => send('servers:changed', null));
  manager.on('changed', syncP2P);
  // Serveur supprimé : son identité P2P (et son code) disparaissent aussi.
  let lastCount = manager.list().length;
  void p2p.prune(new Set(manager.list().map((s) => s.id)));
  manager.on('changed', () => {
    const ids = manager.list().map((s) => s.id);
    if (ids.length < lastCount) void p2p.prune(new Set(ids));
    lastCount = ids.length;
  });
  p2p.on('changed', (id: string) => send('p2p:changed', id));
  manager.on('progress', (p: ProgressEvent) => send('server:progress', p));
  manager.on('running-count', (n: number) => {
    updatePowerBlocker(n);
    playit.setWanted(manager.playitWanted());
  });
  manager.on('changed', () => {
    playit.setWanted(manager.playitWanted());
    playit.checkTunnels(); // un serveur a pu quitter le mode playit : son tunnel est fermé tout de suite
  });
  playit.on('changed', (v: unknown) => send('playit:changed', v));
  manager.on('alert', (a: unknown) => send('anticheat:alert', a));
  // Notifications Windows (désactivables dans les Paramètres). Clic = l'application revient au premier plan.
  manager.on('notify', (n: { title: string; body: string }) => {
    if (!Notification.isSupported()) return;
    const notif = new Notification({ title: n.title.slice(0, 100), body: n.body.slice(0, 300), silent: false });
    notif.on('click', () => {
      if (mainWindow) {
        if (mainWindow.isMinimized()) mainWindow.restore();
        mainWindow.show();
        mainWindow.focus();
      }
    });
    notif.show();
  });
  app.on('will-quit', () => void playit.stop());
  app.on('will-quit', () => void p2p.stopAll());
  metrics.on('sample', (s: unknown) => send('metrics:sample', s));
  app.on('will-quit', () => metrics.stop());

  // Mesures CPU/RAM (script PowerShell) : lancées après l'affichage, pas pendant.
  setTimeout(() => metrics.start(), 1500);
  up.start();
  presence.start();
  app.on('will-quit', () => presence.stop());
  // Fermeture sans serveur allumé : la mise à jour prête est installée à ce moment-là.
  let updating = false;
  app.on('will-quit', (e) => {
    if (updating || !up.isReady() || !(forceUpdate || up.getView().auto)) return;
    e.preventDefault();
    updating = true;
    void applyUpdateIfWanted().finally(() => app.exit(0));
  });
}
