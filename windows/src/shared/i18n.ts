// Traduction de l'interface.
// Le français est la langue source : chaque texte de l'app sert lui-même de clé,
// et i18n-dict.ts contient sa traduction dans les autres langues.
// Ce module n'importe rien d'autre (il est utilisé par le processus principal comme par l'interface).
import { DICT } from './i18n-dict';

export const LANGS = ['fr', 'en', 'es', 'de', 'it', 'pl', 'ru', 'tr', 'zh', 'ja', 'ko', 'hi', 'ar'] as const;
export type Lang = (typeof LANGS)[number];

/** Nom de chaque langue, écrit dans cette langue. */
export const LANG_NAMES: Record<Lang, string> = {
  fr: 'Français',
  en: 'English',
  es: 'Español',
  de: 'Deutsch',
  it: 'Italiano',
  pl: 'Polski',
  ru: 'Русский',
  tr: 'Türkçe',
  zh: '中文（简体）',
  ja: '日本語',
  ko: '한국어',
  hi: 'हिन्दी',
  ar: 'العربية',
};

const LOCALES: Record<Lang, string> = {
  fr: 'fr-FR',
  en: 'en-US',
  es: 'es-ES',
  de: 'de-DE',
  it: 'it-IT',
  pl: 'pl-PL',
  ru: 'ru-RU',
  tr: 'tr-TR',
  zh: 'zh-CN',
  ja: 'ja-JP',
  ko: 'ko-KR',
  hi: 'hi-IN-u-nu-latn',
  ar: 'ar-u-nu-latn',
};

let current: Lang = 'fr';

export function isLang(v: unknown): v is Lang {
  return typeof v === 'string' && (LANGS as readonly string[]).includes(v);
}

/** Langue de l'app pour un code de langue du système (« zh-CN », « es-419 »…) ; anglais par défaut. */
export function normalizeLang(v: unknown): Lang {
  if (isLang(v)) return v;
  if (typeof v === 'string') {
    const base = v.toLowerCase().split(/[-_]/)[0];
    if (isLang(base)) return base;
  }
  return 'en';
}

export function setLang(v: unknown): Lang {
  current = normalizeLang(v);
  return current;
}

export function getLang(): Lang {
  return current;
}

/** Code de langue pour les dates et nombres (Intl, toLocaleString). */
export function locale(): string {
  return LOCALES[current];
}

export function isRtl(): boolean {
  return current === 'ar';
}

// Le texte français du code sert de clé ; DICT.fr contient seulement les phrases à la forme polie (vouvoiement).
function lookup(key: string): string {
  return DICT[current]?.[key] ?? key;
}

/** Comme React : un argument absent ou false (« condition && texte ») n'affiche rien. */
const text = (a: unknown): string => (a === undefined || a === null || typeof a === 'boolean' ? '' : String(a));

function format(s: string, args: readonly unknown[]): string {
  return s.replace(/\{\{|\}\}|\{(\d+)\}/g, (m, i?: string) => (m === '{{' ? '{' : m === '}}' ? '}' : text(args[Number(i)])));
}

/** Texte traduit ; {0}, {1}… sont remplacés par les arguments, {{ et }} donnent { et }. */
export function t(key: string, ...args: unknown[]): string {
  return format(lookup(key), args);
}

/** Taille lisible : « 12 o », « 340 Ko », « 56 Mo », « 1.4 Go ». */
export function formatBytes(b: number): string {
  if (b < 1024) return `${b} ${t('o')}`;
  if (b < 1024 * 1024) return `${Math.round(b / 1024)} ${t('Ko')}`;
  if (b < 1024 * 1024 * 1024) return `${Math.round(b / 1024 / 1024)} ${t('Mo')}`;
  return `${(b / 1024 / 1024 / 1024).toFixed(1)} ${t('Go')}`;
}

/**
 * Comme t(), pour du JSX : si un argument est un élément (et pas un simple texte ou nombre),
 * le résultat est une liste de morceaux que React affiche à la suite.
 */
export function tj<A extends unknown[]>(key: string, ...args: A): string | (string | A[number])[] {
  if (args.every((a) => a === null || a === undefined || typeof a !== 'object')) return t(key, ...args);
  const out: (string | A[number])[] = [];
  const s = lookup(key);
  let last = 0;
  for (const m of s.matchAll(/\{\{|\}\}|\{(\d+)\}/g)) {
    const before = s.slice(last, m.index);
    if (before) out.push(before);
    if (m[0] === '{{') out.push('{');
    else if (m[0] === '}}') out.push('}');
    else out.push(args[Number(m[1])]);
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push(s.slice(last));
  return out;
}
