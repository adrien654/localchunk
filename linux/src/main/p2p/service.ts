import { EventEmitter } from 'node:events';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { randomBytes } from 'node:crypto';
import type DHT from 'hyperdht';
import type { P2PInfo } from '../../shared/types';
import { UserError } from '../core/errors';
import { writeFileAtomic } from '../core/fsSafe';
import { P2PHost } from './host';
import { generateCode, KEY_RE, makeLink, normalizeCode, shortKey } from './protocol';
import { t } from '../../shared/i18n';

/** Chiffrement Windows (DPAPI via safeStorage) : la graine d'identité et le code ne sont jamais en clair sur le disque. */
export interface Crypter {
  encrypt(s: string): Buffer;
  decrypt(b: Buffer): string;
}

interface Identity {
  seed: string;
  code: string;
}

const ID_RE = /^[A-Za-z0-9-]{1,64}$/;

/** Hôtes P2P de tous les serveurs en mode « LocalChunk P2P ». Un seul nœud DHT partagé, créé à la demande. */
export class P2PService extends EventEmitter {
  private dht: DHT | null = null;
  private readonly hosts = new Map<string, P2PHost>();
  private readonly starting = new Map<string, Promise<void>>();
  private readonly warnings = new Map<string, string>();
  private saving: Promise<unknown> = Promise.resolve();

  constructor(
    private readonly dir: string,
    private readonly crypt: Crypter,
    private readonly log: (m: string) => void,
  ) {
    super();
  }

  private file(id: string, ext: string): string {
    if (!ID_RE.test(id)) throw new UserError(t('Identifiant de serveur invalide.'), '');
    return path.join(this.dir, `${id}.${ext}`);
  }

  private async identity(id: string): Promise<Identity> {
    try {
      const raw = await fsp.readFile(this.file(id, 'bin'));
      const v = JSON.parse(this.crypt.decrypt(raw)) as Identity;
      if (/^[0-9a-f]{64}$/.test(v.seed) && normalizeCode(v.code)) {
        if (raw.subarray(0, 9).toString('latin1') === 'LCPLAIN1:') await this.saveIdentity(id, v);
        return v;
      }
    } catch {
      /* absent ou illisible : nouvelle identité */
    }
    const v = { seed: randomBytes(32).toString('hex'), code: generateCode() };
    await this.saveIdentity(id, v);
    return v;
  }

  private async saveIdentity(id: string, v: Identity): Promise<void> {
    await fsp.mkdir(this.dir, { recursive: true });
    await writeFileAtomic(this.file(id, 'bin'), this.crypt.encrypt(JSON.stringify(v)));
    // Linux/macOS : lisible par toi seul (le chiffrement dépend du trousseau du bureau, parfois absent).
    if (process.platform !== 'win32') await fsp.chmod(this.file(id, 'bin'), 0o600).catch(() => undefined);
  }

  private async banned(id: string): Promise<Set<string>> {
    try {
      const l = JSON.parse(await fsp.readFile(this.file(id, 'banned.json'), 'utf8')) as unknown;
      return new Set(Array.isArray(l) ? l.filter((k): k is string => typeof k === 'string' && KEY_RE.test(k)) : []);
    } catch {
      return new Set();
    }
  }

  private async known(id: string): Promise<string[]> {
    try {
      const l = JSON.parse(await fsp.readFile(this.file(id, 'known.json'), 'utf8')) as unknown;
      return Array.isArray(l) ? l.filter((k): k is string => typeof k === 'string' && KEY_RE.test(k)) : [];
    } catch {
      return [];
    }
  }

  /** Écritures l'une après l'autre : la dernière liste gagne. Vide = fichier supprimé. */
  private saveKnown(id: string, keys: string[]): Promise<unknown> {
    const file = this.file(id, 'known.json');
    this.saving = this.saving
      .then(() => (keys.length ? writeFileAtomic(file, JSON.stringify(keys)) : fsp.rm(file, { force: true })))
      .catch((e) => this.log(`p2p: appareils connus non enregistrés (${(e as Error).message})`));
    return this.saving;
  }

  /** Choix « accepter de nouveaux joueurs », gardé d'un démarrage à l'autre. */
  private async accepting(id: string): Promise<boolean> {
    try {
      return (JSON.parse(await fsp.readFile(this.file(id, 'settings.json'), 'utf8')) as { accepting?: unknown }).accepting !== false;
    } catch {
      return true;
    }
  }

  private async node(): Promise<DHT> {
    if (!this.dht) {
      // Chargé à la demande : le démarrage de l'application n'attend pas le réseau P2P.
      const { default: Dht } = await import('hyperdht');
      this.dht = new Dht();
    }
    await this.dht.ready();
    return this.dht;
  }

  private async keyPairFor(seed: string) {
    const { default: Dht } = await import('hyperdht');
    return Dht.keyPair(Buffer.from(seed, 'hex'));
  }

