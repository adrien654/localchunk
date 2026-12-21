import { EventEmitter } from 'node:events';
import * as net from 'node:net';
import type DHT from 'hyperdht';
import type { DhtServer, KeyPair, NoiseStream } from 'hyperdht';
import { cleanName, deriveFromCode, proof, proofOk, PROTOCOL_VERSION, readLine, sendLine, shortKey, type Derived } from './protocol';
import { Bucket, checkHandshake, throttle } from './gate';
import { t } from '../../shared/i18n';

export interface HostPeer {
  key: string;
  short: string;
  name: string | null;
  since: string;
  streams: number;
}

export interface HostOptions {
  dht: DHT;
  keyPair: KeyPair;
  code: string;
  /** Port Minecraft local (le serveur écoute sur 127.0.0.1). */
  mcPort: number;
  serverName: string;
  banned: Set<string>;
  /** Appareils déjà venus avec le bon code (gardés d'un démarrage à l'autre). */
  known?: Iterable<string>;
  accepting?: boolean;
  log: (m: string) => void;
}

/** Délai pour donner le code. Un inconnu l'envoie dès la connexion : inutile de lui garder une place longtemps. */
const HELLO_TIMEOUT = 15_000;
const HELLO_TIMEOUT_UNKNOWN = 6_000;
/** Connexion authentifiée en réserve côté invité : fermée si inutilisée. */
const OPEN_TIMEOUT = 5 * 60_000;
const MAX_STREAMS_PER_PEER = 8;
const MAX_STREAMS = 64;
/** Connexions pas encore authentifiées. Plein : la plus ancienne connexion d'un inconnu laisse sa place. */
const MAX_PENDING = 32;
/** Au-delà de N échecs d'authentification par minute (tous invités confondus) : accueil suspendu 60 s. */
const MAX_FAILS_PER_MIN = 20;
/**
 * Mauvais codes, toutes identités confondues (une clé P2P est gratuite). Assez haut pour qu'un petit envoi de
 * faux codes ne bloque pas les nouveaux amis ; à ce rythme, deviner un code reste impossible.
 */
const MAX_FAILS_TOTAL_PER_MIN = 600;
/** Connexions ouvertes par un même invité (jeu, liste des serveurs) : au-delà, refus. */
const MAX_OPENS_PER_MIN = 60;
const HANDSHAKE_TIMEOUT = 10_000;
/** Envoi d'un invité vers le serveur : un joueur normal envoie quelques Ko/s. */
const GUEST_RATE = 2 * 1024 * 1024;
const GUEST_BURST = 8 * 1024 * 1024;
const MAX_KNOWN = 500;
const ANNOUNCE_EVERY = 8 * 60_000;

/** Ferme la connexion la plus ancienne. false = aucune à fermer. */
function evictOldest(set: Set<NoiseStream>): boolean {
  const s = set.values().next().value;
  if (!s) return false;
  set.delete(s);
  s.destroy();
  return true;
}

/**
 * Hôte P2P d'UN serveur Minecraft. Chaque connexion entrante doit prouver le code ; elle est ensuite
 * reliée à 127.0.0.1:<port>. Événements : 'peers' (liste), 'warn' (message pour l'interface),
 * 'known' (liste des appareils déjà venus, à enregistrer).
 */
export class P2PHost extends EventEmitter {
  private server: DhtServer | null = null;
  private derived: Derived | null = null;
  private announceTimer: NodeJS.Timeout | null = null;
  private readonly streams = new Map<string, Set<NoiseStream>>();
  private readonly names = new Map<string, { name: string | null; since: string }>();
  private readonly fails = new Map<string, number[]>();
  private readonly pending = new Map<string, Set<NoiseStream>>();
  /** Inconnus en attente, et connexions authentifiées en réserve : de la plus ancienne à la plus récente. */
  private readonly strangers = new Set<NoiseStream>();
  private readonly idle = new Set<NoiseStream>();
  private readonly lastLogged = new Map<string, number>();
  private allFails: number[] = [];
  private pausedUntil = 0;
  /** Identités ayant déjà donné le bon code : jamais bloquées par la pause générale. */
  private readonly known = new Set<string>();
  private readonly opens = new Map<string, number[]>();
  private readonly buckets = new Map<string, Bucket>();
  private closed = false;
  /** false = appareils inconnus refusés ; ceux déjà venus passent toujours. */
  accepting: boolean;

