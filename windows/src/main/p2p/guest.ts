import { EventEmitter } from 'node:events';
import * as net from 'node:net';
import { createHmac } from 'node:crypto';
import DHT, { type KeyPair, type NoiseStream } from 'hyperdht';
import { deriveFromCode, proof, proofOk, PROTOCOL_VERSION, readLine, sendLine, shortKey, KEY_RE, cleanName } from './protocol';
import { t as tx } from '../../shared/i18n';

export type GuestState = 'idle' | 'searching' | 'connecting' | 'connected' | 'error';

export interface GuestView {
  state: GuestState;
  serverKey: string | null;
  serverShort: string | null;
  serverName: string | null;
  localPort: number | null;
  error: string | null;
  connections: number;
  /** Identité de l'hôte connue d'avance (lien ou serveur enregistré). false = rejoint avec le code seul. */
  pinned: boolean;
  /** Dernier test du serveur Minecraft de l'hôte à travers le tunnel. */
  mc: McStatus | null;
}

export interface McStatus {
  ok: boolean;
  version: string | null;
  online: number | null;
  max: number | null;
  error: string | null;
  /** true = l'hôte lui-même ne répond plus (et pas seulement son serveur Minecraft). */
  hostLost?: boolean;
}

const CONNECT_TIMEOUT = 25_000;
const LOOKUP_TIMEOUT = 20_000;
const MAX_CANDIDATES = 12;
/** Après une 1re réponse valide (code seul), délai laissé à un éventuel second hôte pour se montrer. */
const RIVAL_WAIT = 3_000;

/** Erreur lisible par l'interface (message + conseil). */
export class JoinError extends Error {
  constructor(message: string, readonly hint: string) {
    super(message);
  }
}

/**
 * Invité P2P : se connecte à UN hôte, ouvre 127.0.0.1:<port> pour Minecraft et relie chaque
 * connexion Minecraft à l'hôte via un flux chiffré authentifié.
 */
export class P2PGuest extends EventEmitter {
  private dht: DHT | null = null;
  private locals: net.Server[] = [];
  private spare: NoiseStream | null = null;
  private authKey: Buffer | null = null;
  private serverKey: Buffer | null = null;
  private readonly seed: Buffer;
  private view: GuestView = { state: 'idle', serverKey: null, serverShort: null, serverName: null, localPort: null, error: null, connections: 0, pinned: false, mc: null };
  private live = new Set<net.Socket>();
  private hostLost = false;

  constructor(
    private readonly playerName: string | null,
    private readonly log: (m: string) => void,
    seed?: Buffer,
  ) {
    super();
    this.seed = seed ?? DHT.keyPair().secretKey.subarray(0, 32);
  }

  /**
   * Identité de l'invité DIFFÉRENTE pour chaque serveur (dérivée de la graine) : stable pour un hôte
   * (il peut te bannir), mais deux hôtes ne peuvent pas savoir que c'est le même PC.
   */
  private keyFor(server: Buffer): KeyPair {
    return DHT.keyPair(createHmac('sha256', this.seed).update('localchunk/v1/guest-id').update(server).digest());
  }

  getView(): GuestView {
    return { ...this.view, connections: this.live.size };
  }

  private set(patch: Partial<GuestView>): void {
    this.view = { ...this.view, ...patch };
    this.emit('changed', this.getView());
  }

  private node(): DHT {
    if (!this.dht) this.dht = new DHT();
    return this.dht;
  }

  /** Préchauffe le DHT (appelé au démarrage de l'app pour un « Rejoindre » plus rapide). */
  async warmup(): Promise<void> {
    await this.node().ready().catch(() => undefined);
  }

