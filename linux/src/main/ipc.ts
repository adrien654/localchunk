import { clipboard, dialog, ipcMain, nativeImage, shell, type BrowserWindow, type IpcMainInvokeEvent, type OpenDialogOptions } from 'electron';
import { z } from 'zod';
import * as path from 'node:path';
import type { AppInfo, IpcResult } from '../shared/types';
import { SERVER_TYPES } from '../shared/types';
import { INVOKE_CHANNELS, type InvokeChannel } from '../shared/ipc';
import { UserError, describeForLog, toUserFacing } from './core/errors';
import type { ServerManager } from './core/manager';
import type { PlayitService } from './core/playit';
import type { P2PService } from './p2p/service';
import type { DiscordPresence } from './core/discordPresence';
import type { Updater } from './update/updater';
import { PROJECT_URL } from '../shared/project';
import * as fsSync from 'node:fs';
import * as pathMod from 'node:path';
import { listLoaderVersions, listMcVersions } from './core/versions';
import { LANGS, t, type Lang } from '../shared/i18n';

// Schémas stricts : toute propriété inconnue ou mal typée est refusée.
const id = z.string().regex(/^[a-f0-9-]{36}$/);
const backupId = z.string().regex(/^[0-9TZ-]{15,30}-[a-f0-9]{6}$/);
const version = z.string().regex(/^[0-9A-Za-z][0-9A-Za-z.+\-_]{0,63}$/);
const serverType = z.enum(SERVER_TYPES as unknown as [string, ...string[]]);
const name = z.string().min(1).max(40);
const note = z.string().max(500);
const contentKindSchema = z.enum(['mod', 'plugin']).optional();