  constructor(private readonly o: HostOptions) {
    super();
    this.accepting = o.accepting ?? true;
    for (const k of o.known ?? []) if (this.known.size < MAX_KNOWN) this.known.add(k);
  }

  private remember(remote: string): void {
    if (this.known.has(remote)) return;
    if (this.known.size >= MAX_KNOWN) this.known.delete(this.known.values().next().value!);
    this.known.add(remote);
    this.emit('known', [...this.known]);
  }

  /** Trop de connexions ouvertes en une minute par le même invité. */
  private tooManyOpens(remote: string): boolean {
    const now = Date.now();
    const recent = (this.opens.get(remote) ?? []).filter((t) => now - t < 60_000);
    recent.push(now);
    this.opens.set(remote, recent.slice(-MAX_OPENS_PER_MIN - 1));
    if (this.opens.size > 2000) this.opens.delete(this.opens.keys().next().value!);
    return recent.length > MAX_OPENS_PER_MIN;
  }

  private bucket(remote: string): Bucket {
    let b = this.buckets.get(remote);
    if (!b) {
      b = new Bucket(GUEST_RATE, GUEST_BURST);
      this.buckets.set(remote, b);
      if (this.buckets.size > 500) this.buckets.delete(this.buckets.keys().next().value!);
    }
    return b;
  }

  get publicKeyHex(): string {
    return this.o.keyPair.publicKey.toString('hex');
  }

  async start(): Promise<void> {
    this.derived = await deriveFromCode(this.o.code);
    this.server = this.o.dht.createServer(
      {
        // Refus AVANT le chiffrement : bannis, accueil fermé, ou trop d'échecs récents.
        firewall: (remote) => {
          const k = remote.toString('hex');
          return this.closed || this.refuses(k) || this.o.banned.has(k) || this.isBlocked(k);
        },
      },
      (s) => void this.onConnection(s),
    );
    await this.server.listen(this.o.keyPair);
    await this.announce();
    this.announceTimer = setInterval(() => void this.announce(), ANNOUNCE_EVERY);
    this.o.log(`p2p: hôte prêt (${shortKey(this.publicKeyHex)}) -> 127.0.0.1:${this.o.mcPort}`);
  }

  private async announce(): Promise<void> {
    if (this.closed || !this.derived) return;
    try {
      await this.o.dht.announce(this.derived.topic, this.o.keyPair).finished();
    } catch (e) {
      this.o.log(`p2p: annonce impossible (${(e as Error).message})`);
    }
  }

  private isBlocked(remote: string): boolean {
    const now = Date.now();
    const recent = (this.fails.get(remote) ?? []).filter((t) => now - t < 60_000);
    if (!recent.length) this.fails.delete(remote);
    return recent.length >= MAX_FAILS_PER_MIN || (now < this.pausedUntil && !this.known.has(remote));
  }

  private refuses(remote: string): boolean {
    return !this.accepting && !this.known.has(remote);
  }

