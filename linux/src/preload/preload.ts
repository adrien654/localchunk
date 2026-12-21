// Preload exécuté dans un contexte isolé et sandboxé.
// Il ne doit rien importer d'autre qu'electron (contrainte du sandbox) : les listes
// ci-dessous sont recopiées de src/shared/ipc.ts (un test vérifie qu'elles sont identiques).
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

const INVOKE = new Set<string>([
  'app:info',
  'app:setLang',
  'app:openEula',
  'versions:mc',
  'versions:loaders',
  'install:preview',
  'servers:list',
  'servers:create',
  'servers:rename',
  'servers:setRam',
  'servers:duplicate',
  'servers:delete',
  'server:start',
  'server:stop',
  'server:restart',
  'server:killOrphan',
  'server:command',
  'server:logs',
  'server:openFolder',
  'backups:list',
  'backups:create',
  'backups:verify',
  'backups:update',
  'backups:delete',
  'backups:restore',
  'backups:openFolder',
  'metrics:history',
  'network:info',
  'servers:setNetwork',
  'servers:setWhitelist',
  'settings:chooseBackupsRoot',
  'settings:setPlayit',
  'app:copy',
  'playit:state',
  'playit:link',
  'playit:cancelLink',
  'playit:unlink',
  'playit:retry',
  'playit:openAccount',
  'players:list',
  'players:action',
  'files:list',
  'files:read',
  'files:write',
  'props:get',
  'props:set',
  'servers:setPort',
  'servers:chooseIcon',
  'settings:setRetention',
  'import:map',
  'import:pack',
  'deploy:list',
  'deploy:note',
  'deploy:rollback',
  'backups:restorePartial',
  'content:search',
  'content:plan',
  'content:install',
  'content:list',
  'content:update',
  'content:remove',
  'content:toggle',
  'version:change',
  'ac:status',
  'ac:xray',
  'ac:installGrim',
  'ac:installCoreProtect',
  'ac:grimMode',
  'ac:co',
  'ac:clearAlerts',
  'ac:protections',
  'ac:setProtections',
  'update:state',
  'update:check',
  'update:install',
  'update:setAuto',
  'app:openNotices',
  'app:openProject',
  'app:openReleases',
  'p2p:info',
  'p2p:regenerate',
  'p2p:kick',
  'p2p:ban',
  'p2p:accepting',
  'schedule:set',
  'discord:set',
  'discord:test',
  'hybrid:options',
  'hybrid:test',
  'hybrid:apply',
  'hybrid:disable',
  'ac:installAlt',
  'security:resolve',
  'settings:setNotifications',
  'presence:get',
  'presence:set',
]);

const EVENTS = new Set<string>(['servers:changed', 'server:lines', 'server:progress', 'app:shutdown', 'metrics:sample', 'playit:changed', 'anticheat:alert', 'p2p:changed', 'update:changed']);

// Langue de l'interface, lue une fois au chargement (le principal répond tout de suite).
const lang: unknown = ipcRenderer.sendSync('app:lang');

contextBridge.exposeInMainWorld('api', {
  lang: typeof lang === 'string' ? lang : 'en',
  invoke(channel: string, payload?: unknown): Promise<unknown> {
    if (!INVOKE.has(channel)) return Promise.reject(new Error('canal refusé'));
    return ipcRenderer.invoke(channel, payload);
  },
  on(channel: string, cb: (data: unknown) => void): () => void {
    if (!EVENTS.has(channel)) throw new Error('canal refusé');
    const listener = (_e: IpcRendererEvent, data: unknown) => cb(data);
    ipcRenderer.on(channel, listener);
    return () => {
      ipcRenderer.removeListener(channel, listener);
    };
  },
});
