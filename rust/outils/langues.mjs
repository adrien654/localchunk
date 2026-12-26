// Prépare les 13 langues de chaque application à partir de outils/textes.json : seulement les textes utilisés.
// La clé est le texte français tel qu'il est écrit dans le code ; « fr » est ce qui s'affiche vraiment (vouvoiement).
// Usage : node outils/langues.mjs   (échoue si un texte affiché n'a pas toutes ses traductions)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const LANGS = ['fr', 'en', 'es', 'de', 'it', 'pl', 'ru', 'tr', 'zh', 'ja', 'ko', 'hi', 'ar'];
const texts = JSON.parse(fs.readFileSync(path.join(root, 'outils/textes.json'), 'utf8'));
const rs = (d) => fs.readdirSync(path.join(root, d)).filter((f) => f.endsWith('.rs')).map((f) => `${d}/${f}`);
const common = ['text', 'fs_safe', 'download', 'update'].map((f) => `coeur/src/${f}.rs`);
const APPS = {
  client: ['coeur/src/guest.rs', 'coeur/src/store.rs', ...common, ...rs('client/src')],
  serveur: [...common, ...rs('gestion/src'), ...rs('serveur/src')],
};
/** Chaînes d'un fichier Rust, dans l'ordre, avec le code qui précède chacune. */
function strings(src) {
  const out = [];
  let code = '';
  for (let i = 0; i < src.length; ) {
    if (src.startsWith('//', i)) { while (i < src.length && src[i] !== '\n') i++; continue; }
    const raw = /^b?r(#*)"/.exec(src.slice(i, i + 12));
    if (raw && !/[A-Za-z0-9_]/.test(src[i - 1] ?? '')) { i = src.indexOf('"' + raw[1], i + raw[0].length) + 1 + raw[1].length; code += '␀'; continue; }
    const ch = /^'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'/.exec(src.slice(i, i + 14));
    if (ch) { i += ch[0].length; code += '␀'; continue; }
    if (src[i] !== '"') { code += src[i++]; continue; }
    let j = i + 1;
    while (src[j] !== '"') j += src[j] === '\\' ? 2 : 1;
    const text = src.slice(i + 1, j).replace(/\\n/g, '\n').replace(/\\(["\\])/g, '$1');
    out.push({ text, before: code, bytes: src[i - 1] === 'b' });
    code = code.slice(-400) + '␁';
    i = j + 1;
  }
  return out;
}
// Textes forcément affichés : t("…"), tf("…"), tr!("…"), les deux textes d'une erreur, et les textes des fonctions d'écran.
const FIRST = /(?:\b(?:t|tf|Down|Err|UserError::new)\(|\b(?:tr|bail|err)!\()\s*$/;
const SECOND = /(?:\b(?:bail|err)!\(\s*␁[^␁;]*;|\bUserError::new\(\s*␁\s*,)\s*$/;
// Le reste : signalé s'il ressemble à une phrase.
const PHRASE = /[à-ÿ]|[a-z]{3,} [a-z]{2,}/i;
const NAMES = new Set(fs.readFileSync(path.join(root, 'outils/noms.txt'), 'utf8').split('\n').filter(Boolean));
let bad = 0;
const unused = new Set(Object.keys(texts));
for (const [app, files] of Object.entries(APPS)) {
  const used = new Set();
  const missing = new Set();
  const doubt = new Set();
  const known = (k) => Object.hasOwn(texts, k);
  for (const f of files) {
    for (const { text: k, before, bytes } of strings(fs.readFileSync(path.join(root, f), 'utf8').split('#[cfg(test)]')[0])) {
      if (known(k)) used.add(k);
      else if (bytes || NAMES.has(k) || /^[a-z_ ]+$/.test(k) && k.includes('_') || /^(#|try \{\{|& )/.test(k) || !/[A-Za-zÀ-ÿ]/.test(k)) continue;
      else if (FIRST.test(before) || SECOND.test(before)) missing.add(`${f} : ${k}`);
      else if (PHRASE.test(k)) doubt.add(`${f} : ${k}`);
    }
  }
  for (const k of used) unused.delete(k);
  const out = Object.fromEntries(LANGS.map((l) => [l, {}]));
  for (const k of [...used].sort()) for (const l of LANGS) {
    const v = texts[k][l];
    if (v === undefined) { missing.add(`${l} : ${k}`); continue; }
    const holes = (s) => [...s.matchAll(/\{\d\}/g)].map((m) => m[0]).sort().join();
    if (holes(v) !== holes(k)) missing.add(`${l}, trous différents : ${k}`);
    if (v !== k) out[l][k] = v;
  }
  if (missing.size) { bad++; console.error(`== ${app} : ${missing.size} textes sans traduction\n${[...missing].join('\n')}`); }
  if (doubt.size) { bad++; console.error(`== ${app} : ${doubt.size} textes à vérifier (à traduire, ou à ajouter dans noms.txt)\n${[...doubt].join('\n')}`); }
  if (process.argv.includes('--forcer') || !(missing.size + doubt.size)) for (const l of LANGS) fs.writeFileSync(path.join(root, `${app}/langues/${l}.json`), JSON.stringify(out[l], null, 1) + '\n');
  console.log(`${app} : ${used.size} textes, ${LANGS.length} langues`);
}
if (unused.size) console.log(`${unused.size} textes ne servent plus :\n${[...unused].join('\n')}`);
process.exit(bad ? 1 : 0);
