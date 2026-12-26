import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { powershellExe } from '../core/winpaths';
import { applyPortable } from '../update/updater';

const skip = process.platform !== 'win32';
const VERIFY = path.join(__dirname, '..', '..', '..', 'scripts', 'portable-verify.ps1');

test('F6 : cache du portable, fichier modifié, ajouté ou absent détecté', { skip }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lc cache é-'));
  const dir = path.join(root, 'app');
  const list = path.join(root, 'liste.txt');
  const files: Record<string, string> = { 'LocalChunk.exe': 'exe', 'resources\\app.asar': 'asar' };
  for (const [f, c] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true });
    fs.writeFileSync(path.join(dir, f), c);
  }
  fs.writeFileSync(path.join(dir, '.lc-unpacked'), 'ok');
  fs.writeFileSync(list, Object.entries(files).map(([f, c]) => `${createHash('sha256').update(c).digest('hex')} ${f}\r\n`).join(''));
  const ok = () => spawnSync(powershellExe(), ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', VERIFY, '-Dir', dir, '-List', list], { windowsHide: true }).status === 0;
  assert.equal(ok(), true);
  fs.writeFileSync(path.join(dir, 'version.dll'), 'PIEGE');
  assert.equal(ok(), false, 'DLL ajoutée');
  fs.rmSync(path.join(dir, 'version.dll'));
  fs.writeFileSync(path.join(dir, 'resources', 'app.asar'), 'PIEGE');
  assert.equal(ok(), false, 'fichier modifié');
  fs.rmSync(path.join(dir, 'resources', 'app.asar'));
  assert.equal(ok(), false, 'fichier absent');
});

test('F6 : mise à jour du portable sans fichier script ; exe altéré refusé', { skip }, async () => {
  // Vrai petit programme Windows (il est relancé à la fin par le script).
  const real = fs.readFileSync(path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'whoami.exe'));
  const run = async (sha512: string) => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lc maj é\'-'));
    const dst = path.join(root, 'LocalChunk portable.exe');
    const src = path.join(root, 'nouveau.exe');
    const log = path.join(root, 'maj.log');
    fs.writeFileSync(dst, Buffer.concat([real, Buffer.from('ancien')]));
    fs.writeFileSync(src, real);
    // L'app encore ouverte pendant l'appel : il doit rendre la main sans attendre la fin du remplacement.
    const appli = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'ignore' });
    const t0 = Date.now();
    await applyPortable({ appPid: appli.pid!, stubPid: 0x7ffffff0, src, dst, log, sha512, size: real.length });
    assert.ok(Date.now() - t0 < 15_000, `lancement en ${Date.now() - t0} ms`);
    appli.kill();
    // PowerShell verrouille le journal pendant qu'il écrit : une lecture refusée est simplement refaite.
    const journal = () => {
      try {
        return fs.readFileSync(log, 'utf8');
      } catch {
        return '';
      }
    };
    for (let i = 0; i < 160 && !/exe remplac|impossible/.test(journal()); i++) await new Promise((r) => setTimeout(r, 250));
    assert.deepEqual(fs.readdirSync(root).filter((f) => f.endsWith('.ps1')), []);
    return { ok: fs.readFileSync(dst).equals(real), log: journal().slice(0, 600) || 'aucun journal' };
  };
  const good = await run(createHash('sha512').update(real).digest('hex'));
  assert.equal(good.ok, true, good.log);
  assert.equal((await run('0'.repeat(128))).ok, false, 'empreinte fausse : ancien exe gardé');
});
