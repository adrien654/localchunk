import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { EventEmitter } from 'node:events';
import { StringDecoder } from 'node:string_decoder';
import type { LogLine } from '../../shared/types';
import { sanitizeCommand } from './validate';
import { system32 } from './winpaths';
import { t } from '../../shared/i18n';

const ANSI = /\x1b\[[0-9;?]*[ -\/]*[@-~]/g;
const MAX_LOG_LINES = 3000;

export type ProcState = 'starting' | 'running' | 'stopping' | 'exited';

export interface ProcExit {
  code: number | null;
  signal: string | null;
  /** true si l'arrêt a été demandé (stop), false = arrêt inattendu (crash). */
  requested: boolean;
  killed: boolean;
}

/**
 * Un processus Java de serveur Minecraft.
 * - lancé sans shell, arguments en tableau ;
 * - commandes envoyées par l'entrée standard (pas de RCON) ;
 * - arrêt propre par la commande « stop », arrêt forcé seulement après délai.
 */
/**
 * Arrivées et départs de joueurs dans la console. Vanilla/Paper : « ]: Sam joined the game ».
 * Forge/NeoForge : « ]: System chat: Sam joined the game ». La ligne est reconnue EN ENTIER, depuis
 * l'en-tête du journal : un message de chat (« <Sam> ]: Bob joined the game ») ne peut pas se faire passer
 * pour une arrivée.
 */
export const PLAYER_JOINED = /^(?:\[[^\]]*\] ?)+: (?:System chat: )?([A-Za-z0-9_]{3,16}) joined the game\s*$/;
export const PLAYER_LEFT = /^(?:\[[^\]]*\] ?)+: (?:System chat: )?([A-Za-z0-9_]{3,16}) left the game\s*$/;

export class ServerProcess extends EventEmitter {
  private child: ChildProcessWithoutNullStreams | null = null;
  private logs: LogLine[] = [];
  private stopRequested = false;
  private killed = false;
  state: ProcState = 'starting';
  readonly players = new Set<string>();
  private exitPromise: Promise<ProcExit> | null = null;

  constructor(readonly serverId: string) {
    super();
  }

  get pid(): number | null {
    return this.child?.pid ?? null;
  }

  start(javaExe: string, args: string[], cwd: string): void {
    const child = spawn(javaExe, args, {
      cwd,
      shell: false,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: sanitizedEnv(),
    });
    this.child = child;
    this.exitPromise = new Promise<ProcExit>((resolve) => {
      child.on('error', (err) => {
        this.pushLine(t('Impossible de lancer Java : {0}', err.message), 'app');
      });
      child.on('close', (code, signal) => {
        this.state = 'exited';
        this.players.clear();
        const exit: ProcExit = { code, signal, requested: this.stopRequested, killed: this.killed };
        this.emit('exit', exit);
        resolve(exit);
      });
    });
    // Commande envoyée à un serveur qui vient de mourir : sans cet écouteur, l'erreur ferait planter l'application.
    child.stdin.on('error', () => undefined);
    this.attach(child.stdout, 'out');
    this.attach(child.stderr, 'err');
  }

