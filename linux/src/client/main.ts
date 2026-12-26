/**
 * LocalChunk Client — rejoindre un serveur LocalChunk en P2P (code « XXXX-XXXX » ou lien localchunk://).
 * Même durcissement que l'app serveur : rendu sandboxé, IPC en liste blanche validé, aucune requête
 * réseau depuis l'interface, navigation bloquée.
 */
import { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, safeStorage, session, shell, type IpcMainInvokeEvent } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { randomBytes, randomUUID } from 'node:crypto';
import { pathToFileURL } from 'node:url';
import { z } from 'zod';
import type { P2PGuest as GuestT, GuestView } from '../main/p2p/guest';
import { cleanName, parseInvite, type Invite } from '../main/p2p/protocol';
import { DiscordPresence } from '../main/core/discordPresence';
import { secureStorageAvailable } from '../main/core/secureStorage';
import { portableExePath, Updater } from '../main/update/updater';
import { COPYRIGHT, MOJANG_DISCLAIMER, PROJECT_URL, LICENSE_NAME } from '../shared/project';
import { LANGS, t } from '../shared/i18n';
import { initLang, registerLangSync, saveLang } from '../main/langStore';
import { warnIfUnsandboxed } from '../main/sandboxNotice';

app.enableSandbox();
Menu.setApplicationMenu(null);
app.setAppUserModelId('local.localchunk.client');
if (!app.isPackaged && process.env.LC_CLIENT_TEST_ROOT) app.setPath('userData', process.env.LC_CLIENT_TEST_ROOT);

const gotLock = app.requestSingleInstanceLock();
if (!gotLock) app.exit(0);

const RENDERER_INDEX = path.join(__dirname, '..', 'client-renderer', 'index.html');
const RENDERER_URL = pathToFileURL(RENDERER_INDEX).toString();
let win: BrowserWindow | null = null;
let guest: GuestT | null = null;
let pendingInvite: Invite | null = null;
let updater: Updater | null = null;
let forceUpdate = false;
let presence: DiscordPresence | null = null;

// ---------------------------------------------------------------------------
// Journal (jamais de code ni de clé dedans)
// ---------------------------------------------------------------------------
let logFile = '';
function log(msg: string): void {
  try {
    if (!logFile) {
      const dir = path.join(app.getPath('userData'), 'logs');
      fs.mkdirSync(dir, { recursive: true });
      logFile = path.join(dir, 'client.log');
      if (fs.existsSync(logFile) && fs.statSync(logFile).size > 2 * 1024 * 1024) fs.renameSync(logFile, `${logFile}.1`);
    }
    fs.appendFileSync(logFile, `${new Date().toISOString()} ${msg.replace(/[\r\n]+/g, ' ')}\n`);
  } catch {
    /* jamais bloquant */
  }
}

// ---------------------------------------------------------------------------
// Configuration : serveurs enregistrés. Codes et graine d'identité chiffrés par Windows (DPAPI).
// ---------------------------------------------------------------------------
interface SavedServer {
  id: string;
  name: string;
  serverKey: string;
  code: string; // chiffré (base64) sur disque
  lastJoin: string | null;
}
interface ClientConfig {
  playerName: string;
  identity: string; // chiffré (base64)
  servers: SavedServer[];
}

const cfgFile = () => path.join(app.getPath('userData'), 'client.json');
// Codes et identité chiffrés par le système (Windows : DPAPI ; Linux : trousseau du bureau). Linux sans
// trousseau : stockés tels quels dans client.json, lisible par toi seul (mode 600).
const enc = (value: string) => secureStorageAvailable() ? safeStorage.encryptString(value).toString('base64') : '';
const dec = (value: string) => {
  try {
    if (!value || !secureStorageAvailable()) return '';
    // Legacy Linux plaintext is read only for migration into a real keyring.
    if (process.platform === 'linux' && value.startsWith('plain:')) return value.slice(6);
    return safeStorage.decryptString(Buffer.from(value, 'base64'));
  } catch { return ''; }
};

