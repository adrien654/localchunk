/**
 * LocalChunk P2P — protocole commun au serveur (hôte) et à l'app client (invité).
 *
 * Transport : HyperDHT (réseau P2P public et décentralisé, sans compte, sans serveur à héberger).
 * Le DHT sert uniquement d'annuaire et à « percer » les box (NAT) ; le trafic va ensuite en direct
 * d'un PC à l'autre, chiffré de bout en bout (Noise, clés Ed25519).
 *
 * Authentification : le code « XXXX-XXXX » (40 bits) généré par l'hôte.
 *  - Il est étiré par scrypt (lent, 32 Mo) : très coûteux à retrouver par force brute à partir de ce
 *    qui circule sur le DHT (le « sujet » publié).
 *  - Preuve MUTUELLE liée aux deux clés publiques du canal Noise : un invité prouve qu'il connaît le
 *    code, l'hôte aussi (un faux hôte qui ne connaît pas le code est rejeté). Rejouer une preuve sur
 *    une autre connexion est impossible (elle dépend des clés de CETTE connexion).
 *  - Le lien contient en plus la clé publique de l'hôte : identité épinglée, pas de recherche.
 */
import { createHmac, randomInt, scrypt as scryptCb, timingSafeEqual, createHash } from 'node:crypto';
import { t } from '../../shared/i18n';

export const PROTOCOL_VERSION = 1;
/** Alphabet sans caractères ambigus (pas de I, L, O, U). 32 symboles = 5 bits chacun. */
const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
export const CODE_RE = /^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$/;
export const KEY_RE = /^[0-9a-f]{64}$/;
/** Taille max d'une ligne de contrôle (avant le passage en flux brut Minecraft). */
export const MAX_LINE = 2048;

export function generateCode(): string {
  let s = '';
  for (let i = 0; i < 8; i++) s += ALPHABET[randomInt(32)];
  return `${s.slice(0, 4)}-${s.slice(4)}`;
}

/** Saisie tolérante : minuscules, espaces, O→0, I/L→1. Renvoie null si invalide. */
export function normalizeCode(input: string): string | null {
  if (typeof input !== 'string' || input.length > 40) return null;
  const raw = input.toUpperCase().replace(/[\s-]/g, '').replace(/O/g, '0').replace(/[IL]/g, '1');
  if (raw.length !== 8) return null;
  const c = `${raw.slice(0, 4)}-${raw.slice(4)}`;
  return CODE_RE.test(c) ? c : null;
}

export interface Derived {
  /** Publié sur le DHT pour être trouvé avec le code seul. */
  topic: Buffer;
  /** Ne quitte jamais la machine : sert aux preuves HMAC. */
  authKey: Buffer;
}

const kdfCache = new Map<string, Promise<Derived>>();
export function deriveFromCode(code: string): Promise<Derived> {
  const c = normalizeCode(code);
  if (!c) return Promise.reject(new Error(t('code invalide')));
  let p = kdfCache.get(c);
  if (!p) {
    p = new Promise<Derived>((resolve, reject) => {
      // N=2^15, r=8 : ~32 Mo et ~60-120 ms par essai. Même sel pour tous (l'invité n'a que le code) : une
      // recherche vise tous les hôtes à la fois. Hors de portée d'un particulier, pas d'un gros parc de machines :
      // code court choisi pour rester facile à dicter, la whitelist reste la vraie barrière.
      scryptCb(c, 'localchunk/v1/kdf', 64, { N: 1 << 15, r: 8, p: 1, maxmem: 64 * 1024 * 1024 }, (err, key) => {
        if (err) return reject(err);
        resolve({
          topic: createHash('sha256').update('localchunk/v1/topic').update(key.subarray(0, 32)).digest(),
          authKey: Buffer.from(key.subarray(32, 64)),
        });
      });
    });
    kdfCache.set(c, p);
    if (kdfCache.size > 16) kdfCache.delete(kdfCache.keys().next().value!);
  }
  return p;
}

/** Preuve liée au rôle ET aux deux clés de la connexion Noise. */
export function proof(authKey: Buffer, role: 'client' | 'server', serverKey: Buffer, clientKey: Buffer): string {
  return createHmac('sha256', authKey).update(`localchunk/v1/${role}`).update(serverKey).update(clientKey).digest('hex');
}