  /** guess = false : connexion muette ou coupée, pas un essai de code (ne compte pas dans le plafond général). */
  private failed(remote: string, why: string, guess = true): void {
    const now = Date.now();
    const recent = (this.fails.get(remote) ?? []).filter((t) => now - t < 60_000);
    recent.push(now);
    this.fails.set(remote, recent.slice(-MAX_FAILS_PER_MIN));
    if (this.fails.size > 2000) this.fails.delete(this.fails.keys().next().value!);
    if (recent.length === MAX_FAILS_PER_MIN) this.o.log(`p2p: tentatives suspendues pour ${shortKey(remote)}`);
    if (!guess) return;
    this.allFails = this.allFails.filter((t) => now - t < 60_000);
    this.allFails.push(now);
    if (this.allFails.length >= MAX_FAILS_TOTAL_PER_MIN && now >= this.pausedUntil) {
      this.pausedUntil = now + 60_000;
      this.allFails = [];
      this.o.log(`p2p: trop de mauvais codes (${why}), nouvelles identités refusées 1 minute`);
      this.emit('warn', t('Beaucoup de tentatives avec un mauvais code : les appareils inconnus sont refusés pendant 1 minute, ceux déjà venus passent toujours. Si ça se répète, crée un nouveau code.'));
    }
  }

  /** Les appareils connus ont leurs propres places : des inconnus ne peuvent pas toutes les occuper. */
  private pendingFull(remote: string): boolean {
    const mine = this.known.has(remote);
    let n = 0;
    for (const [k, set] of this.pending) if (this.known.has(k) === mine) n += set.size;
    if (n < MAX_PENDING) return false;
    return mine || !evictOldest(this.strangers);
  }

  /** Plus de place : une connexion en réserve (non utilisée par Minecraft) est fermée, l'invité en rouvrira une. */
  private streamsFull(): boolean {
    return this.count() >= MAX_STREAMS && !evictOldest(this.idle);
  }

  private count(): number {
    let n = 0;
    for (const s of this.streams.values()) n += s.size;
    return n;
  }

  private async onConnection(s: NoiseStream): Promise<void> {
    const remote = s.remotePublicKey.toString('hex');
    s.on('error', () => undefined);
    if (this.closed || this.refuses(remote) || this.isBlocked(remote) || this.o.banned.has(remote) || (this.pending.get(remote)?.size ?? 0) >= 2 || (this.streams.get(remote)?.size ?? 0) >= MAX_STREAMS_PER_PEER || this.pendingFull(remote)) {
      s.destroy();
      return;
    }
    const d = this.derived!;
    let authenticated = false;
    try {
      const pending = this.pending.get(remote) ?? new Set<NoiseStream>();
      pending.add(s); this.pending.set(remote, pending);
      const known = this.known.has(remote);
      if (!known) this.strangers.add(s);
      const { msg } = await readLine(s, known ? HELLO_TIMEOUT : HELLO_TIMEOUT_UNKNOWN).finally(() => { this.strangers.delete(s); pending.delete(s); if (!pending.size) this.pending.delete(remote); });
      if (msg.t !== 'hello' || msg.v !== PROTOCOL_VERSION) {
        sendLine(s, { t: 'deny', reason: 'version' });
        s.end();
        return this.failed(remote, 'version');
      }
      if (!proofOk(proof(d.authKey, 'client', this.o.keyPair.publicKey, s.remotePublicKey), msg.proof)) {
        sendLine(s, { t: 'deny', reason: 'code' });
        s.end();
        return this.failed(remote, t('mauvais code'));
      }
      if (this.closed || this.refuses(remote) || this.o.banned.has(remote) || (this.streams.get(remote)?.size ?? 0) >= MAX_STREAMS_PER_PEER || this.streamsFull()) return void s.destroy();
      this.fails.delete(remote);
      this.remember(remote);
      authenticated = true;
      if (this.tooManyOpens(remote)) {
        this.o.log(`p2p: trop de connexions ouvertes par ${shortKey(remote)}`);
        return void s.destroy();
      }
      this.track(remote, s, cleanName(msg.name));
      sendLine(s, { t: 'welcome', v: PROTOCOL_VERSION, proof: proof(d.authKey, 'server', this.o.keyPair.publicKey, s.remotePublicKey), name: this.o.serverName });

      // Connexion en réserve : on attend « open » (l'invité l'utilise quand Minecraft se connecte).
      this.idle.add(s);
      const { msg: open, rest } = await readLine(s, OPEN_TIMEOUT).finally(() => this.idle.delete(s));
      if (open.t !== 'open') return void s.destroy();
      const first = await this.handshake(s, rest);
      if (!first) {
        this.o.log(`p2p: ${shortKey(remote)} n'a pas parlé le protocole Minecraft, connexion coupée`);
        return void s.destroy();
      }
      const mc = net.connect({ host: '127.0.0.1', port: this.o.mcPort });
      mc.setNoDelay(true);
      const kill = () => {
        mc.destroy();
        s.destroy();
      };
      mc.on('error', kill);
      mc.on('close', kill);
      s.on('close', kill);
      const slow = throttle(this.bucket(remote));
      slow.on('error', kill);
      slow.pipe(mc);
      slow.write(first);
      s.pipe(slow);
      mc.pipe(s as unknown as NodeJS.WritableStream);
      s.resume();
    } catch {
      if (!authenticated && !this.closed) this.failed(remote, 'invalid', false);
      s.destroy();
    }
  }

