import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { EventEmitter } from 'node:events';
import * as crypto from 'node:crypto';
import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import type { PlayitTunnel, PlayitView } from '../../shared/types';
import { UserError, describeForLog } from './errors';
import { downloadFile, postJson } from './download';
import { pathExists, sha256File } from './fsSafe';
import { sanitizedEnv } from './process';
import { t } from '../../shared/i18n';

/**
 * Agent officiel playit.gg, version figée et vérifiée (16/12/2026) :
 * binaire signé Authenticode « Developed Methods LLC », empreinte SHA-256 publiée par GitHub.
 * Mettre à jour = changer ces trois valeurs après vérification.
 */
export const PLAYITD = {
  version: '2.1.1',
  url: 'https://github.com/playit-cloud/playit-agent/releases/download/v2.1.1/playitd-windows-x86_64-signed.exe',
  sha256: '7b39d362b045b929e93c52a389172bfc0f323c4e0578255854391a9478d0b636',
  size: 7_911_008,
};

const API = 'https://api.playit.gg';
const IPC_VERSION = 3;

/** Stockage chiffré de la clé (Electron safeStorage côté app ; jamais en clair sur le disque hors exécution). */
export interface SecretBox {
  save(secret: string): Promise<void>;
  load(): Promise<string | null>;
  clear(): Promise<void>;
}

type ApiResult<S, F> = { status: 'success'; data: S } | { status: 'fail'; data: F } | { status: 'error'; data: { type: string; message: unknown } };

export function isValidSecret(s: unknown): s is string {
  return typeof s === 'string' && /^[0-9a-fA-F]{32,512}$/.test(s);
}

/** Destination d'un tunnel « hôte:port » → { host, port } (gère [::1]:port). */
export function parseDestination(dest: string): { host: string; port: number } | null {
  const m = /^\[([^\]]+)\]:(\d{1,5})$/.exec(dest) ?? /^([^:\s]+):(\d{1,5})$/.exec(dest);
  if (!m) return null;
  const port = Number(m[2]);
  if (port < 1 || port > 65535) return null;
  return { host: m[1]!.toLowerCase(), port };
}

/**
 * Règle de sécurité : un tunnel n'est accepté que s'il pointe vers CE PC (127.0.0.1 / localhost / ::1)
 * ET vers le port d'un serveur Minecraft réglé en mode playit. Sinon l'agent est arrêté.
 */
export function findForbiddenTunnels(tunnels: { display_address: string; destination: string }[], allowedPorts: Set<number>): string[] {
  const bad: string[] = [];
  for (const t of tunnels) {
    const d = parseDestination(t.destination);
    const local = d && ['127.0.0.1', 'localhost', '::1'].includes(d.host);
    if (!d || !local || !allowedPorts.has(d.port)) bad.push(`${t.display_address} → ${t.destination}`);
  }
  return bad;
}

interface TunnelState {
  id: string;
  display_address: string;
  destination: string;
  is_disabled: boolean;
  disabled_reason: string | null;
}
interface AgentState {
  version: string;
  tunnels: TunnelState[];
  pending_tunnels: { id: string; status_msg: string }[];
  notices: { priority: string; message: string; resolve_link: string | null }[];
  account_status: 'unknown' | 'guest' | 'email_not_verified' | 'verified';
}
type Lifecycle =
  | { state: 'waiting_for_secret' | 'starting' | 'stopping' }
  | { state: 'has_invalid_secret' | 'disabled_over_limit' | 'error'; data: { code: string; message: string } }
  | { state: 'running'; data: AgentState };

