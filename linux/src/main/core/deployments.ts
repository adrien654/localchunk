import * as crypto from 'node:crypto';
import * as path from 'node:path';
import type { DeploymentRecord } from '../../shared/types';
import { readJson, writeJsonAtomic } from './fsSafe';
import { t } from '../../shared/i18n';

/** Historique des déploiements d'un serveur (un fichier JSON par serveur, 500 entrées max). */
export class DeploymentLog {
  constructor(private readonly dir: string) {}

  private file(serverId: string): string {
    if (!/^[a-f0-9-]{36}$/.test(serverId)) throw new Error(t('id invalide'));
    return path.join(this.dir, `${serverId}.json`);
  }

  async list(serverId: string): Promise<DeploymentRecord[]> {
    const l = await readJson<DeploymentRecord[]>(this.file(serverId), []);
    return Array.isArray(l) ? l : [];
  }

  async get(serverId: string, id: string): Promise<DeploymentRecord | undefined> {
    return (await this.list(serverId)).find((d) => d.id === id);
  }

  async add(serverId: string, rec: Omit<DeploymentRecord, 'id' | 'at'>): Promise<DeploymentRecord> {
    const full: DeploymentRecord = { id: crypto.randomBytes(6).toString('hex'), at: new Date().toISOString(), ...rec };
    const l = await this.list(serverId);
    l.unshift(full);
    await writeJsonAtomic(this.file(serverId), l.slice(0, 500));
    return full;
  }

  async update(serverId: string, id: string, patch: Partial<DeploymentRecord>): Promise<void> {
    const l = await this.list(serverId);
    const i = l.findIndex((d) => d.id === id);
    if (i < 0) return;
    l[i] = { ...l[i]!, ...patch };
    await writeJsonAtomic(this.file(serverId), l);
  }
}
