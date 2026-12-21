/**
 * Notifications Discord d'un serveur (webhook choisi par l'utilisateur) : arrivées et départs de joueurs avec le
 * nombre de connectés, serveur allumé / arrêté / planté.
 *
 * Sécurité :
 *  - seules les adresses de webhook Discord officielles sont acceptées (HTTPS, discord.com/api/webhooks/<id>/<jeton>) ;
 *  - aucune mention possible (@everyone, rôles, utilisateurs) : allowed_mentions vide ;
 *  - le jeton du webhook n'est jamais renvoyé à l'interface ni écrit dans les logs (voir maskWebhook) ;
 *  - file d'attente limitée (Discord : 30 messages / minute par webhook), les messages en trop sont abandonnés.
 */
import { UserError } from './errors';
import { t } from '../../shared/i18n';

const WEBHOOK_RE = /^https:\/\/(?:(?:ptb|canary)\.)?(?:discord\.com|discordapp\.com)\/api\/webhooks\/(\d{17,20})\/([A-Za-z0-9_-]{60,100})$/;
const MAX_QUEUE = 20;
/** Logo affiché à côté des messages (chargé par Discord, pas par l'application). */
const AVATAR = 'https://localchunk.com/apple-touch-icon.png';
const GAP_MS = 2100;

export function isWebhookUrl(u: string): boolean {
  return WEBHOOK_RE.test(u.trim());
}

export function assertWebhookUrl(u: string): string {
  const v = u.trim();
  if (!WEBHOOK_RE.test(v)) {
    throw new UserError(t('Adresse de webhook Discord invalide.'), t('Dans Discord : Paramètres du salon › Intégrations › Webhooks › Nouveau webhook › Copier l\'URL du webhook.'));
  }
  return v;
}

/** Forme affichable : l'identifiant du webhook seulement, jamais le jeton. */
export function maskWebhook(u: string): string {
  const m = WEBHOOK_RE.exec(u);
  return m ? `https://discord.com/api/webhooks/${m[1]}/••••••` : '';
}

/** Neutralise la mise en forme Discord dans un texte choisi par l'utilisateur (nom du serveur). */
export function escapeMd(s: string): string {
  return s.replace(/[\\*_`~|>#\[\]()-]/g, (c) => `\\${c}`).slice(0, 100);
}

export interface DiscordEmbed {
  description: string;
  color: number;
}

type Sender = (url: string, body: string) => Promise<number>;

const defaultSender: Sender = async (url, body) => {
  const res = await fetch(url, {
    method: 'POST',
    redirect: 'error',
    headers: { 'Content-Type': 'application/json', 'User-Agent': 'LocalChunk' },
    body,
    signal: AbortSignal.timeout(15_000),
  });
  return res.status;
};

export class DiscordNotifier {
  private queue: { url: string; body: string }[] = [];
  private busy = false;

  constructor(
    private readonly log: (m: string) => void,
    private readonly sender: Sender = defaultSender,
    private readonly gapMs = GAP_MS,
  ) {}

  /** Ajoute un message à envoyer (sans attendre). Abandonné si la file est pleine. */
  post(url: string, embed: DiscordEmbed, footer: string): void {
    if (!isWebhookUrl(url)) return;
    if (this.queue.length >= MAX_QUEUE) return;
    const body = JSON.stringify({
      username: 'LocalChunk', avatar_url: AVATAR,
      allowed_mentions: { parse: [] },
      embeds: [{ description: embed.description.slice(0, 2000), color: embed.color, footer: { text: footer.slice(0, 200) }, timestamp: new Date().toISOString() }],
    });
    this.queue.push({ url: url.trim(), body });
    void this.drain();
  }

  /** Envoi immédiat (bouton « Tester ») : renvoie une erreur lisible si Discord refuse. */
  async test(url: string, text: string): Promise<void> {
    const v = assertWebhookUrl(url);
    const body = JSON.stringify({ username: 'LocalChunk', avatar_url: AVATAR, allowed_mentions: { parse: [] }, content: text.slice(0, 2000) });
    let status: number;
    try {
      status = await this.sender(v, body);
    } catch {
      throw new UserError(t('Discord est injoignable.'), t('Vérifie ta connexion Internet puis réessaie.'));
    }
    if (status === 404 || status === 401) throw new UserError(t('Ce webhook n\'existe plus.'), t('Il a peut-être été supprimé dans Discord : crée-en un nouveau et colle sa nouvelle URL.'));
    if (status < 200 || status >= 300) throw new UserError(t('Discord a refusé le message ({0}).', status), t('Réessaie dans une minute.'));
  }

  private async drain(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      while (this.queue.length) {
        const m = this.queue.shift()!;
        try {
          const status = await this.sender(m.url, m.body);
          if (status === 429) await new Promise((r) => setTimeout(r, 10_000));
          else if (status < 200 || status >= 300) this.log(`discord : message refusé (${status})`);
        } catch {
          this.log('discord : envoi impossible (réseau)');
        }
        if (this.queue.length) await new Promise((r) => setTimeout(r, this.gapMs));
      }
    } finally {
      this.busy = false;
    }
  }
}