const schemas = {
  'app:info': z.undefined(),
  'app:setLang': z.strictObject({ lang: z.enum(LANGS) }),
  'app:openEula': z.undefined(),
  'versions:mc': z.strictObject({ type: serverType }),
  'versions:loaders': z.strictObject({ type: serverType, mc: version }),
  'install:preview': z.strictObject({ type: serverType, mc: version, loader: version.nullable() }),
  'servers:list': z.undefined(),
  'servers:create': z.strictObject({
    name,
    type: serverType,
    mcVersion: version,
    loaderVersion: version.nullable(),
    ramMb: z.number().int().min(512).max(1024 * 1024),
    acceptEula: z.boolean(),
    discordWebhook: z.string().max(300).nullable().optional(),
  }),
  'servers:rename': z.strictObject({ id, name }),
  'servers:setRam': z.strictObject({ id, ramMb: z.number().int().min(512).max(1024 * 1024) }),
  'servers:duplicate': z.strictObject({ id, name }),
  'servers:delete': z.strictObject({ id, confirmName: z.string().max(40) }),
  'server:start': z.strictObject({ id, force: z.boolean() }),
  'server:stop': z.strictObject({ id }),
  'server:restart': z.strictObject({ id }),
  'server:killOrphan': z.strictObject({ id }),
  'server:command': z.strictObject({ id, command: z.string().max(1000) }),
  'server:logs': z.strictObject({ id }),
  'server:openFolder': z.strictObject({ id }),
  'backups:list': z.strictObject({ id }),
  'backups:create': z.strictObject({ id, note }),
  'backups:verify': z.strictObject({ id, backupId }),
  'backups:update': z.strictObject({ id, backupId, note, pinned: z.boolean() }),
  'backups:delete': z.strictObject({ id, backupId }),
  'backups:restore': z.strictObject({ id, backupId }),
  'backups:openFolder': z.undefined(),
  'metrics:history': z.undefined(),
  'network:info': z.undefined(),
  'servers:setNetwork': z.strictObject({ id, mode: z.enum(['localhost', 'lan', 'playit', 'p2p']) }),
  'servers:setWhitelist': z.strictObject({ id, enabled: z.boolean() }),
  'settings:chooseBackupsRoot': z.undefined(),
  'settings:setPlayit': z.strictObject({ enabled: z.boolean() }),
  // Copie dans le presse-papiers : texte court sur une ligne (adresse du serveur).
  'playit:state': z.undefined(),
  'playit:link': z.undefined(),
  'playit:cancelLink': z.undefined(),
  'playit:unlink': z.undefined(),
  'playit:retry': z.undefined(),
  'playit:openAccount': z.undefined(),
  'players:list': z.strictObject({ id }),
  'players:action': z.strictObject({ id, action: z.enum(['whitelist-add', 'whitelist-remove', 'op', 'deop', 'kick', 'ban', 'pardon']), name: z.string().max(16), reason: z.string().max(100) }),
  'files:list': z.strictObject({ id, rel: z.string().max(1024) }),
  'files:read': z.strictObject({ id, rel: z.string().max(1024) }),
  'files:write': z.strictObject({ id, rel: z.string().max(1024), content: z.string().max(1024 * 1024) }),
  'props:get': z.strictObject({ id }),
  'props:set': z.strictObject({ id, values: z.record(z.string().max(64), z.string().max(200)) }),
  'servers:setPort': z.strictObject({ id, port: z.number().int().min(1024).max(65535) }),
  'servers:chooseIcon': z.strictObject({ id }),
  'settings:setRetention': z.strictObject({ count: z.number().int().min(1).max(200) }),
  'import:map': z.strictObject({ id }),
  'import:pack': z.strictObject({ id }),
  'deploy:list': z.strictObject({ id }),
  'deploy:note': z.strictObject({ id, depId: z.string().regex(/^[a-f0-9]{12}$/), note }),
  'deploy:rollback': z.strictObject({ id, depId: z.string().regex(/^[a-f0-9]{12}$/) }),
  'backups:restorePartial': z.strictObject({ id, backupId, parts: z.array(z.enum(['world', 'mods', 'configs'])).min(1).max(3) }),
  'content:search': z.strictObject({ id, query: z.string().max(100), offset: z.number().int().min(0).max(1000), kind: contentKindSchema }),
  'content:plan': z.strictObject({ id, projectId: z.string().regex(/^[A-Za-z0-9_-]{2,64}$/), kind: contentKindSchema }),
  'content:install': z.strictObject({ id, projectId: z.string().regex(/^[A-Za-z0-9_-]{2,64}$/), kind: contentKindSchema }),
  'content:list': z.strictObject({ id, updates: z.boolean(), kind: contentKindSchema }),
  'content:update': z.strictObject({ id, file: z.string().max(140), kind: contentKindSchema }),
  'content:remove': z.strictObject({ id, file: z.string().max(140), kind: contentKindSchema }),
  'content:toggle': z.strictObject({ id, file: z.string().max(140), enable: z.boolean(), kind: contentKindSchema }),
  'hybrid:options': z.strictObject({ id }),
  'hybrid:test': z.strictObject({ id, key: z.string().regex(/^(arclight|youer):[0-9A-Za-z.+-]{1,60}$/) }),
  'hybrid:apply': z.strictObject({ id, key: z.string().regex(/^(arclight|youer):[0-9A-Za-z.+-]{1,60}$/) }),
  'hybrid:disable': z.strictObject({ id }),
  'ac:installAlt': z.strictObject({ id, which: z.enum(['grim-fabric', 'ledger']) }),
  'security:resolve': z.strictObject({ id, alertId: z.string().regex(/^[a-f0-9]{8}$/), decision: z.enum(['trust', 'revert']) }),
  'settings:setNotifications': z.strictObject({ enabled: z.boolean() }),
  'presence:get': z.undefined(),
  'presence:set': z.strictObject({ on: z.boolean() }),
  'version:change': z.strictObject({ id, type: serverType, mc: version, loader: version.nullable() }),
  'ac:status': z.strictObject({ id }),
  'ac:xray': z.strictObject({ id, mode: z.union([z.literal(0), z.literal(1), z.literal(2)]) }),
  'ac:installGrim': z.strictObject({ id }),
  'ac:installCoreProtect': z.strictObject({ id }),
  'ac:grimMode': z.strictObject({ id, mode: z.enum(['alert', 'kick', 'ban']), threshold: z.number().int().min(5).max(1000) }),
  'ac:co': z.strictObject({ id, action: z.enum(['lookup', 'rollback']), user: z.string().max(16).optional(), time: z.string().max(6), radius: z.string().max(7).optional() }),
  'ac:clearAlerts': z.strictObject({ id }),
  'ac:protections': z.strictObject({ id }),
  'update:state': z.undefined(),
  'update:check': z.undefined(),
  'update:install': z.undefined(),
  'update:setAuto': z.strictObject({ on: z.boolean() }),
  'app:openNotices': z.undefined(),
  'app:openProject': z.undefined(),
  'app:openReleases': z.undefined(),
  'p2p:info': z.strictObject({ id }),
  'p2p:regenerate': z.strictObject({ id }),
  'p2p:kick': z.strictObject({ id, key: z.string().regex(/^[0-9a-f]{64}$/) }),
  'p2p:ban': z.strictObject({ id, key: z.string().regex(/^[0-9a-f]{64}$/), on: z.boolean() }),
  'p2p:accepting': z.strictObject({ id, on: z.boolean() }),
  'ac:setProtections': z.strictObject({
    id,
    p: z.strictObject({
      antiAfk: z.strictObject({ enabled: z.boolean(), minutes: z.number().int().min(1).max(1440) }),
      antiFly: z.boolean(),
      secureChat: z.boolean(),
      hideOnlinePlayers: z.boolean(),
      itemObfuscation: z.boolean().nullable(),
      packetLimiter: z.boolean().nullable(),
      antiSeedCracking: z.boolean().nullable(),
      paperConfigReady: z.boolean().optional(),
    }),
  }),
  'discord:set': z.strictObject({ id, url: z.string().max(300).nullable(), players: z.boolean(), status: z.boolean() }),
  'discord:test': z.strictObject({ id, url: z.string().max(300).nullable() }),
  'schedule:set': z.strictObject({
    id,
    tasks: z.array(z.strictObject({ id: z.string().max(8), kind: z.enum(['restart', 'backup']), days: z.array(z.number().int().min(0).max(6)).max(7), time: z.string().max(5), enabled: z.boolean(), lastRun: z.string().max(40).optional(), lastResult: z.string().max(200).optional() })).max(20),
  }),
  'app:copy': z.strictObject({ text: z.string().min(1).max(400).regex(/^[^\r\n\x00]+$/) }),
} satisfies Record<InvokeChannel, z.ZodType>;

