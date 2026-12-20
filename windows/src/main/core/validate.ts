import { UserError } from './errors';
import { t } from '../../shared/i18n';

/** Caractères de contrôle (dont retours à la ligne) : interdits partout où du texte va dans la console. */
const CONTROL = new RegExp('[\\x00-\\x1f\\x7f\\u2028\\u2029]');
const CONTROL_G = new RegExp(CONTROL.source, 'g');

/**
 * Valide une commande console tapée par l'utilisateur.
 * Une seule ligne, longueur limitée : empêche d'enchaîner une deuxième commande cachée.
 */
export function sanitizeCommand(input: string): string {
  if (typeof input !== 'string') throw new UserError(t('Commande invalide.'), t('Tape une commande Minecraft, par exemple « list ».'));
  let cmd = input.trim();
  if (cmd.startsWith('/')) cmd = cmd.slice(1);
  if (cmd.length === 0) throw new UserError(t('La commande est vide.'), t('Tape une commande Minecraft, par exemple « list ».'));
  if (cmd.length > 1000) throw new UserError(t('Commande trop longue.'), t('Raccourcis la commande (1000 caractères maximum).'));
  if (CONTROL.test(cmd)) throw new UserError(t('La commande contient un caractère interdit (retour à la ligne ou caractère de contrôle).'), t('Envoie une seule commande à la fois, sur une seule ligne.'));
  return cmd;
}

/** Pseudo Minecraft Java : 3 à 16 caractères, lettres, chiffres et _. */
export function validatePlayerName(name: string): string {
  if (typeof name !== 'string' || !/^[A-Za-z0-9_]{3,16}$/.test(name)) {
    throw new UserError(t('Pseudo invalide.'), t('Un pseudo Minecraft fait 3 à 16 caractères : lettres, chiffres et « _ » uniquement.'));
  }
  return name;
}

export function validateServerName(name: string): string {
  if (typeof name !== 'string') throw new UserError(t('Nom invalide.'), t('Donne un nom au serveur.'));
  const n = name.trim();
  if (n.length < 1 || n.length > 40) throw new UserError(t('Le nom doit faire entre 1 et 40 caractères.'), t('Choisis un nom plus court.'));
  if (CONTROL.test(n) || /[<>:"/\\|?*]/.test(n)) throw new UserError(t('Le nom contient un caractère interdit.'), t('Évite les caractères < > : " / \\ | ? *.'));
  return n;
}

export function validateNote(note: string): string {
  if (typeof note !== 'string') return '';
  return note.replace(CONTROL_G, ' ').slice(0, 500);
}
