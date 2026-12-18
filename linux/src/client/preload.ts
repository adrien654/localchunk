// Preload du client : contexte isolé et sandboxé, n'importe qu'electron. Liste blanche des canaux.
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

const INVOKE = new Set<string>(['client:state', 'client:join', 'client:joinSaved', 'client:leave', 'client:probe', 'client:forget', 'client:setName', 'client:copy', 'update:state', 'update:check', 'update:install', 'update:setAuto', 'app:openNotices', 'app:openProject', 'app:openReleases']);
const EVENTS = new Set<string>(['client:changed', 'client:invite', 'update:changed']);

contextBridge.exposeInMainWorld('api', {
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
