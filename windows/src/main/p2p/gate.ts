import { Transform } from 'node:stream';

/**
 * Filtre entre un invité P2P et le serveur Minecraft de l'hôte : seul le protocole Minecraft passe, à un
 * débit raisonnable. L'invité ne choisit ni l'adresse ni le port (toujours 127.0.0.1:<port du serveur>).
 */
const MAX_HANDSHAKE = 1200;

function varint(b: Buffer, at: number): { v: number; next: number } | 'more' | 'bad' {
  let v = 0;
  for (let i = 0; i < 5; i++) {
    if (at + i >= b.length) return 'more';
    const x = b[at + i]!;
    v |= (x & 0x7f) << (7 * i);
    if (!(x & 0x80)) return { v: v >>> 0, next: at + i + 1 };
  }
  return 'bad';
}

/** Premier paquet d'une connexion Minecraft (« handshake », ou ancien ping 0xFE). */
export function checkHandshake(b: Buffer): 'ok' | 'more' | 'bad' {
  if (!b.length) return 'more';
  if (b[0] === 0xfe) return 'ok';
  const len = varint(b, 0);
  if (typeof len === 'string') return len;
  if (len.v < 5 || len.v > MAX_HANDSHAKE) return 'bad';
  const end = len.next + len.v;
  if (b.length > len.next && b[len.next] !== 0) return 'bad';
  if (b.length < end) return 'more';
  const p = b.subarray(0, end);
  const proto = varint(p, len.next + 1);
  if (typeof proto === 'string') return 'bad';
  const host = varint(p, proto.next);
  if (typeof host === 'string') return 'bad';
  const next = varint(p, host.next + host.v + 2);
  if (typeof next === 'string' || next.next !== end) return 'bad';
  return next.v >= 1 && next.v <= 3 ? 'ok' : 'bad';
}

/** Débit partagé par toutes les connexions d'un même invité. */
export class Bucket {
  private tokens: number;
  private last = Date.now();
  constructor(private readonly rate: number, private readonly burst: number) {
    this.tokens = burst;
  }
  /** Attente (ms) avant de laisser passer n octets. */
  take(n: number, now = Date.now()): number {
    this.tokens = Math.min(this.burst, this.tokens + ((now - this.last) / 1000) * this.rate);
    this.last = now;
    this.tokens -= n;
    return this.tokens >= 0 ? 0 : Math.ceil((-this.tokens / this.rate) * 1000);
  }
}

export function throttle(bucket: Bucket): Transform {
  return new Transform({
    transform(chunk: Buffer, _enc, cb) {
      const wait = bucket.take(chunk.length);
      if (wait) setTimeout(() => cb(null, chunk), wait);
      else cb(null, chunk);
    },
  });
}
