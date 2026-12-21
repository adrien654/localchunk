import * as fsp from 'node:fs/promises';
import * as path from 'node:path';
import { pathExists, readJson, walkFiles, writeJsonAtomic } from './fsSafe';
import { createZip } from './zip';

/**
 * Configuration de l'application sauvegardée avant chaque mise à jour de l'app elle-même.
 * Contenu : registre des serveurs, paramètres, historiques (déploiements, alertes).
 * JAMAIS : la clé playit (dossier playit/), Java, les journaux.
 */
const INCLUDED_FILES = ['settings.json'];
const INCLUDED_DIRS = ['deployments', 'anticheat'];

export async function backupAppConfigIfUpgraded(dataDir: string, backupsRoot: string, currentVersion: string): Promise<string | null> {
  const marker = path.join(dataDir, 'app-version.json');
  const prev = await readJson<{ version?: string } | null>(marker, null);
  if (prev?.version === currentVersion) return null;
  let file: string | null = null;
  if (prev?.version) file = await backupAppConfig(dataDir, path.join(backupsRoot, '_application'), prev.version);
  await writeJsonAtomic(marker, { version: currentVersion });
  return file;
}

export async function backupAppConfig(dataDir: string, destDir: string, label: string): Promise<string | null> {
  const entries: { abs: string; rel: string }[] = [];
  const extra: { rel: string; data: Buffer }[] = [];
  // Even encrypted webhook tokens are unnecessary in a portable config backup.
  const registry = path.join(dataDir, 'servers.json');
  if (await pathExists(registry)) {
    // Registre abîmé : laissé de côté (il pourrait contenir un secret), sans empêcher la sauvegarde du reste.
    const records = await readJson<unknown>(registry, null).catch(() => null);
    const clean = (Array.isArray(records) ? records : []).filter(r => r && typeof r === 'object').map(({ discord: _secret, ...rest }) => rest);
    if (Array.isArray(records)) extra.push({ rel: 'servers.json', data: Buffer.from(JSON.stringify(clean)) });
  }
  for (const f of INCLUDED_FILES) if (await pathExists(path.join(dataDir, f))) entries.push({ abs: path.join(dataDir, f), rel: f });
  for (const d of INCLUDED_DIRS) {
    const dir = path.join(dataDir, d);
    if (!(await pathExists(dir))) continue;
    for (const w of await walkFiles(dir, () => false)) entries.push({ abs: w.abs, rel: `${d}/${w.rel}` });
  }
  if (!entries.length && !extra.length) return null;
  await fsp.mkdir(destDir, { recursive: true });
  const safeLabel = label.replace(/[^0-9A-Za-z.-]/g, '_').slice(0, 30);
  const file = path.join(destDir, `config-app-v${safeLabel}-${new Date().toISOString().replace(/[:.]/g, '-')}.zip`);
  await createZip(entries, extra, file);
  return file;
}
