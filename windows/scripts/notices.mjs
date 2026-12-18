// Génère THIRD_PARTY_NOTICES.txt : licence + NOTICE de chaque dépendance livrée (exigé par MIT/ISC/Apache-2.0).
// Refuse toute licence qui ne figure pas dans la liste des licences compatibles avec la GPL-3.0.
import fs from 'node:fs';
import path from 'node:path';

const OK = new Set(['MIT', 'ISC', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', '0BSD', 'Zlib', 'BlueOak-1.0.0']);
const lock = JSON.parse(fs.readFileSync('package-lock.json', 'utf8'));
const parts = [
  'LocalChunk — mentions des composants tiers',
  'LocalChunk — Copyright (C) 2026 Adrien654 — distribué sous GPL-3.0-or-later (voir LICENSE). Il inclut les composants suivants, chacun sous sa propre licence.',
  "Electron et Chromium : voir LICENSE.electron.txt et LICENSES.chromium.html à côté de l'exécutable.",
  '',
];
const bad = [];
let n = 0;
for (const [dir, meta] of Object.entries(lock.packages).sort()) {
  if (!dir || meta.dev) continue;
  const pkg = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'));
  const lic = pkg.license ?? meta.license ?? '?';
  if (!OK.has(lic)) bad.push(`${pkg.name}@${pkg.version} (${lic})`);
  const files = fs.readdirSync(dir).filter((f) => /^(licen[cs]e|copying|notice)/i.test(f)).sort();
  parts.push('='.repeat(78), `${pkg.name} ${pkg.version} — ${lic}${pkg.repository ? ` — ${typeof pkg.repository === 'string' ? pkg.repository : pkg.repository.url}` : ''}`, '='.repeat(78));
  if (files.length === 0) {
    const repo = typeof pkg.repository === 'string' ? pkg.repository : pkg.repository?.url ?? '';
    const who = (typeof pkg.author === 'string' ? pkg.author : pkg.author?.name) || /github\.com\/([^/]+)\//.exec(repo)?.[1] || 'les auteurs du paquet';
    if (lic !== 'ISC') {
      console.error(`${pkg.name} : aucun fichier de licence et pas de texte standard prévu pour ${lic}`);
      process.exit(1);
    }
    // Texte ISC standard (le paquet déclare ISC sans fournir le fichier).
    parts.push(`ISC License

Copyright (c) ${who}

Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.`, '');
  }
  for (const f of files) parts.push(fs.readFileSync(path.join(dir, f), 'utf8').trim(), '');
  n++;
}
if (bad.length) {
  console.error(`Licences non validées : ${bad.join(', ')}`);
  process.exit(1);
}
fs.writeFileSync('THIRD_PARTY_NOTICES.txt', `${parts.join('\n')}\n`);
console.log(`THIRD_PARTY_NOTICES.txt : ${n} composants`);
