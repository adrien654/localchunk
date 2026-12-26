// Écrit THIRD_PARTY_NOTICES.txt : licence et texte de chaque bibliothèque Rust livrée (Windows et Linux).
// Usage : node outils/licences.mjs   (échoue si une licence est absente ou incompatible avec la GPL-3.0)
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const OK = new Set(['MIT', 'MIT-0', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-1-Clause', 'BSD-2-Clause', 'BSD-3-Clause', '0BSD', 'ISC', 'Zlib', 'MPL-2.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'CC0-1.0', 'BSL-1.0', 'Unlicense', 'GPL-3.0-or-later', 'CDLA-Permissive-2.0', 'OFL-1.1', 'NCSA', 'LGPL-2.1-or-later', 'libpng-2.0']);
const all = new Map();
for (const target of ['x86_64-pc-windows-msvc', 'x86_64-unknown-linux-gnu']) {
  const m = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', target], { cwd: root, maxBuffer: 1 << 29 }));
  const by = new Map(m.packages.map((p) => [p.id, p]));
  const nodes = new Map(m.resolve.nodes.map((n) => [n.id, n]));
  const todo = m.workspace_members.filter((id) => /lc-(client|serveur)/.test(by.get(id).name));
  const seen = new Set(todo);
  // Seulement ce qui finit dans le programme : ni outils de compilation, ni essais.
  while (todo.length) for (const d of nodes.get(todo.pop()).deps) if (d.dep_kinds.some((k) => k.kind === null) && !seen.has(d.pkg)) { seen.add(d.pkg); todo.push(d.pkg); }
  for (const id of seen) if (by.get(id).source) all.set(id, by.get(id));
}
/** Une licence au choix (OR) suffit ; toutes celles liées par AND doivent convenir. */
const fine = (e) => e.replace(/\//g, ' OR ').replace(/[()]/g, ' ').split(/ AND /).every((p) => p.split(/ OR /).some((l) => OK.has(l.trim())));
const texts = new Map();
const lines = [];
const bad = [];
for (const p of [...all.values()].sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))) {
  const dir = path.dirname(p.manifest_path);
  const files = fs.readdirSync(dir).filter((f) => /^(licen[cs]e|copying|notice|unlicense|copyright)/i.test(f) && fs.statSync(path.join(dir, f)).isFile());
  const lic = p.license ?? (files.length ? 'voir le texte' : '');
  if (!lic || (p.license && !fine(p.license))) bad.push(`${p.name} ${p.version} : ${lic || 'aucune licence'}`);
  lines.push(`${p.name} ${p.version}\n  Licence : ${lic}\n  Source : ${p.repository ?? `https://crates.io/crates/${p.name}`}${p.authors.length ? `\n  Auteurs : ${p.authors.join(', ')}` : ''}`);
  for (const f of files) {
    const t = fs.readFileSync(path.join(dir, f), 'utf8').replace(/\r/g, '').trim();
    if (!texts.has(t)) texts.set(t, []);
    texts.get(t).push(`${p.name} ${p.version}`);
  }
}
if (bad.length) { console.error(`Licences à vérifier :\n${bad.join('\n')}`); process.exit(1); }
const bar = '='.repeat(100);
fs.writeFileSync(path.join(root, 'THIRD_PARTY_NOTICES.txt'), `LocalChunk utilise les bibliothèques libres suivantes. Merci à leurs auteurs.
LocalChunk uses the following open source libraries. Thanks to their authors.

LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.
Téléchargés à la demande et non fournis ici : serveurs Minecraft (Mojang, PaperMC, Purpur, Fabric, Forge, NeoForge),
Java (Eclipse Temurin), agent playit.gg, contenus Modrinth. Chacun garde sa propre licence.

${bar}\n${lines.length} bibliothèques\n${bar}\n\n${lines.join('\n\n')}\n\n${[...texts].map(([t, who]) => `${bar}\nTexte de licence pour : ${[...new Set(who)].join(', ')}\n${bar}\n\n${t}\n`).join('\n')}`);
console.log(`${lines.length} bibliothèques, ${texts.size} textes de licence`);