export class PlayitService extends EventEmitter {
  private child: ChildProcessWithoutNullStreams | null = null;
  private wanted = false;
  private reqId = 0;
  private buf = '';
  private restarts: number[] = [];
  private restartTimer: NodeJS.Timeout | null = null;
  private claim: { code: string; url: string; cancelled: boolean } | null = null;
  private secret: string | null = null;
  /** La clé n'est envoyée qu'UNE fois par démarrage de l'agent. */
  private provisioned = false;
  /** Derniers tunnels annoncés par l'agent en marche. */
  private lastTunnels: TunnelState[] = [];
  private view: PlayitView = { linked: false, phase: 'off', message: null, accountStatus: null, tunnels: [], pending: [], notices: [], claimUrl: null, agentVersion: PLAYITD.version };

  constructor(
    private readonly dir: string,
    private readonly box: SecretBox,
    /** Ports des serveurs réglés en mode playit (les seuls autorisés dans un tunnel). */
    private readonly allowedPorts: () => Set<number>,
    private readonly log: (m: string) => void,
  ) {
    super();
  }

  private get exe(): string {
    return path.join(this.dir, 'bin', 'playitd.exe');
  }
  private get keyFile(): string {
    return path.join(this.dir, 'run', 'agent.key');
  }

  async init(): Promise<void> {
    this.secret = await this.box.load().catch(() => null);
    if (this.secret && !isValidSecret(this.secret)) this.secret = null;
    this.update({ linked: !!this.secret });
    // Une clé ne doit jamais traîner sur le disque si l'app s'est arrêtée brutalement.
    await fsp.rm(path.join(this.dir, 'run'), { recursive: true, force: true });
  }

  getView(): PlayitView {
    return { ...this.view };
  }

  private update(p: Partial<PlayitView>): void {
    this.view = { ...this.view, ...p };
    this.emit('changed', this.getView());
  }

  // -------------------------------------------------------------------------
  // Binaire officiel
  // -------------------------------------------------------------------------
  async ensureBinary(onProgress?: (r: number | null) => void): Promise<void> {
    if ((await pathExists(this.exe)) && (await sha256File(this.exe)) === PLAYITD.sha256) return;
    await fsp.rm(this.exe, { force: true });
    await downloadFile({ url: PLAYITD.url, dest: this.exe, expected: { algo: 'sha256', value: PLAYITD.sha256 }, expectedSize: PLAYITD.size, maxBytes: 50 * 1024 * 1024, onProgress });
    this.log(`agent playit ${PLAYITD.version} téléchargé (SHA-256 vérifié)`);
  }

  // -------------------------------------------------------------------------
  // Liaison du compte (flux officiel « claim » de playit.gg)
  // -------------------------------------------------------------------------
  /** Démarre la liaison : renvoie l'adresse playit.gg à ouvrir dans le navigateur. */
  async startLink(): Promise<string> {
    if (this.claim) return this.claim.url;
    const code = crypto.randomBytes(5).toString('hex');
    const url = `https://playit.gg/claim/${code}`;
    const claim = { code, url, cancelled: false };
    this.claim = claim;
    this.update({ claimUrl: url, message: t('En attente de ta validation sur playit.gg…') });
    void this.runClaim(claim).catch((e) => {
      if (this.claim === claim) {
        this.claim = null;
        const msg = e instanceof UserError ? e.message : t('La liaison avec playit.gg a échoué.');
        this.update({ claimUrl: null, message: msg });
        this.log(`liaison playit échouée: ${describeForLog(e)}`);
      }
    });
    return url;
  }

  cancelLink(): void {
    if (this.claim) this.claim.cancelled = true;
    this.claim = null;
    this.update({ claimUrl: null, message: null });
  }