type Payload<C extends InvokeChannel> = z.infer<(typeof schemas)[C]>;

export function registerIpc(
  manager: ServerManager,
  opts: { isTrustedSender: (e: IpcMainInvokeEvent) => boolean; appInfo: () => Promise<AppInfo>; log: (m: string) => void; metrics: () => unknown; window: () => BrowserWindow | null; playit: PlayitService; p2p: P2PService; ready: Promise<void>; updater: Updater; presence: DiscordPresence; installUpdate: () => Promise<boolean>; setLang: (l: Lang) => void },
): void {
  function handle<C extends InvokeChannel>(channel: C, fn: (p: Payload<C>) => Promise<unknown> | unknown): void {
    ipcMain.handle(channel, async (event, raw): Promise<IpcResult<unknown>> => {
      if (!opts.isTrustedSender(event)) {
        opts.log(`IPC refusé (expéditeur non fiable) sur ${channel}`);
        return { ok: false, error: { message: t('Requête refusée.'), hint: '' } };
      }
      // démarrage rapide -> la fenêtre s'affiche pendant l'initialisation ; les requêtes attendent qu'elle soit finie.
      await opts.ready;
      const parsed = schemas[channel].safeParse(raw);
      if (!parsed.success) {
        opts.log(`IPC refusé (entrée invalide) sur ${channel}`);
        return { ok: false, error: { message: t('Données invalides.'), hint: t('Vérifie les champs saisis.') } };
      }
      try {
        return { ok: true, data: await fn(parsed.data as Payload<C>) };
      } catch (e) {
        if (!(e instanceof UserError)) opts.log(`IPC ${channel} erreur: ${describeForLog(e)}`);
        return { ok: false, error: toUserFacing(e) };
      }
    });
  }

  handle('app:info', () => opts.appInfo());
  handle('app:setLang', (p) => opts.setLang(p.lang));
  // Seule URL externe que l'interface peut ouvrir : l'EULA officielle de Minecraft.
  handle('app:openEula', () => shell.openExternal('https://aka.ms/MinecraftEULA'));
  handle('versions:mc', (p) => listMcVersions(p.type as never));
  handle('versions:loaders', (p) => listLoaderVersions(p.type as never, p.mc));
  handle('install:preview', async (p) => {
    const r = await manager.previewInstall(p.type as never, p.mc, p.loader);
    return { javaMajor: r.javaMajor, loaderVersion: r.loaderVersion, warnings: r.warnings, mode: r.mode };
  });
  handle('servers:list', () => manager.list());
  handle('servers:create', (p) => manager.create({ ...p, type: p.type as never }));
  handle('servers:rename', (p) => manager.rename(p.id, p.name));
  handle('servers:setRam', (p) => manager.setRam(p.id, p.ramMb));
  handle('servers:duplicate', (p) => manager.duplicate(p.id, p.name));
  handle('servers:delete', (p) => {
    if (p.confirmName !== manager.get(p.id).name) throw new UserError(t('Le nom saisi ne correspond pas.'), t('Recopie exactement le nom du serveur pour confirmer la suppression.'));
    return manager.remove(p.id);
  });
  handle('server:start', (p) => manager.start(p.id, p.force));
  handle('server:stop', (p) => manager.stop(p.id));
  handle('server:restart', (p) => manager.restart(p.id));
  handle('server:killOrphan', (p) => manager.killOrphan(p.id));
  handle('server:command', (p) => manager.sendCommand(p.id, p.command));
  handle('server:logs', (p) => manager.getLogs(p.id));
  handle('server:openFolder', async (p) => {
    const err = await shell.openPath(path.resolve(manager.get(p.id).dir));
    if (err) throw new UserError(t('Impossible d\'ouvrir le dossier.'), err);
  });
  handle('backups:list', (p) => {
    manager.get(p.id);
    return manager.backups.list(p.id);
  });
  handle('backups:create', (p) => manager.backupNow(p.id, p.note));
  handle('backups:verify', (p) => manager.verifyBackup(p.id, p.backupId));
  handle('backups:update', (p) => manager.setBackupNote(p.id, p.backupId, p.note, p.pinned));
  handle('backups:delete', (p) => manager.deleteBackup(p.id, p.backupId));
  handle('backups:restore', (p) => manager.restore(p.id, p.backupId));
  handle('backups:openFolder', async () => {
    const err = await shell.openPath(path.resolve(manager.settings.backupsRoot));
    if (err) throw new UserError(t('Impossible d\'ouvrir le dossier des backups.'), t('Si c\'est un disque externe, vérifie qu\'il est branché.'));
  });

  handle('metrics:history', () => opts.metrics());
  handle('network:info', () => manager.networkInfo());
  handle('servers:setNetwork', (p) => manager.setNetwork(p.id, p.mode));
  handle('servers:setWhitelist', (p) => manager.setWhitelist(p.id, p.enabled));
  handle('settings:setPlayit', (p) => manager.setPlayitEnabled(p.enabled));
  handle('app:copy', (p) => clipboard.writeText(p.text));
  // Le chemin vient de la fenêtre de choix de Windows, jamais d'un texte tapé dans l'interface.
  handle('settings:chooseBackupsRoot', async () => {
    const win = opts.window();
    const r = win
      ? await dialog.showOpenDialog(win, { title: t('Dossier des backups'), properties: ['openDirectory', 'createDirectory'] })
      : await dialog.showOpenDialog({ title: t('Dossier des backups'), properties: ['openDirectory', 'createDirectory'] });
    if (r.canceled || !r.filePaths[0]) return null;
    await manager.setBackupsRoot(r.filePaths[0]);
    return manager.settings.backupsRoot;
  });

  handle('playit:state', () => opts.playit.getView());
  handle('playit:link', async () => {
    if (!manager.settings.playitEnabled) throw new UserError(t('playit.gg est désactivé.'), t('Active-le d\'abord.'));
    const url = await opts.playit.startLink();
    // Seule adresse ouverte : la page officielle de liaison, avec un code hexadécimal généré par l'app.
    if (!/^https:\/\/playit\.gg\/claim\/[0-9a-f]{10}$/.test(url)) throw new Error(t('url de liaison inattendue'));
    await shell.openExternal(url);
    return url;
  });
  handle('playit:cancelLink', () => opts.playit.cancelLink());
  handle('playit:unlink', () => opts.playit.unlink());
  handle('playit:retry', () => opts.playit.recheck());
  handle('playit:openAccount', () => shell.openExternal('https://playit.gg/account'));

  // Les fichiers à importer sont TOUJOURS choisis dans la fenêtre de Windows, jamais tapés.
  async function pick(title: string, filters: OpenDialogOptions['filters']): Promise<string | null> {
    const win = opts.window();
    const o: OpenDialogOptions = { title, properties: ['openFile'], filters };
    const r = win ? await dialog.showOpenDialog(win, o) : await dialog.showOpenDialog(o);
    return r.canceled || !r.filePaths[0] ? null : r.filePaths[0];
  }
  handle('players:list', (p) => manager.playerLists(p.id));
  handle('players:action', (p) => manager.playerAction(p.id, p.action, p.name, p.reason));
  handle('files:list', (p) => manager.listFiles(p.id, p.rel));
  handle('files:read', (p) => manager.readFile(p.id, p.rel));
  handle('files:write', (p) => manager.writeFile(p.id, p.rel, p.content));
  handle('props:get', (p) => manager.propsForm(p.id));
  handle('props:set', (p) => manager.setProps(p.id, p.values));
  handle('servers:setPort', (p) => manager.setPort(p.id, p.port));
  handle('servers:chooseIcon', async (p) => {
    manager.get(p.id);
    const file = await pick(t('Icône du serveur'), [{ name: t('Images'), extensions: ['png', 'jpg', 'jpeg'] }]);
    if (!file) return false;
    const img = nativeImage.createFromPath(file);
    if (img.isEmpty()) throw new UserError(t('Image illisible.'), t('Choisis une image PNG ou JPEG.'));
    // Minecraft exige une image PNG de 64 × 64 pixels : on la convertit.
    await manager.setIcon(p.id, img.resize({ width: 64, height: 64, quality: 'best' }).toPNG());
    return true;
  });
  handle('settings:setRetention', (p) => manager.setRetention(p.count));
  handle('import:map', async (p) => {
    manager.get(p.id);
    const file = await pick(t('Map à importer (.zip)'), [{ name: t('Archive zip'), extensions: ['zip'] }]);
    return file ? manager.importMap(p.id, file) : null;
  });
  handle('import:pack', async (p) => {
    manager.get(p.id);
    const file = await pick(t('Server pack à importer (.zip)'), [{ name: t('Archive zip'), extensions: ['zip'] }]);
    return file ? manager.importPack(p.id, file) : null;
  });

  handle('deploy:list', (p) => manager.listDeployments(p.id));
  handle('deploy:note', (p) => manager.setDeploymentNote(p.id, p.depId, p.note));
  handle('deploy:rollback', (p) => manager.rollback(p.id, p.depId));
  handle('backups:restorePartial', (p) => manager.restorePartial(p.id, p.backupId, p.parts));
  handle('content:search', (p) => manager.contentSearch(p.id, p.query, p.offset, p.kind));
  handle('content:plan', (p) => manager.contentPlan(p.id, p.projectId, p.kind));
  handle('content:install', (p) => manager.contentInstall(p.id, p.projectId, p.kind));
  handle('content:list', (p) => manager.contentList(p.id, p.updates, p.kind));
  handle('content:update', (p) => manager.contentUpdate(p.id, p.file, p.kind));
  handle('content:remove', (p) => manager.contentRemove(p.id, p.file, p.kind));
  handle('content:toggle', (p) => manager.contentToggle(p.id, p.file, p.enable, p.kind));
  handle('hybrid:options', (p) => manager.hybridOptions(p.id));
  handle('hybrid:test', (p) => manager.testHybrid(p.id, p.key));
  handle('hybrid:apply', (p) => manager.applyHybrid(p.id, p.key));
  handle('hybrid:disable', (p) => manager.disableHybrid(p.id));
  // Alternatives pour Fabric (projets officiels Modrinth vérifiés le 16/12/2026 : grimac, ledger).
  handle('ac:installAlt', (p) => manager.contentInstall(p.id, p.which === 'grim-fabric' ? 'grimac' : 'ledger', 'mod'));
  handle('version:change', (p) => manager.changeVersion(p.id, p.type as never, p.mc, p.loader));
  handle('ac:status', (p) => manager.antiCheatStatus(p.id));
  handle('ac:xray', (p) => manager.setAntiXray(p.id, p.mode));
  // GrimAC et CoreProtect : projets officiels sur Modrinth (slugs vérifiés le 16/12/2026), installés comme tout plugin.
  handle('ac:installGrim', (p) => manager.contentInstall(p.id, 'grimac', manager.get(p.id).hybrid ? 'plugin' : undefined));
  handle('ac:installCoreProtect', (p) => manager.contentInstall(p.id, 'coreprotect', manager.get(p.id).hybrid ? 'plugin' : undefined));
  handle('ac:grimMode', (p) => manager.setGrimMode(p.id, p.mode, p.threshold));
  handle('ac:co', (p) => manager.coreProtect(p.id, p.action, { user: p.user || undefined, time: p.time, radius: p.radius || undefined }));
  handle('ac:clearAlerts', (p) => manager.clearAlerts(p.id));
  handle('ac:protections', (p) => manager.protectionsStatus(p.id));
  // LocalChunk P2P (l'id est validé par manager.get : serveur existant uniquement).
  // mises à jour signées, mentions légales.
  handle('update:state', () => opts.updater.getView());
  handle('update:check', () => opts.updater.check(true));
  handle('update:install', () => opts.installUpdate());
  handle('update:setAuto', (p) => opts.updater.setAuto(p.on));
  handle('app:openNotices', async () => {
    const f = [pathMod.join(process.resourcesPath, 'THIRD_PARTY_NOTICES.txt'), pathMod.join(__dirname, '..', '..', 'THIRD_PARTY_NOTICES.txt')].find((x) => fsSync.existsSync(x));
    if (f) await shell.openPath(f);
  });
  handle('app:openReleases', async () => {
    if (/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(PROJECT_URL)) await shell.openExternal(`${PROJECT_URL}/releases/latest`);
  });
  handle('app:openProject', async () => {
    if (/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(PROJECT_URL)) await shell.openExternal(PROJECT_URL);
  });
  handle('p2p:info', (p) => opts.p2p.info(manager.get(p.id).id, manager.get(p.id).name));
  handle('p2p:regenerate', (p) => opts.p2p.regenerate(manager.get(p.id).id, manager.get(p.id).port, manager.get(p.id).name));
  handle('p2p:kick', (p) => opts.p2p.kick(manager.get(p.id).id, p.key));
  handle('p2p:ban', (p) => opts.p2p.ban(manager.get(p.id).id, p.key, p.on));
  handle('p2p:accepting', (p) => opts.p2p.setAccepting(manager.get(p.id).id, p.on));
  handle('ac:setProtections', (p) => manager.setProtections(p.id, p.p));
  handle('schedule:set', (p) => manager.setSchedule(p.id, p.tasks));
  handle('discord:set', (p) => manager.setDiscord(p.id, p));
  handle('discord:test', (p) => manager.testDiscord(p.id, p.url));

  handle('security:resolve', (p) => manager.resolveSecurityAlert(p.id, p.alertId, p.decision));
  handle('settings:setNotifications', (p) => manager.setNotifications(p.enabled));
  handle('presence:get', () => ({ on: opts.presence.isOn() }));
  handle('presence:set', (p) => opts.presence.setOn(p.on));

  // Garde-fou : chaque canal autorisé a bien un gestionnaire.
  for (const c of INVOKE_CHANNELS) if (!(c in schemas)) throw new Error(`canal sans schéma: ${c}`);
}