  /**
   * Rejoint un hôte. serverKey connu (lien ou serveur enregistré) = identité épinglée ;
   * sinon recherche par le code sur le DHT, et SEUL un hôte qui prouve connaître le code est accepté.
   */
  async join(code: string, serverKey: string | null, preferredPort = 25565): Promise<GuestView> {
    await this.leave();
    this.set({ state: 'searching', error: null, serverKey: null, serverShort: null, serverName: null, localPort: null, mc: null });
    try {
      const d = await deriveFromCode(code);
      this.authKey = d.authKey;
      const dht = this.node();
      await dht.ready();
      const candidates: Buffer[] = [];
      if (serverKey) {
        if (!KEY_RE.test(serverKey)) throw new JoinError(tx('Lien invalide.'), tx('Demande un nouveau lien à l\'hôte.'));
        candidates.push(Buffer.from(serverKey, 'hex'));
      } else {
        candidates.push(...(await this.lookup(dht, d.topic)));
        if (!candidates.length) throw new JoinError(tx('Aucun serveur trouvé avec ce code.'), tx('Vérifie le code, et que le serveur de l\'hôte est allumé en mode « LocalChunk P2P ».'));
      }
      this.set({ state: 'connecting' });
      let lastErr: unknown = null;
      for (const k of serverKey ? candidates : [await this.onlyHost(candidates)]) {
        try {
          const { stream, name } = await this.openAuthed(k);
          this.serverKey = k;
          this.spare = stream;
          this.watchSpare(stream);
          const port = await this.listen(preferredPort);
          this.set({ state: 'connected', serverKey: k.toString('hex'), serverShort: shortKey(k.toString('hex')), serverName: name, localPort: port, pinned: !!serverKey });
          this.log(`p2p: connecté à ${shortKey(k.toString('hex'))}, Minecraft -> 127.0.0.1:${port}`);
          void this.probe();
          return this.getView();
        } catch (e) {
          lastErr = e;
        }
      }
      throw lastErr ?? new JoinError(tx('Connexion impossible.'), tx('Réessaie.'));
    } catch (e) {
      const err = e instanceof JoinError ? e : new JoinError(tx('Connexion impossible à l\'hôte.'), tx('Vérifie le code et que le serveur est allumé. Si vous êtes tous les deux sur une connexion mobile (4G/5G), la connexion directe peut être bloquée par l\'opérateur.'));
      this.set({ state: 'error', error: err.message });
      throw err;
    }
  }

  /**
   * Code seul : TOUS les hôtes trouvés sont testés. Deux hôtes qui prouvent connaître le code = l'un des deux
   * est un imposteur (quelqu'un qui a déjà reçu le code) : on refuse, seul le lien permet de savoir lequel.
   */
  private onlyHost(keys: Buffer[]): Promise<Buffer> {
    return new Promise((resolve, reject) => {
      const good: Buffer[] = [];
      let left = keys.length;
      let lastErr: unknown = null;
      let over = false;
      let timer: NodeJS.Timeout | null = null;
      const finish = () => {
        if (over) return;
        over = true;
        if (timer) clearTimeout(timer);
        if (good.length === 1) resolve(good[0]!);
        else if (good.length) reject(new JoinError(tx('Plusieurs serveurs répondent à ce code : connexion refusée.'), tx('Quelqu\'un se fait peut-être passer pour l\'hôte. Demande-lui son lien d\'invitation et utilise-le à la place du code.')));
        else reject(lastErr);
      };
      for (const k of keys) {
        this.openAuthed(k)
          .then(
            ({ stream }) => {
              stream.destroy();
              good.push(k);
              if (good.length > 1) finish();
              else timer = setTimeout(finish, RIVAL_WAIT);
            },
            (e) => (lastErr = e),
          )
          .finally(() => {
            if (--left === 0) finish();
          });
      }
    });
  }

  private async lookup(dht: DHT, topic: Buffer): Promise<Buffer[]> {
    const found = new Map<string, Buffer>();
    const q = dht.lookup(topic);
    const timer = setTimeout(() => q.destroy(), LOOKUP_TIMEOUT);
    try {
      for await (const r of q) {
        for (const p of r.peers ?? []) found.set(p.publicKey.toString('hex'), p.publicKey);
        if (found.size >= MAX_CANDIDATES) break;
      }
    } catch {
      /* fin de la recherche */
    } finally {
      clearTimeout(timer);
    }
    return [...found.values()].slice(0, MAX_CANDIDATES);
  }

  /** Ouvre un flux chiffré vers l'hôte et fait l'authentification mutuelle. */
  private async openAuthed(key: Buffer): Promise<{ stream: NoiseStream; name: string | null }> {
    const kp = this.keyFor(key);
    const s = this.node().connect(key, { keyPair: kp });
    s.on('error', () => undefined);
    await new Promise<void>((resolve, reject) => {
      const t = setTimeout(() => {
        s.destroy();
        reject(new JoinError(tx('L\'hôte ne répond pas.'), tx('Vérifie que son serveur est allumé en mode « LocalChunk P2P ».')));
      }, CONNECT_TIMEOUT);
      s.once('open', () => {
        clearTimeout(t);
        resolve();
      });
      s.once('close', () => {
        clearTimeout(t);
        reject(new JoinError(tx('Connexion refusée par l\'hôte.'), tx('Le code a peut-être changé, ou tu as été retiré par l\'hôte.')));
      });
    });
    sendLine(s, { t: 'hello', v: PROTOCOL_VERSION, proof: proof(this.authKey!, 'client', key, kp.publicKey), name: this.playerName ?? undefined });
    const { msg } = await readLine(s, 15_000).catch(() => {
      throw new JoinError(tx('L\'hôte n\'a pas répondu.'), tx('Réessaie dans un instant.'));
    });
    if (msg.t === 'deny') {
      s.destroy();
      throw msg.reason === 'code' ? new JoinError(tx('Code refusé par le serveur.'), tx('Vérifie le code ou demande un nouveau lien à l\'hôte.')) : new JoinError(tx('Version de LocalChunk incompatible.'), tx('Mettez LocalChunk à jour des deux côtés.'));
    }
    // L'hôte doit lui aussi prouver qu'il connaît le code (protège contre un faux serveur).
    if (msg.t !== 'welcome' || !proofOk(proof(this.authKey!, 'server', key, kp.publicKey), msg.proof)) {
      s.destroy();
      throw new JoinError(tx('Ce serveur n\'a pas prouvé qu\'il connaît le code : connexion refusée.'), tx('Ce n\'est peut-être pas le bon serveur. Demande un lien à l\'hôte.'));
    }
    return { stream: s, name: cleanName(msg.name) };
  }