  private async runClaim(claim: { code: string; cancelled: boolean }): Promise<void> {
    const deadline = Date.now() + 15 * 60_000;
    const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
    // 1) attendre que l'utilisateur ouvre la page et accepte
    for (;;) {
      if (claim.cancelled) return;
      if (Date.now() > deadline) throw new UserError(t('Le délai de liaison est dépassé (15 min).'), t('Recommence la liaison.'));
      const r = await postJson<ApiResult<string, string>>(`${API}/claim/setup`, { code: claim.code, agent_type: 'assignable', version: `LocalChunk playitd ${PLAYITD.version}` }).catch(() => null);
      if (r?.status === 'success') {
        if (r.data === 'UserAccepted') break;
        if (r.data === 'UserRejected') throw new UserError(t('Tu as refusé la liaison sur playit.gg.'), t('Recommence si c\'était une erreur.'));
      } else if (r?.status === 'fail') {
        throw new UserError(r.data === 'CodeExpired' ? t('Le code de liaison a expiré.') : t('playit.gg a refusé le code de liaison.'), t('Recommence la liaison.'));
      }
      await sleep(2000);
    }
    // 2) récupérer la clé de l'agent
    for (let i = 0; i < 60; i++) {
      if (claim.cancelled) return;
      const r = await postJson<ApiResult<{ secret_key: string }, string>>(`${API}/claim/exchange`, { code: claim.code }).catch(() => null);
      if (r?.status === 'success' && isValidSecret(r.data.secret_key)) {
        await this.box.save(r.data.secret_key);
        this.secret = r.data.secret_key;
        this.claim = null;
        this.update({ linked: true, claimUrl: null, phase: 'off', message: t('Compte playit lié.') });
        this.log('compte playit lié (clé chiffrée enregistrée)');
        if (this.wanted) void this.start();
        return;
      }
      if (r?.status === 'fail' && r.data !== 'NotAccepted') throw new UserError(t('playit.gg a refusé de fournir la clé de l\'agent.'), t('Recommence la liaison.'));
      await sleep(2000);
    }
    throw new UserError(t('playit.gg n\'a pas fourni la clé de l\'agent.'), t('Recommence la liaison.'));
  }

  async unlink(): Promise<void> {
    this.cancelLink();
    await this.stop();
    await this.box.clear();
    this.secret = null;
    this.update({ linked: false, phase: 'off', tunnels: [], pending: [], notices: [], accountStatus: null, message: t('Compte délié : la clé a été effacée de ce PC.') });
    this.log('compte playit délié');
  }

  // -------------------------------------------------------------------------
  // Démarrage / arrêt avec les serveurs
  // -------------------------------------------------------------------------
  /** L'agent tourne si et seulement si au moins un serveur en mode playit est allumé. */
  setWanted(wanted: boolean): void {
    if (wanted === this.wanted) return;
    this.wanted = wanted;
    if (wanted) void this.start();
    else void this.stop();
  }

