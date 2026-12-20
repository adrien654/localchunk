import { t } from './i18n';
/**
 * Informations publiques du projet. SEUL fichier à modifier avant la première publication :
 * renseigne GITHUB_REPO (« propriétaire/dépôt »). Tant qu'il est vide, les mises à jour automatiques
 * sont désactivées (rien n'est contacté).
 */
export const GITHUB_REPO = 'adrien654/localchunk';

/** Clé publique Ed25519 : toute mise à jour doit être signée avec la clé privée correspondante. */
export const UPDATE_PUBLIC_KEY = `-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEACNYTO2oWPOZvw+eOomYOYAJDh6Wflt1qhL4dv5Uq6Cs=
-----END PUBLIC KEY-----`;

export const PROJECT_URL = GITHUB_REPO ? `https://github.com/${GITHUB_REPO}` : '';
export const LICENSE_NAME = 'GPL-3.0-or-later';
export const COPYRIGHT = 'Copyright (C) 2026 Adrien654';

/** Mention exigée par les règles d'usage de la marque Minecraft. */
export const MOJANG_DISCLAIMER = t('LocalChunk n\'est pas un produit officiel Minecraft. Il n\'est ni approuvé par Mojang ou Microsoft, ni associé à eux.');