  private watchSpare(s: NoiseStream): void {
    s.once('close', () => {
      if (this.spare !== s) return;
      this.spare = null;
      // Réserve fermée (hôte arrêté, code changé, ou simple inactivité) : on vérifie, au lieu d'afficher « joignable » à tort.
      if (!this.serverKey || this.view.state !== 'connected') return;
      this.set({ mc: null });
      void this.probe();
    });
  }

  private async takeStream(): Promise<NoiseStream> {
    const s = this.spare;
    this.spare = null;
    // Réserve suivante préparée en arrière-plan : la prochaine connexion Minecraft sera immédiate.
    const refill = () => {
      if (!this.serverKey || this.spare) return;
      this.openAuthed(this.serverKey).then((n) => {
        if (this.serverKey && !this.spare) {
          this.spare = n.stream;
          this.watchSpare(n.stream);
        } else n.stream.destroy();
      }, () => undefined);
    };
    if (s && !s.destroyed) {
      refill();
      return s;
    }
    const fresh = (await this.openAuthed(this.serverKey!)).stream;
    refill();
    return fresh;
  }

  /** Ouvre le port sur 127.0.0.1 ET ::1 : selon le PC, « localhost » est résolu en IPv4 ou en IPv6. */
  private listenOn(port: number, host: string): Promise<net.Server> {
    return new Promise((resolve, reject) => {
      const srv = net.createServer((sock) => void this.bridge(sock));
      srv.once('error', reject);
      // Boucle locale uniquement : personne d'autre sur ton réseau ne peut utiliser ce pont.
      srv.listen({ port, host, ipv6Only: host === '::1' }, () => {
        srv.off('error', reject);
        resolve(srv);
      });
    });
  }

  private async listen(preferred: number): Promise<number> {
    for (const p of [preferred, ...Array.from({ length: 10 }, (_, i) => 25566 + i), 0]) {
      let v4: net.Server;
      try {
        v4 = await this.listenOn(p, '127.0.0.1');
      } catch {
        continue; // port occupé : suivant
      }
      const port = (v4.address() as net.AddressInfo).port;
      try {
        this.locals = [v4, await this.listenOn(port, '::1')];
        return port;
      } catch (e) {
        const code = (e as NodeJS.ErrnoException).code;
        // IPv6 absent du PC : IPv4 seul suffit. Port pris en IPv6 par un autre programme : on change de port,
        // sinon Minecraft pourrait se connecter à ce programme au lieu de LocalChunk.
        if (code === 'EADDRNOTAVAIL' || code === 'EAFNOSUPPORT') {
          this.locals = [v4];
          return port;
        }
        await new Promise<void>((r) => v4.close(() => r()));
      }
    }
    throw new JoinError(tx('Aucun port local disponible.'), tx('Ferme les autres programmes Minecraft puis réessaie.'));
  }