function loadCfg(): ClientConfig {
  try {
    const c = JSON.parse(fs.readFileSync(cfgFile(), 'utf8')) as Partial<ClientConfig>;
    return {
      playerName: cleanName(c.playerName) ?? '',
      identity: typeof c.identity === 'string' ? c.identity : '',
      servers: Array.isArray(c.servers) ? c.servers.filter((s) => s && /^[0-9a-f]{64}$/.test(s.serverKey) && typeof s.id === 'string' && typeof s.code === 'string').slice(0, 50) : [],
    };
  } catch {
    return { playerName: '', identity: '', servers: [] };
  }
}
let cfg: ClientConfig;
function saveCfg(): void {
  // Without a secure storage provider, never write legacy/plaintext credentials.
  if (!secureStorageAvailable()) throw new ClientError(t('Stockage sécurisé indisponible.'), t('Les modifications ne seront pas enregistrées tant que le trousseau est indisponible.'));
  if (process.platform === 'linux') {
    if (cfg.identity.startsWith('plain:')) cfg.identity = enc(dec(cfg.identity));
    for (const server of cfg.servers) if (server.code.startsWith('plain:')) server.code = enc(dec(server.code));
  }
  fs.mkdirSync(path.dirname(cfgFile()), { recursive: true });
  const tmp = `${cfgFile()}.${randomBytes(8).toString('hex')}.tmp`;
  try {
    fs.writeFileSync(tmp, JSON.stringify(cfg, null, 2), { mode: 0o600, flag: 'wx' });
    fs.renameSync(tmp, cfgFile());
  } finally { fs.rmSync(tmp, { force: true }); }
}

async function getGuest(): Promise<GuestT> {
  if (guest) return guest;
  // Chargé à la demande : la fenêtre s'affiche sans attendre le module réseau.
  const { P2PGuest } = await import('../main/p2p/guest');
  let seed = dec(cfg.identity);
  if (!/^[0-9a-f]{64}$/.test(seed)) {
    seed = randomBytes(32).toString('hex');
    cfg.identity = enc(seed);
    if (cfg.identity) saveCfg();
  }
  guest = new P2PGuest(cfg.playerName || null, log, Buffer.from(seed, 'hex'));
  guest.on('changed', (v: GuestView) => send('client:changed', v));
  return guest;
}

// ---------------------------------------------------------------------------
// Fenêtre et durcissement
// ---------------------------------------------------------------------------
function send(channel: string, data: unknown): void {
  if (win && !win.isDestroyed()) win.webContents.send(channel, data);
}

function isTrusted(e: IpcMainInvokeEvent): boolean {
  const f = e.senderFrame;
  return !!f && !!win && e.sender === win.webContents && f === win.webContents.mainFrame && f.url === RENDERER_URL;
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
  win = new BrowserWindow({
    width: 980,
    height: 680,
    minWidth: 760,
    minHeight: 520,
    backgroundColor: '#1d2027',
    title: t('LocalChunk Client'),
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      webSecurity: true,
      spellcheck: false,
      devTools: !app.isPackaged,
    },
  });
  win.once('ready-to-show', () => win?.show());
  const shot = !app.isPackaged ? process.env.LC_SCREENSHOT : undefined;
  if (shot) {
    win.webContents.on('did-finish-load', () => setTimeout(() => void win?.webContents.capturePage().then((img) => fs.writeFileSync(shot, img.toPNG())), 1500));
  }
  void win.loadFile(RENDERER_INDEX);
}

/** Lien localchunk:// reçu (1er lancement ou instance déjà ouverte) : pré-remplit le formulaire, sans connecter tout seul. */
function handleArgv(argv: string[]): void {
  // Deuxième lancement, avec ou sans lien : la fenêtre déjà ouverte revient au premier plan.
  if (win) {
    if (win.isMinimized()) win.restore();
    win.focus();
  }
  const raw = argv.find((a) => a.toLowerCase().startsWith('localchunk://'));
  if (!raw) return;
  const inv = parseInvite(raw);
  if (!inv) return log('lien d\'invitation invalide ignoré');
  pendingInvite = inv;
  send('client:invite', inv);
}

app.on('second-instance', (_e, argv) => handleArgv(argv));