  /** Attend le premier paquet Minecraft. null = autre chose que Minecraft : rien n'est transmis au serveur. */
  private handshake(s: NoiseStream, start: Buffer): Promise<Buffer | null> {
    return new Promise((resolve) => {
      let buf = start;
      let over = false;
      const done = (v: Buffer | null) => {
        if (over) return;
        over = true;
        clearTimeout(timer);
        s.pause();
        s.off('data', onData);
        s.off('close', onClose);
        resolve(v);
      };
      const check = () => {
        const r = checkHandshake(buf);
        if (r !== 'more') done(r === 'ok' ? buf : null);
      };
      const onData = (d: Buffer) => {
        buf = Buffer.concat([buf, d]);
        check();
      };
      const onClose = () => done(null);
      const timer = setTimeout(() => done(null), HANDSHAKE_TIMEOUT);
      s.on('data', onData);
      s.on('close', onClose);
      check();
      if (!over) s.resume();
    });
  }

  private track(remote: string, s: NoiseStream, name: string | null): void {
    let set = this.streams.get(remote);
    if (!set) {
      set = new Set();
      this.streams.set(remote, set);
      this.names.set(remote, { name, since: new Date().toISOString() });
      const last = this.lastLogged.get(remote) ?? 0;
      if (Date.now() - last > 10 * 60_000) this.o.log(`p2p: invité connecté ${shortKey(remote)}${name ? ` (${name})` : ''}`);
      this.lastLogged.set(remote, Date.now());
      if (this.lastLogged.size > 500) this.lastLogged.delete(this.lastLogged.keys().next().value!);
    }
    set.add(s);
    this.emit('peers', this.peers());
    s.on('close', () => {
      set.delete(s);
      if (set.size === 0 && this.streams.get(remote) === set) {
        this.streams.delete(remote);
        this.names.delete(remote);
      }
      this.emit('peers', this.peers());
    });
  }

  peers(): HostPeer[] {
    return [...this.streams.entries()].map(([key, set]) => ({ key, short: shortKey(key), name: this.names.get(key)?.name ?? null, since: this.names.get(key)?.since ?? '', streams: set.size }));
  }

  setBanned(key: string, on: boolean): void {
    if (on) {
      this.o.banned.add(key);
      if (this.known.delete(key)) this.emit('known', [...this.known]);
      this.kick(key);
    } else this.o.banned.delete(key);
  }

  kick(key: string): void {
    for (const s of this.streams.get(key) ?? []) s.destroy();
  }

  async stop(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    if (this.announceTimer) clearInterval(this.announceTimer);
    for (const set of this.pending.values()) for (const s of set) s.destroy();
    this.pending.clear();
    for (const set of this.streams.values()) for (const s of set) s.destroy();
    this.streams.clear();
    if (this.derived) await this.o.dht.unannounce(this.derived.topic, this.o.keyPair).catch(() => undefined);
    await this.server?.close().catch(() => undefined);
    this.emit('peers', []);
  }
}
