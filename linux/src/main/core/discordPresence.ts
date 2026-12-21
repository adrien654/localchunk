/**
 * Activité Discord (« Joue à LocalChunk » avec le logo et le temps écoulé) sur le profil de l'utilisateur.
 *
 *  - Passe par le Discord installé sur ce PC (canal local « discord-ipc ») : aucune connexion réseau, aucun compte,
 *    aucun jeton. Sans Discord ouvert, il ne se passe rien.
 *  - Ne montre JAMAIS le nom du serveur, le code, l'adresse ni les joueurs : un profil Discord est public.
 *  - Désactivable dans l'application (enregistré dans discord-presence.json).
 */
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as path from 'node:path';

/** Identifiant public de l'application « LocalChunk » sur Discord (ce n'est pas un secret). */
const CLIENT_ID = '1584615605082918954';
const LOGO = 'https://localchunk.com/assets/icon.png';
const RETRY_MS = 30_000;
const MAX_FRAME = 64 * 1024;
const enum Op { Handshake = 0, Frame = 1, Close = 2, Ping = 3, Pong = 4 }

export function encodeFrame(op: number, payload: unknown): Buffer {
  const body = Buffer.from(JSON.stringify(payload), 'utf8');
  const head = Buffer.alloc(8);
  head.writeUInt32LE(op, 0);
  head.writeUInt32LE(body.length, 4);
  return Buffer.concat([head, body]);
}

/** Découpe les trames complètes ; « rest » est le début de la suivante. Taille anormale : exception. */
export function decodeFrames(buf: Buffer): { frames: { op: number; data: unknown }[]; rest: Buffer } {
  const frames: { op: number; data: unknown }[] = [];
  let at = 0;
  while (buf.length - at >= 8) {
    const len = buf.readUInt32LE(at + 4);
    if (len > MAX_FRAME) throw new Error('trame Discord trop grande');
    if (buf.length - at - 8 < len) break;
    frames.push({ op: buf.readUInt32LE(at), data: JSON.parse(buf.toString('utf8', at + 8, at + 8 + len)) });
    at += 8 + len;
  }
  return { frames, rest: buf.subarray(at) };
}

export function activity(startedAt: number): Record<string, unknown> {
  return {
    timestamps: { start: startedAt },
    assets: { large_image: LOGO, large_text: 'LocalChunk' },
    buttons: [{ label: 'localchunk.com', url: 'https://localchunk.com' }],
  };
}

/** Canaux possibles : Discord en ouvre un, numéroté de 0 à 9. */
export function ipcPaths(platform: NodeJS.Platform = process.platform, env: NodeJS.ProcessEnv = process.env): string[] {
  const n = Array.from({ length: 10 }, (_, i) => i);
  if (platform === 'win32') return n.map((i) => `\\\\?\\pipe\\discord-ipc-${i}`);
  const base = env.XDG_RUNTIME_DIR || env.TMPDIR || '/tmp';
  return ['', 'app/com.discordapp.Discord', 'snap.discord'].flatMap((d) => n.map((i) => path.posix.join(base, d, `discord-ipc-${i}`)));
}

export class DiscordPresence {
  private readonly file: string;
  private readonly startedAt = Date.now();
  private on = true;
  private sock: net.Socket | null = null;
  private timer: NodeJS.Timeout | null = null;
  private busy = false;

  constructor(dataDir: string, private readonly log: (m: string) => void, private readonly paths: string[] = ipcPaths(), private readonly retryMs = RETRY_MS) {
    this.file = path.join(dataDir, 'discord-presence.json');
    try {
      this.on = (JSON.parse(fs.readFileSync(this.file, 'utf8')) as { on?: boolean }).on !== false;
    } catch {
      /* défaut : activé */
    }
  }

  isOn(): boolean {
    return this.on;
  }

  start(): void {
    if (!this.on || this.timer) return;
    void this.connect();
    // Discord peut être ouvert (ou relancé) après LocalChunk.
    this.timer = setInterval(() => void this.connect(), this.retryMs);
    this.timer.unref();
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    // Discord efface l'activité dès que le canal est fermé.
    this.sock?.destroy();
    this.sock = null;
  }

  setOn(on: boolean): { on: boolean } {
    this.on = on;
    try {
      fs.writeFileSync(this.file, JSON.stringify({ on }));
    } catch (e) {
      this.log(`activité Discord : réglage non enregistré (${String(e)})`);
    }
    if (on) this.start();
    else this.stop();
    return { on };
  }

  private async connect(): Promise<void> {
    if (this.sock || this.busy) return;
    this.busy = true;
    try {
      for (const p of this.paths) {
        const s = await new Promise<net.Socket | null>((resolve) => {
          const c = net.createConnection(p);
          c.once('connect', () => resolve(c));
          c.once('error', () => resolve(null));
        });
        if (!s) continue;
        if (!this.timer) s.destroy(); // désactivé entre-temps
        else this.attach(s);
        return;
      }
    } finally {
      this.busy = false;
    }
  }

  private attach(s: net.Socket): void {
    this.sock = s;
    let rest: Buffer = Buffer.alloc(0);
    s.on('error', () => undefined);
    s.on('close', () => {
      if (this.sock === s) this.sock = null;
    });
    s.on('data', (d) => {
      try {
        const r = decodeFrames(Buffer.concat([rest, d as Buffer]));
        rest = r.rest;
        for (const f of r.frames) {
          const data = f.data as { evt?: string; data?: { message?: string } } | null;
          if (f.op === Op.Ping) s.write(encodeFrame(Op.Pong, f.data));
          else if (f.op === Op.Close) s.destroy();
          else if (data?.evt === 'READY') s.write(encodeFrame(Op.Frame, { cmd: 'SET_ACTIVITY', args: { pid: process.pid, activity: activity(this.startedAt) }, nonce: String(this.startedAt) }));
          else if (data?.evt === 'ERROR') this.log(`activité Discord refusée : ${String(data.data?.message).slice(0, 200)}`);
          else this.log('activité Discord affichée');
        }
      } catch {
        s.destroy();
      }
    });
    s.write(encodeFrame(Op.Handshake, { v: 1, client_id: CLIENT_ID }));
  }
}