  /**
   * Vérifie de bout en bout que le serveur Minecraft de l'hôte répond (requête officielle « statut »,
   * comme la liste des serveurs de Minecraft), en passant par le pont local et le tunnel P2P.
   */
  probe(): Promise<McStatus> {
    const port = this.view.localPort;
    if (!port) return Promise.resolve({ ok: false, version: null, online: null, max: null, error: tx('Pas connecté.') });
    const varint = (n: number) => {
      const out: number[] = [];
      do {
        let x = n & 0x7f;
        n >>>= 7;
        if (n) x |= 0x80;
        out.push(x);
      } while (n);
      return Buffer.from(out);
    };
    const packet = (body: Buffer) => Buffer.concat([varint(body.length + 1), Buffer.from([0]), body]);
    return new Promise((resolve) => {
      let finished = false;
      const done = (r: McStatus) => {
        // Une seule issue : la fermeture qui suit une réponse réussie ne doit pas l'écraser.
        if (finished) return;
        finished = true;
        clearTimeout(t);
        sock.destroy();
        const mc = !r.ok && this.hostLost ? { ...r, error: tx('L\'hôte ne répond pas.'), hostLost: true } : r;
        this.set({ mc });
        resolve(mc);
      };
      const sock = net.connect(port, '127.0.0.1', () => {
        const host = Buffer.from('localhost');
        sock.write(packet(Buffer.concat([varint(767), varint(host.length), host, Buffer.from([port >> 8, port & 0xff]), varint(1)])));
        sock.write(packet(Buffer.alloc(0)));
      });
      let buf = Buffer.alloc(0);
      sock.on('data', (d: Buffer) => {
        buf = Buffer.concat([buf, d]);
        if (buf.length > 1024 * 1024) return done({ ok: false, version: null, online: null, max: null, error: tx('Réponse trop grande.') });
        // Format Minecraft : longueur du paquet, identifiant, longueur du texte, puis le JSON (varints).
        const readVarint = (at: number): [number, number] | null => {
          let n = 0;
          for (let k = 0; k < 5; k++) {
            if (at + k >= buf.length) return null;
            const b = buf[at + k]!;
            n |= (b & 0x7f) << (7 * k);
            if (!(b & 0x80)) return [n >>> 0, at + k + 1];
          }
          return null;
        };
        const len = readVarint(0);
        if (!len || buf.length < len[1] + len[0]) return; // paquet pas encore complet
        const id = readVarint(len[1]);
        const strLen = id && readVarint(id[1]);
        if (!id || !strLen || id[0] !== 0) return done({ ok: false, version: null, online: null, max: null, error: tx('Réponse inattendue du serveur.') });
        try {
          const st = JSON.parse(buf.subarray(strLen[1], strLen[1] + strLen[0]).toString('utf8')) as { version?: { name?: unknown }; players?: { online?: unknown; max?: unknown } };
          const num = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) ? x : null);
          done({ ok: true, version: typeof st.version?.name === 'string' ? st.version.name.slice(0, 60) : null, online: num(st.players?.online), max: num(st.players?.max), error: null });
        } catch {
          done({ ok: false, version: null, online: null, max: null, error: tx('Réponse illisible du serveur.') });
        }
      });
      sock.on('error', () => done({ ok: false, version: null, online: null, max: null, error: tx('Le serveur Minecraft de l\'hôte ne répond pas (éteint, en démarrage, ou mauvais port).') }));
      sock.on('close', () => done({ ok: false, version: null, online: null, max: null, error: tx('Le serveur Minecraft de l\'hôte a fermé la connexion.') }));
      const t = setTimeout(() => done({ ok: false, version: null, online: null, max: null, error: tx('Le serveur Minecraft de l\'hôte ne répond pas.') }), CONNECT_TIMEOUT + 5_000);
    });
  }

  private async bridge(sock: net.Socket): Promise<void> {
    sock.setNoDelay(true);
    sock.pause();
    this.live.add(sock);
    this.emit('changed', this.getView());
    const end = () => {
      if (this.live.delete(sock)) this.emit('changed', this.getView());
    };
    sock.on('close', end);
    sock.on('error', () => sock.destroy());
    let s: NoiseStream;
    try {
      s = await this.takeStream();
      this.hostLost = false;
    } catch (e) {
      this.hostLost = true;
      this.log(`p2p: flux impossible (${(e as Error).message})`);
      sock.destroy();
      return;
    }
    const kill = () => {
      sock.destroy();
      s.destroy();
    };
    s.on('close', kill);
    sock.on('close', kill);
    sendLine(s, { t: 'open' });
    s.pipe(sock);
    sock.pipe(s as unknown as NodeJS.WritableStream);
    s.resume();
    sock.resume();
  }

  async leave(): Promise<void> {
    this.serverKey = null;
    this.spare?.destroy();
    this.spare = null;
    for (const s of this.live) s.destroy();
    this.live.clear();
    await Promise.all(this.locals.map((l) => new Promise<void>((r) => l.close(() => r()))));
    this.locals = [];
    if (this.view.state !== 'idle') this.set({ state: 'idle', localPort: null, connections: 0 });
  }

  async destroy(): Promise<void> {
    await this.leave();
    await this.dht?.destroy().catch(() => undefined);
    this.dht = null;
  }
}