export function proofOk(expectedHex: string, got: unknown): boolean {
  if (typeof got !== 'string' || !/^[0-9a-f]{64}$/.test(got)) return false;
  return timingSafeEqual(Buffer.from(expectedHex, 'hex'), Buffer.from(got, 'hex'));
}

// ---------------------------------------------------------------------------
// Lien d'invitation : localchunk://join?s=<clé hôte hex>&c=<CODE>&n=<nom affiché>
// ---------------------------------------------------------------------------
export interface Invite {
  serverKey: string | null;
  code: string;
  name: string | null;
}

export function cleanName(n: unknown): string | null {
  if (typeof n !== 'string') return null;
  const s = n.replace(/[^\p{L}\p{N} _\-'.!]/gu, '').trim().slice(0, 40);
  return s || null;
}

export function makeLink(serverKeyHex: string, code: string, name: string): string {
  const q = new URLSearchParams({ s: serverKeyHex, c: code });
  const n = cleanName(name);
  if (n) q.set('n', n);
  return `localchunk://join?${q.toString()}`;
}

/** Accepte un lien complet ou un code seul. null = rien d'exploitable. */
export function parseInvite(input: string): Invite | null {
  if (typeof input !== 'string') return null;
  const t = input.trim();
  if (t.length > 400) return null;
  const code = normalizeCode(t);
  if (code) return { serverKey: null, code, name: null };
  let u: URL;
  try {
    u = new URL(t);
  } catch {
    return null;
  }
  if (u.protocol !== 'localchunk:') return null;
  const where = (u.hostname || u.pathname.replace(/^\/+/, '')).toLowerCase();
  if (where !== 'join') return null;
  const s = (u.searchParams.get('s') ?? '').toLowerCase();
  const c = normalizeCode(u.searchParams.get('c') ?? '');
  if (!c || (s && !KEY_RE.test(s))) return null;
  return { serverKey: s || null, code: c, name: cleanName(u.searchParams.get('n')) };
}

// ---------------------------------------------------------------------------
// Lecture d'UNE ligne JSON de contrôle, puis restitution des octets suivants (flux Minecraft).
// ---------------------------------------------------------------------------
export interface Duplex extends NodeJS.EventEmitter {
  write(b: Buffer | string): unknown;
  destroy(e?: Error): unknown;
  pause(): unknown;
  resume(): unknown;
}

export function readLine(stream: Duplex, timeoutMs: number): Promise<{ msg: Record<string, unknown>; rest: Buffer }> {
  return new Promise((resolve, reject) => {
    let buf = Buffer.alloc(0);
    const done = (err: Error | null, v?: { msg: Record<string, unknown>; rest: Buffer }) => {
      clearTimeout(timer);
      // Pause AVANT de retirer l'écouteur : sinon les octets Minecraft suivants seraient perdus.
      stream.pause();
      stream.off('data', onData);
      stream.off('close', onClose);
      stream.off('error', onClose);
      if (err) reject(err);
      else resolve(v!);
    };
    const onClose = () => done(new Error(t('connexion fermée')));
    const onData = (chunk: Buffer) => {
      buf = Buffer.concat([buf, chunk]);
      const nl = buf.indexOf(0x0a);
      if (nl === -1) {
        if (buf.length > MAX_LINE) done(new Error(t('ligne trop longue')));
        return;
      }
      if (nl > MAX_LINE) return done(new Error(t('ligne trop longue')));
      try {
        const msg = JSON.parse(buf.subarray(0, nl).toString('utf8')) as unknown;
        if (!msg || typeof msg !== 'object' || Array.isArray(msg)) return done(new Error(t('message invalide')));
        done(null, { msg: msg as Record<string, unknown>, rest: buf.subarray(nl + 1) });
      } catch {
        done(new Error(t('message invalide')));
      }
    };
    const timer = setTimeout(() => done(new Error(t('délai dépassé'))), timeoutMs);
    stream.on('data', onData);
    stream.on('close', onClose);
    stream.on('error', onClose);
    stream.resume();
  });
}

export function sendLine(stream: Duplex, msg: Record<string, unknown>): void {
  stream.write(`${JSON.stringify(msg)}\n`);
}

export const shortKey = (hex: string) => `${hex.slice(0, 4)}…${hex.slice(-4)}`.toUpperCase();
