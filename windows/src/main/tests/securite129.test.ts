import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import * as fsp from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { WORLD_SAVED } from '../core/backups';
import { dropRemapped } from '../core/integrity';
import { psQuote } from '../core/network';
import { isJavaPidAlive } from '../core/system';
import { powershellExe } from '../core/winpaths';

// Failles trouvées par le contrôle du 24/12/2026 : aucune ne doit revenir.
const skip = process.platform !== 'win32';

test('pare-feu : une apostrophe typographique dans un chemin n\'exécute rien en administrateur', { skip }, () => {
  for (const q of ['\'', '\u2018', '\u2019', '\u201a', '\u201b']) {
    const evil = `C:\\Users\\O${q}; Write-Output INJECTE; ${q}\\java.exe`;
    const script = `[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes(${psQuote(evil)}))`;
    const out = execFileSync(powershellExe(), ['-NoProfile', '-NonInteractive', '-EncodedCommand', Buffer.from(script, 'utf16le').toString('base64')], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    assert.equal(Buffer.from(out.trim(), 'base64').toString('utf16le'), evil);
  }
});

test('backup à chaud : confirmation du serveur reconnue, jamais celle d\'un joueur', () => {
  for (const ok of ['[14:22:41] [Server thread/INFO]: Saved the world', '[14:23:13] [Server thread/INFO]: Saved the game', '[12:14:50 INFO]: System chat: Saved the game', '[12:14:50 INFO]: Saved the game', '[12:00:00] [Server thread/INFO] [minecraft/MinecraftServer]: Saved the game', '[12:00:00 INFO]: Sauvegarde terminée']) assert.match(ok, WORLD_SAVED);
  for (const chat of ['[12:00:00 INFO]: <Pirate> Saved the game', '[12:00:00] [Server thread/INFO]: [Not Secure] <Pirate> Saved the game', '[12:00:00 INFO]: [Pirate] Saved the game', '[12:00:00 INFO]: * Pirate Saved the game', '[12:00:00 INFO]: <Pirate> ]: Saved the game', '[12:00:00] [Server thread/INFO]: Saving the game (this may take a moment!)']) assert.doesNotMatch(chat, WORLD_SAVED);
});

test('Paper : la copie convertie d\'un plugin est refaite depuis l\'original contrôlé', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-remap-'));
  const cache = path.join(dir, 'plugins', '.paper-remapped');
  await fsp.mkdir(path.join(cache, 'remap-classpath'), { recursive: true });
  await fsp.mkdir(path.join(cache, 'extra-plugins'));
  for (const f of ['worldguard.jar', 'index.json', 'remap-classpath/serveur.jar', 'extra-plugins/x.jar']) await fsp.writeFile(path.join(cache, f), 'x');
  await fsp.writeFile(path.join(dir, 'plugins', 'worldguard.jar'), 'original');
  await dropRemapped(dir);
  assert.deepEqual(await fsp.readdir(cache), ['remap-classpath']);
  assert.deepEqual((await fsp.readdir(path.join(dir, 'plugins'))).sort(), ['.paper-remapped', 'worldguard.jar']);
  await dropRemapped(path.join(dir, 'absent'));
});

test('« Forcer l\'arrêt » : seulement le Java de l\'app, lancé pour ce serveur', { skip }, async () => {
  const root = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-pid-é\'-'));
  const runtimes = path.join(root, 'runtimes');
  const srv = path.join(root, 'serveur');
  const launch = async (dir: string) => {
    await fsp.mkdir(dir, { recursive: true });
    const exe = path.join(dir, 'java.exe');
    await fsp.copyFile(process.execPath, exe);
    return spawn(exe, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'ignore' });
  };
  const mine = await launch(path.join(runtimes, 'java-25', 'bin'));
  const other = await launch(path.join(root, 'minecraft')); // le Java d'un autre programme
  try {
    const file = path.join(srv, '.mcmanager-runtime', 'pid');
    await fsp.mkdir(path.dirname(file), { recursive: true });
    await fsp.writeFile(file, String(mine.pid));
    assert.equal(await isJavaPidAlive(mine.pid!, srv, runtimes), true);
    assert.equal(await isJavaPidAlive(other.pid!, srv, runtimes), false, 'autre Java');
    assert.equal(await isJavaPidAlive(process.pid, srv, runtimes), false, 'autre programme');
    const old = new Date(Date.now() - 3600_000);
    await fsp.utimes(file, old, old);
    assert.equal(await isJavaPidAlive(mine.pid!, srv, runtimes), false, 'numéro réattribué à un autre serveur');
  } finally {
    mine.kill();
    other.kill();
  }
});