// ---------------------------------------------------------------------------
// IPC : liste blanche, schémas stricts
// ---------------------------------------------------------------------------
const id = z.string().uuid();
const schemas = {
  'app:setLang': z.strictObject({ lang: z.enum(LANGS) }),
  'client:state': z.undefined(),
  'client:join': z.strictObject({ input: z.string().min(1).max(400), save: z.boolean() }),
  'client:joinSaved': z.strictObject({ id }),
  'client:leave': z.undefined(),
  'client:probe': z.undefined(),
  'client:forget': z.strictObject({ id }),
  'client:setName': z.strictObject({ name: z.string().max(40) }),
  'update:state': z.undefined(),
  'update:check': z.undefined(),
  'update:install': z.undefined(),
  'update:setAuto': z.strictObject({ on: z.boolean() }),
  'presence:get': z.undefined(),
  'presence:set': z.strictObject({ on: z.boolean() }),
  'app:openNotices': z.undefined(),
  'app:openProject': z.undefined(),
  'app:openReleases': z.undefined(),
  'client:copy': z.strictObject({ text: z.string().min(1).max(100).regex(/^[A-Za-z0-9.:\-]+$/) }),
} as const;
type Ch = keyof typeof schemas;

class ClientError extends Error {
  constructor(message: string, readonly hint: string) {
    super(message);
  }
}

function handle<C extends Ch>(ch: C, fn: (p: z.infer<(typeof schemas)[C]>) => unknown): void {
  ipcMain.handle(ch, async (e, raw) => {
    if (!isTrusted(e)) return { ok: false, error: { message: t('Requête refusée.'), hint: '' } };
    const parsed = schemas[ch].safeParse(raw);
    if (!parsed.success) return { ok: false, error: { message: t('Requête invalide.'), hint: '' } };
    try {
      return { ok: true, data: await fn(parsed.data as never) };
    } catch (err) {
      const x = err as { message?: string; hint?: string };
      const known = err instanceof ClientError || (typeof x.hint === 'string' && typeof x.message === 'string');
      if (!known) log(`erreur ${ch}: ${String(err)}`);
      return { ok: false, error: known ? { message: x.message!, hint: x.hint! } : { message: t('Une erreur inattendue est survenue.'), hint: t('Réessaie.') } };
    }
  });
}

const publicServers = () => cfg.servers.map(({ code: _c, ...s }) => s);

async function joinWith(code: string, serverKey: string | null, name: string | null, save: boolean): Promise<GuestView> {
  if (save && !secureStorageAvailable()) throw new ClientError(t('Stockage sécurisé indisponible.'), t('Active le trousseau de clés ou rejoins sans enregistrer le serveur.'));
  const g = await getGuest();
  const v = await g.join(code, serverKey);
  if (save && v.serverKey) {
    const existing = cfg.servers.find((s) => s.serverKey === v.serverKey);
    const entry: SavedServer = existing ?? { id: randomUUID(), name: '', serverKey: v.serverKey, code: '', lastJoin: null };
    entry.name = cleanName(v.serverName) ?? cleanName(name) ?? t('Serveur {0}', v.serverShort);
    entry.code = enc(code);
    entry.lastJoin = new Date().toISOString();
    if (!existing) cfg.servers.unshift(entry);
    saveCfg();
  }
  return v;
}