  async info(id: string, serverName: string): Promise<P2PInfo> {
    const v = await this.identity(id);
    const kp = await this.keyPairFor(v.seed);
    const key = kp.publicKey.toString('hex');
    const h = this.hosts.get(id);
    return {
      code: v.code,
      link: makeLink(key, v.code, serverName),
      keyShort: shortKey(key),
      online: !!h,
      starting: this.starting.has(id),
      accepting: h ? h.accepting : await this.accepting(id),
      peers: h ? h.peers() : [],
      banned: [...(await this.banned(id))].map((k) => ({ key: k, short: shortKey(k) })),
      warning: this.warnings.get(id) ?? null,
    };
  }

  isRunning(id: string): boolean {
    return this.hosts.has(id) || this.starting.has(id);
  }

  start(id: string, mcPort: number, serverName: string): Promise<void> {
    if (this.hosts.has(id)) return Promise.resolve();
    const pending = this.starting.get(id);
    if (pending) return pending;
    const p = (async () => {
      const v = await this.identity(id);
      const host = new P2PHost({ dht: await this.node(), keyPair: await this.keyPairFor(v.seed), code: v.code, mcPort, serverName, banned: await this.banned(id), known: await this.known(id), accepting: await this.accepting(id), log: this.log });
      host.on('known', (keys: string[]) => void this.saveKnown(id, keys));
      host.on('peers', () => this.emit('changed', id));
      host.on('warn', (w: string) => {
        this.warnings.set(id, w);
        this.emit('changed', id);
      });
      await host.start();
      this.warnings.delete(id); // un échec précédent n'est plus d'actualité
      this.hosts.set(id, host);
    })()
      .catch((e) => {
        this.log(`p2p: démarrage impossible (${(e as Error).message})`);
        this.warnings.set(id, t('Connexion au réseau P2P impossible. Vérifie ta connexion Internet ; l\'hôte réessaiera au prochain démarrage du serveur.'));
      })
      .finally(() => {
        this.starting.delete(id);
        this.emit('changed', id);
      });
    this.starting.set(id, p);
    this.emit('changed', id);
    return p;
  }

  async stop(id: string): Promise<void> {
    await this.starting.get(id);
    const h = this.hosts.get(id);
    if (!h) return;
    this.hosts.delete(id);
    await h.stop();
    this.emit('changed', id);
  }

  /** Nouveau code + nouvelle identité : l'ancien code ET l'ancien lien ne marchent plus. Invités déconnectés. */
  async regenerate(id: string, mcPort: number, serverName: string): Promise<void> {
    // Nouvelle identité ET nouveau code : un ancien lien ne permet même plus de joindre l'hôte.
    const v = { seed: randomBytes(32).toString('hex'), code: generateCode() };
    await this.saveIdentity(id, v);
    this.warnings.delete(id);
    if (this.hosts.has(id)) {
      await this.stop(id);
      await this.saveKnown(id, []);
      await this.start(id, mcPort, serverName);
    } else await this.saveKnown(id, []);
    this.emit('changed', id);
  }

  kick(id: string, key: string): void {
    if (!KEY_RE.test(key)) throw new UserError(t('Invité inconnu.'), '');
    this.hosts.get(id)?.kick(key);
  }

  async ban(id: string, key: string, on: boolean): Promise<void> {
    if (!KEY_RE.test(key)) throw new UserError(t('Invité inconnu.'), '');
    const set = await this.banned(id);
    if (on) set.add(key);
    else set.delete(key);
    await fsp.mkdir(this.dir, { recursive: true });
    await writeFileAtomic(this.file(id, 'banned.json'), JSON.stringify([...set]));
    const h = this.hosts.get(id);
    if (h) h.setBanned(key, on);
    else if (on) await this.saveKnown(id, (await this.known(id)).filter((k) => k !== key));
    this.emit('changed', id);
  }

  async setAccepting(id: string, on: boolean): Promise<void> {
    await fsp.mkdir(this.dir, { recursive: true });
    await writeFileAtomic(this.file(id, 'settings.json'), JSON.stringify({ accepting: on }));
    const h = this.hosts.get(id);
    if (h) h.accepting = on;
    this.emit('changed', id);
  }

  async forget(id: string): Promise<void> {
    await this.stop(id);
    await fsp.rm(this.file(id, 'bin'), { force: true });
    await fsp.rm(this.file(id, 'banned.json'), { force: true });
    await fsp.rm(this.file(id, 'settings.json'), { force: true });
    await this.saveKnown(id, []);
  }

  /** Supprime l'identité P2P des serveurs qui n'existent plus. */
  async prune(validIds: Set<string>): Promise<void> {
    const names = await fsp.readdir(this.dir).catch(() => [] as string[]);
    const ids = new Set(names.map((n) => n.replace(/\.(bin|banned\.json|known\.json|settings\.json)$/, '')).filter((n) => ID_RE.test(n)));
    for (const id of ids) if (!validIds.has(id)) await this.forget(id).catch(() => undefined);
  }

  async stopAll(): Promise<void> {
    await Promise.all([...this.hosts.keys()].map((id) => this.stop(id)));
    await this.dht?.destroy().catch(() => undefined);
    this.dht = null;
  }
}