  private async start(): Promise<void> {
    if (this.child || !this.wanted) return;
    if (!this.secret) {
      this.update({ phase: 'off', message: t('Lie ton compte playit dans les Paramètres pour ouvrir le tunnel.') });
      return;
    }
    if (this.view.phase === 'invalid-secret') return; // il faut relier le compte
    try {
      this.update({ phase: 'starting', message: null });
      await this.ensureBinary((r) => this.update({ message: t('Téléchargement de l\'agent playit… {0}', r === null ? '' : Math.round(r * 100) + ' %') }));
    } catch (e) {
      this.update({ phase: 'error', message: e instanceof UserError ? e.message : t('Impossible de préparer l\'agent playit.') });
      return;
    }
    if (!this.wanted || this.child) return;
    await fsp.mkdir(path.dirname(this.keyFile), { recursive: true });
    await fsp.rm(this.keyFile, { force: true });
    // La clé n'est jamais passée en argument (visible dans la liste des processus) : elle est
    // transmise par le canal privé stdin (set_secret), puis le fichier écrit par l'agent est effacé.
    const child = spawn(this.exe, ['--ipc', 'stdio', '--secret-path', this.keyFile, '--log-path', path.join(this.dir, 'logs', 'playitd.log')], {
      cwd: this.dir,
      shell: false,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: sanitizedEnv(),
    });
    this.child = child;
    this.provisioned = false;
    this.buf = '';
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (d: string) => this.onData(d));
    child.stderr.on('data', () => undefined);
    child.stdin.on('error', () => undefined); // agent mort pendant un envoi : « exit » s'en occupe
    child.on('error', (e) => this.log(`agent playit: ${describeForLog(e)}`));
    child.on('exit', (code) => this.onExit(child, code));
    this.log('agent playit démarré');
  }

  /** force : l'agent est tué tout de suite (tunnel interdit), sans lui laisser le temps de s'arrêter seul. */
  async stop(force = false): Promise<void> {
    if (this.restartTimer) clearTimeout(this.restartTimer);
    this.restartTimer = null;
    const child = this.child;
    if (!child) {
      if (!['blocked', 'invalid-secret'].includes(this.view.phase)) this.update({ phase: 'off', tunnels: [], pending: [] });
      return;
    }
    this.child = null;
    this.lastTunnels = [];
    if (force) child.kill();
    else {
      try {
        this.send(child, { type: 'stop' });
        child.stdin.end(); // stdin fermé = arrêt de l'agent
      } catch {
        /* déjà fermé */
      }
    }
    await new Promise<void>((resolve) => {
      const t = setTimeout(() => {
        child.kill();
        resolve();
      }, 5000);
      child.once('exit', () => {
        clearTimeout(t);
        resolve();
      });
    });
    await fsp.rm(this.keyFile, { force: true });
    if (!['blocked', 'invalid-secret'].includes(this.view.phase)) this.update({ phase: 'off', tunnels: [], pending: [], message: null });
    this.log('agent playit arrêté');
  }

  private onExit(child: ChildProcessWithoutNullStreams, code: number | null): void {
    void fsp.rm(this.keyFile, { force: true });
    if (this.child !== child) return; // arrêt demandé
    this.child = null;
    this.lastTunnels = [];
    this.log(`agent playit arrêté de façon inattendue (code ${code})`);
    if (!this.wanted || this.view.phase === 'blocked' || this.view.phase === 'invalid-secret') return;
    // Relance automatique, au plus 5 fois en 10 minutes.
    const now = Date.now();
    this.restarts = this.restarts.filter((t) => now - t < 10 * 60_000);
    if (this.restarts.length >= 5) {
      this.update({ phase: 'error', message: t('L\'agent playit plante en boucle : il a été arrêté.'), tunnels: [] });
      return;
    }
    this.restarts.push(now);
    const delay = [3, 10, 30, 60, 120][this.restarts.length - 1]! * 1000;
    this.update({ phase: 'starting', message: t('L\'agent playit s\'est arrêté : nouvelle tentative dans {0} s.', delay / 1000) });
    this.restartTimer = setTimeout(() => void this.start(), delay);
  }

  private send(child: ChildProcessWithoutNullStreams, request: Record<string, unknown>): void {
    child.stdin.write(`${JSON.stringify({ ipc_version: IPC_VERSION, request_id: ++this.reqId, request })}\n`);
  }

  private onData(d: string): void {
    this.buf += d;
    if (this.buf.length > 4 * 1024 * 1024) this.buf = '';
    let i: number;
    while ((i = this.buf.indexOf('\n')) >= 0) {
      const line = this.buf.slice(0, i).trim();
      this.buf = this.buf.slice(i + 1);
      if (!line) continue;
      let msg: { message_kind: string; data: Record<string, unknown> };
      try {
        msg = JSON.parse(line);
      } catch {
        continue;
      }
      this.onMessage(msg);
    }
  }

  private onMessage(msg: { message_kind: string; data: Record<string, unknown> }): void {
    const child = this.child;
    if (!child) return;
    if (msg.message_kind === 'hello') {
      this.send(child, { type: 'subscribe' });
      return;
    }
    if (msg.message_kind === 'response') {
      const r = msg.data.response as { type: string; data: Record<string, unknown> } | undefined;
      if (r?.type === 'subscribe') {
        const snap = r.data.snapshot as { lifecycle?: Lifecycle } | undefined;
        if (snap?.lifecycle) this.onLifecycle(snap.lifecycle);
      } else if (r?.type === 'error') {
        this.log(`agent playit: réponse d'erreur ${String((r.data as { code?: string }).code)}`);
      }
      return;
    }
    if (msg.message_kind === 'event') {
      const ev = msg.data.event as { type: string; data: unknown } | undefined;
      if (ev?.type === 'lifecycle') this.onLifecycle(ev.data as Lifecycle);
    }
  }

  private onLifecycle(l: Lifecycle): void {
    const child = this.child;
    switch (l.state) {
      case 'waiting_for_secret':
        if (this.provisioned) {
          // Constaté en vrai (v2.1.1) : une clé refusée par playit.gg ramène l'agent ici.
          // On ne la renvoie pas en boucle : on arrête et on demande une nouvelle liaison.
          this.update({ phase: 'invalid-secret', message: t('playit.gg a refusé la clé de cet agent (agent supprimé ou délié du compte ?). Délie puis relie ton compte.'), tunnels: [] });
          void this.stop();
          break;
        }
        if (child && this.secret) {
          this.provisioned = true;
          this.send(child, { type: 'set_secret', secret: this.secret });
        }
        this.update({ phase: 'starting' });
        break;
      case 'starting':
        this.update({ phase: 'starting' });
        break;
      case 'stopping':
        break;
      case 'has_invalid_secret':
        this.update({ phase: 'invalid-secret', message: t('playit.gg a refusé la clé de cet agent (agent supprimé ou délié du compte ?).'), tunnels: [] });
        void this.stop();
        break;
      case 'disabled_over_limit':
        this.update({ phase: 'over-limit', message: t('Ton compte playit a atteint la limite de son offre (agents ou ports).'), tunnels: [] });
        break;
      case 'error':
        this.update({ phase: 'error', message: t('Erreur de l\'agent playit : {0}', String(l.data?.message ?? '').slice(0, 200)) });
        break;
      case 'running': {
        // L'agent a lu la clé : on efface le fichier qu'il a écrit.
        void fsp.rm(this.keyFile, { force: true });
        const st = l.data;
        this.lastTunnels = st.tunnels;
        if (!this.checkTunnels()) return;
        const tunnels: PlayitTunnel[] = st.tunnels.map((t) => ({
          id: t.id,
          address: t.display_address,
          port: parseDestination(t.destination)?.port ?? 0,
          disabled: t.is_disabled,
          reason: t.disabled_reason,
        }));
        this.update({
          phase: 'running',
          message: null,
          tunnels,
          pending: st.pending_tunnels.map((p) => p.status_msg).slice(0, 10),
          notices: st.notices.map((n) => n.message).slice(0, 10),
          accountStatus: st.account_status,
        });
        break;
      }
    }
  }

  /**
   * Coupe l'agent si un tunnel ouvert n'est plus autorisé. À appeler aussi quand un serveur change de mode :
   * l'agent n'envoie rien dans ce cas, et le tunnel resterait ouvert sur Internet.
   */
  checkTunnels(): boolean {
    const forbidden = findForbiddenTunnels(this.lastTunnels, this.allowedPorts());
    if (forbidden.length === 0) return true;
    this.log(`agent playit bloqué : tunnel(s) non autorisé(s) ${forbidden.join(', ')}`);
    this.update({
      phase: 'blocked',
      message: t('Agent arrêté par sécurité : ce compte a des tunnels qui ne pointent pas vers un serveur Minecraft en mode playit de cette app ({0}). Supprime ou corrige ces tunnels sur playit.gg, ou utilise un compte playit dédié.', forbidden.join(' ; ')),
      tunnels: [],
    });
    void this.stop(true);
    return false;
  }

  /** Nouvel essai demandé par l'utilisateur après un blocage. */
  recheck(): void {
    if (this.view.phase === 'blocked' && this.wanted) {
      this.update({ phase: 'off', message: null });
      void this.start();
    }
  }
}
