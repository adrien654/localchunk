import type { UserFacingError } from '../../shared/types';
import { t } from '../../shared/i18n';

/**
 * Erreur destinée à l'utilisateur : un message en français clair
 * et une indication de ce qu'il peut faire pour régler le problème.
 */
export class UserError extends Error {
  readonly hint: string;
  constructor(message: string, hint: string) {
    super(message);
    this.name = 'UserError';
    this.hint = hint;
  }
}

export function toUserFacing(err: unknown): UserFacingError {
  if (err instanceof UserError) return { message: err.message, hint: err.hint };
  // fetch() de Node : « fetch failed » avec la vraie cause dans err.cause ; délai dépassé = TimeoutError.
  const name = (err as Error | undefined)?.name;
  if (name === 'TimeoutError' || name === 'AbortError') {
    return { message: t('La source de téléchargement met trop de temps à répondre.'), hint: t('Vérifie ta connexion Internet, puis réessaie.') };
  }
  const cause = (err as { cause?: NodeJS.ErrnoException } | undefined)?.cause;
  const code = (err as NodeJS.ErrnoException | undefined)?.code ?? cause?.code ?? (err instanceof TypeError && /fetch failed/.test(err.message) ? 'ECONNRESET' : undefined);
  switch (code) {
    case 'ENOSPC':
      return { message: t('Le disque est plein.'), hint: t('Libère de la place sur le disque (ou choisis un autre dossier), puis réessaie.') };
    case 'EACCES':
    case 'EPERM':
      return {
        message: t('Windows a refusé l\'accès à un fichier.'),
        hint: t('Un fichier est peut-être ouvert dans un autre programme (éditeur, antivirus). Ferme-le et réessaie.'),
      };
    case 'EBUSY':
      return { message: t('Un fichier est utilisé par un autre programme.'), hint: t('Ferme les programmes qui utilisent les fichiers du serveur, puis réessaie.') };
    case 'ENOTFOUND':
    case 'EAI_AGAIN':
    case 'ECONNRESET':
    case 'ETIMEDOUT':
    case 'ECONNREFUSED':
      return { message: t('Impossible de joindre le serveur de téléchargement.'), hint: t('Vérifie ta connexion Internet, puis réessaie.') };
    default:
      return {
        message: t('Une erreur inattendue est survenue.'),
        hint: t('Réessaie. Si ça recommence, le détail est dans le journal de l\'application : {0}', process.platform === 'win32' ? '%APPDATA%\\LocalChunk Serveur\\logs\\app.log' : '~/.config/LocalChunk Serveur/logs/app.log'),
      };
  }
}

/** Message technique pour le journal interne (jamais de secret dedans). */
export function describeForLog(err: unknown): string {
  if (err instanceof Error) return `${err.name}: ${err.message}`;
  return String(err);
}