  private attach(stream: NodeJS.ReadableStream, kind: 'out' | 'err'): void {
    const dec = new StringDecoder('utf8');
    let buf = '';
    stream.on('data', (chunk: Buffer) => {
      buf += dec.write(chunk);
      let i: number;
      while ((i = buf.search(/\r?\n/)) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + (buf[i] === '\r' ? 2 : 1));
        this.onLine(line, kind);
      }
      if (buf.length > 64 * 1024) {
        this.onLine(buf, kind);
        buf = '';
      }
    });
    stream.on('end', () => {
      buf += dec.end();
      if (buf) this.onLine(buf, kind);
    });
  }

  private onLine(raw: string, kind: 'out' | 'err'): void {
    const text = raw.replace(ANSI, '').replace(/[\x00-\x08\x0b-\x1f\x7f]/g, '');
    this.pushLine(text, kind);
    if (this.state === 'starting' && /\]: Done \([0-9.,]+s\)!/.test(text)) {
      this.state = 'running';
      this.emit('ready');
    }
    const joined = PLAYER_JOINED.exec(text);
    if (joined) {
      this.players.add(joined[1]!);
      this.emit('players', { kind: 'join', name: joined[1]! });
    }
    const left = PLAYER_LEFT.exec(text);
    if (left) {
      this.players.delete(left[1]!);
      this.emit('players', { kind: 'leave', name: left[1]! });
    }
  }

  pushLine(text: string, stream: LogLine['stream']): void {
    const line: LogLine = { serverId: this.serverId, t: Date.now(), text, stream };
    this.logs.push(line);
    if (this.logs.length > MAX_LOG_LINES) this.logs.splice(0, this.logs.length - MAX_LOG_LINES);
    this.emit('line', line);
  }

  getLogs(): LogLine[] {
    return this.logs.slice();
  }

  /** Envoie une commande (validée : une seule ligne). */
  send(command: string): void {
    const cmd = sanitizeCommand(command);
    if (!this.child || this.state === 'exited' || !this.child.stdin.writable) throw new Error('not running');
    this.child.stdin.write(`${cmd}\n`, 'utf8');
  }

  /** Attend une ligne de log correspondant au motif. */
  waitForLine(re: RegExp, timeoutMs: number): Promise<boolean> {
    return new Promise((resolve) => {
      const onLine = (l: LogLine) => {
        if (re.test(l.text)) finish(true);
      };
      const onExit = () => finish(false);
      const timer = setTimeout(() => finish(false), timeoutMs);
      const finish = (v: boolean) => {
        clearTimeout(timer);
        this.off('line', onLine);
        this.off('exit', onExit);
        resolve(v);
      };
      this.on('line', onLine);
      this.on('exit', onExit);
    });
  }

  waitExit(): Promise<ProcExit> {
    return this.exitPromise ?? Promise.resolve({ code: null, signal: null, requested: true, killed: false });
  }

  /**
   * Arrêt propre : « stop » (le serveur sauvegarde le monde), puis attente.
   * Si le serveur ne s'arrête pas dans le délai, il est tué (dernier recours, signalé dans les logs).
   */
  async stop(timeoutMs = 120_000): Promise<ProcExit> {
    if (!this.child || this.state === 'exited') return this.waitExit();
    this.stopRequested = true;
    this.state = 'stopping';
    try {
      this.send('stop');
    } catch {
      /* stdin fermé : on attend quand même la fin */
    }
    const exit = this.waitExit();
    const timedOut = await Promise.race([exit.then(() => false), new Promise<boolean>((r) => setTimeout(() => r(true), timeoutMs))]);
    if (timedOut) {
      this.pushLine(t('Le serveur ne répond pas à la commande stop : arrêt forcé (le monde peut ne pas être entièrement sauvegardé).'), 'app');
      this.kill();
    }
    return exit;
  }

  kill(): void {
    if (this.child && this.state !== 'exited') {
      this.killed = true;
      this.stopRequested = true;
      this.child.kill();
    }
  }
}

/**
 * Environnement minimal transmis à Java : on évite de propager des variables
 * inutiles (et d'éventuels secrets présents dans l'environnement de l'app).
 */
export function sanitizedEnv(): NodeJS.ProcessEnv {
  const keep = process.platform === 'win32'
    ? ['SystemRoot', 'SYSTEMROOT', 'windir', 'TEMP', 'TMP', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'HOMEDRIVE', 'HOMEPATH', 'COMPUTERNAME', 'USERNAME', 'NUMBER_OF_PROCESSORS', 'PROCESSOR_ARCHITECTURE', 'OS', 'PATHEXT', 'ComSpec']
    : ['HOME', 'USER', 'LOGNAME', 'LANG', 'LC_ALL', 'TMPDIR', 'TZ'];
  const env: NodeJS.ProcessEnv = {};
  for (const k of keep) if (process.env[k] !== undefined) env[k] = process.env[k];
  // Linux : chemins système fixes (pas le PATH de l'utilisateur, qui pourrait être modifié).
  env.PATH = process.platform === 'win32' ? system32() : '/usr/local/bin:/usr/bin:/bin';
  return env;
}