function registerIpc(): void {
  handle('app:setLang', (p) => {
    saveLang(p.lang);
  });
  handle('client:state', async () => {
    const inv = pendingInvite;
    pendingInvite = null;
    return { view: guest?.getView() ?? null, servers: publicServers(), playerName: cfg.playerName, invite: inv, version: app.getVersion(), license: `${COPYRIGHT} · ${LICENSE_NAME}`, disclaimer: t(MOJANG_DISCLAIMER), hasProject: !!PROJECT_URL };
  });
  handle('client:join', async (p) => {
    const inv = parseInvite(p.input);
    if (!inv) throw new ClientError(t('Code ou lien invalide.'), t('Un code ressemble à « AB12-CD34 ».'));
    // Serveur déjà enregistré avec ce code : on réutilise son identité épinglée (pas de recherche).
    const pinned = inv.serverKey ?? cfg.servers.find((s) => dec(s.code) === inv.code)?.serverKey ?? null;
    return joinWith(inv.code, pinned, inv.name, p.save);
  });
  handle('client:joinSaved', async (p) => {
    const s = cfg.servers.find((x) => x.id === p.id);
    if (!s) throw new ClientError(t('Serveur introuvable.'), '');
    const code = dec(s.code);
    if (!code) throw new ClientError(t('Code enregistré illisible.'), t('Oublie ce serveur et rejoins-le à nouveau avec son code.'));
    try {
      return await joinWith(code, s.serverKey, s.name, true);
    } catch (e) {
      const x = e as { message?: string; hint?: string };
      throw new ClientError(x.message ?? t('Connexion impossible.'), t('Si l\'hôte a généré un nouveau code, l\'ancien ne marche plus : demande-lui le nouveau et entre-le dans « Rejoindre ». Sinon, vérifie que son serveur est allumé.'));
    }
  });
  handle('client:probe', async () => {
    if (!guest) throw new ClientError(t('Pas connecté.'), '');
    return guest.probe();
  });
  handle('client:leave', async () => {
    await guest?.leave();
    return null;
  });
  handle('client:forget', async (p) => {
    cfg.servers = cfg.servers.filter((s) => s.id !== p.id);
    saveCfg();
    return publicServers();
  });
  handle('client:setName', async (p) => {
    const name = cleanName(p.name) ?? '';
    if (name === cfg.playerName) return name; // inchangé : la connexion P2P déjà préparée est gardée
    cfg.playerName = name;
    if (secureStorageAvailable()) saveCfg(); // sans trousseau (Linux), le nom vaut pour cette session
    if (guest && guest.getView().state !== 'connected') {
      await guest.destroy();
      guest = null;
    }
    return cfg.playerName;
  });
  handle('client:copy', (p) => clipboard.writeText(p.text));
  handle('update:state', () => updater!.getView());
  handle('update:check', () => updater!.check(true));
  handle('update:setAuto', (p) => updater!.setAuto(p.on));
  handle('presence:get', () => ({ on: presence!.isOn() }));
  handle('presence:set', (p) => presence!.setOn(p.on));
  handle('update:install', async () => {
    if (!updater!.isReady()) return false;
    forceUpdate = true;
    win?.close(); // déconnexion propre puis installation (voir will-quit)
    return true;
  });
  handle('app:openNotices', async () => {
    const f = [path.join(process.resourcesPath, 'THIRD_PARTY_NOTICES.txt'), path.join(__dirname, '..', '..', 'THIRD_PARTY_NOTICES.txt')].find((x) => fs.existsSync(x));
    if (f) await shell.openPath(f);
  });
  handle('app:openReleases', async () => {
    if (/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(PROJECT_URL)) await shell.openExternal(`${PROJECT_URL}/releases/latest`);
  });
  handle('app:openProject', async () => {
    if (/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(PROJECT_URL)) await shell.openExternal(PROJECT_URL);
  });
}

async function start(): Promise<void> {
  if (!gotLock) return;
  const ses = session.defaultSession;
  ses.setPermissionRequestHandler((_wc, _p, cb) => cb(false));
  ses.setPermissionCheckHandler(() => false);
  ses.webRequest.onBeforeRequest((d, cb) => cb({ cancel: !(d.url.startsWith('file://') || d.url.startsWith('devtools://')) }));
  initLang();
  registerLangSync();
  cfg = loadCfg();
  // Migrate explicit legacy plaintext immediately if a real keyring is available.
  if (process.platform === 'linux' && secureStorageAvailable() && (cfg.identity.startsWith('plain:') || cfg.servers.some(s => s.code.startsWith('plain:')))) saveCfg();
  updater = new Updater({ app: 'client', current: app.getVersion(), dataDir: app.getPath('userData'), log, portableExe: portableExePath() });
  updater.on('changed', (v: unknown) => send('update:changed', v));
  updater.start();
  presence = new DiscordPresence(app.getPath('userData'), log);
  presence.start();
  registerIpc();
  createWindow();
  warnIfUnsandboxed(log);
  handleArgv(process.argv);
  // Préchauffage du réseau P2P après l'affichage : « Rejoindre » sera plus rapide.
  setTimeout(() => void getGuest().then((g) => g.warmup()).then(() => log('réseau P2P prêt'), (e: unknown) => log(`réseau P2P indisponible : ${String(e)}`)), 800);
  log(`client démarré v${app.getVersion()} (fenêtre en ${Math.round(performance.now())} ms après lancement)`);
}

app.on('window-all-closed', () => {
  void (async () => {
    await guest?.destroy().catch(() => undefined);
    // Mise à jour prête (automatique ou demandée) : installée à la fermeture.
    if (updater?.isReady() && (forceUpdate || updater.getView().auto)) await updater.apply().catch((e: unknown) => log(`mise à jour impossible : ${String(e)}`));
    app.exit(0);
  })();
  setTimeout(() => app.exit(0), 15000).unref();
});

app.whenReady().then(start).catch((e: unknown) => {
  log(`échec du démarrage : ${String(e)}`);
  dialog.showErrorBox(t('LocalChunk Client n\'a pas pu démarrer'), String(e));
  app.exit(1);
});
