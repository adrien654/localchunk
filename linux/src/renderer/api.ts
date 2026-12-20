import type { IpcResult, UserFacingError } from '../shared/types';
import type { EventChannel, InvokeChannel } from '../shared/ipc';
import { locale } from '../shared/i18n';
import { t } from '../shared/i18n';

interface BridgeApi {
  lang: string;
  invoke(channel: InvokeChannel, payload?: unknown): Promise<IpcResult<unknown>>;
  on(channel: EventChannel, cb: (data: unknown) => void): () => void;
}

declare global {
  interface Window {
    api: BridgeApi;
  }
}

export class ApiError extends Error {
  readonly hint: string;
  constructor(e: UserFacingError) {
    super(e.message);
    this.hint = e.hint;
  }
}

export async function call<T>(channel: InvokeChannel, payload?: unknown): Promise<T> {
  const res = await window.api.invoke(channel, payload);
  if (!res.ok) throw new ApiError(res.error);
  return res.data as T;
}

export function on<T>(channel: EventChannel, cb: (data: T) => void): () => void {
  return window.api.on(channel, (d) => cb(d as T));
}

export function errorText(e: unknown): { message: string; hint: string } {
  if (e instanceof ApiError) return { message: e.message, hint: e.hint };
  return { message: t('Une erreur inattendue est survenue.'), hint: t('Réessaie.') };
}

export function fmtBytes(b: number): string {
  if (b < 1024 * 1024) return `${Math.round(b / 1024)} Ko`;
  if (b < 1024 * 1024 * 1024) return `${Math.round(b / 1024 / 1024)} Mo`;
  return `${(b / 1024 / 1024 / 1024).toFixed(1)} Go`;
}

export function fmtDate(iso: string): string {
  return new Date(iso).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' });
}
