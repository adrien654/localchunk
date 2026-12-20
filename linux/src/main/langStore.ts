// Langue de l'interface : enregistrée dans language.json (dossier de données de l'app).
// Premier lancement : langue du système (anglais si elle n'est pas proposée).
import { app, ipcMain } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { getLang, isLang, normalizeLang, setLang, type Lang } from '../shared/i18n';

function file(): string {
  return path.join(app.getPath('userData'), 'language.json');
}

export function initLang(): Lang {
  let stored: unknown;
  try {
    stored = (JSON.parse(fs.readFileSync(file(), 'utf8')) as { lang?: unknown }).lang;
  } catch {
    /* pas encore choisie */
  }
  if (isLang(stored)) return setLang(stored);
  const sys = app.getPreferredSystemLanguages()[0] ?? app.getLocale();
  return setLang(normalizeLang(sys));
}

export function saveLang(l: Lang): Lang {
  setLang(l);
  fs.mkdirSync(path.dirname(file()), { recursive: true });
  fs.writeFileSync(file(), JSON.stringify({ lang: l }));
  return getLang();
}

/** L'interface lit sa langue de façon synchrone au chargement (avant d'afficher quoi que ce soit). */
export function registerLangSync(): void {
  ipcMain.on('app:lang', (e) => {
    e.returnValue = getLang();
  });
}
