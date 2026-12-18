import type { BrowserWindow } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';

/**
 * Tour de l'interface (DÉVELOPPEMENT uniquement) : ouvre chaque serveur, chaque onglet, les Paramètres et
 * l'assistant de création (chaque type), capture une image par écran et relève toute erreur JavaScript.
 * Résultat : <dossier>/tour.json. Ne démarre aucun serveur.
 */
export function runDevTour(win: BrowserWindow, outDir: string, log: (m: string) => void): void {
  const js = <T>(code: string) => win.webContents.executeJavaScript(code, true) as Promise<T>;
  const errors: string[] = [];
  const visited: string[] = [];
  win.webContents.on('console-message', (e) => {
    if (e.level === 'error' || e.level === 'warning') errors.push(`${e.level}: ${e.message}`.slice(0, 300));
  });
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const shot = async (name: string) => fs.writeFileSync(path.join(outDir, `${name.replace(/[^a-z0-9-]/gi, '_')}.png`), (await win.webContents.capturePage()).toPNG());
  const click = (sel: string, text?: string) =>
    js<boolean>(`(() => { const el = [...document.querySelectorAll(${JSON.stringify(sel)})].find(x => ${text ? `x.textContent.trim().startsWith(${JSON.stringify(text)})` : 'true'}); if (!el) return false; el.click(); return true; })()`);
  const errorShown = () => js<string | null>(`(() => { const a = document.querySelector('.alert.error'); return a ? a.textContent.slice(0, 200) : null; })()`);

  win.webContents.once('did-finish-load', async () => {
    try {
      await js(`window.addEventListener('error', (e) => console.error('UNCAUGHT ' + e.message)); window.addEventListener('unhandledrejection', (e) => console.error('UNHANDLED ' + (e.reason && e.reason.message)));`);
      await wait(2000);
      const servers = await js<string[]>(`[...document.querySelectorAll('.sidebar .item:not(.nav)')].map(x => x.textContent.trim())`);
      for (let i = 0; i < servers.length; i++) {
        await js(`document.querySelectorAll('.sidebar .item:not(.nav)')[${i}].click()`);
        await wait(800);
        const tabs = await js<string[]>(`[...document.querySelectorAll('.tabs button')].map(x => x.textContent.trim())`);
        for (const t of tabs) {
          await click('.tabs button', t);
          await wait(1500);
          visited.push(`${servers[i]} › ${t}`);
          const err = await errorShown();
          if (err) errors.push(`affiché dans ${servers[i]} › ${t} : ${err}`);
          await shot(`${i}-${t}`);
        }
      }
      if (await click('.sidebar .foot button, .sidebar .item', 'Paramètres')) {
        await wait(1500);
        visited.push('Paramètres');
        await shot('parametres');
      }
      if (await click('button', 'Nouveau serveur')) {
        for (const t of ['Vanilla', 'Paper', 'Purpur', 'Fabric', 'Forge', 'NeoForge', 'Purpur']) {
          await click('.type', t);
          await wait(2500);
          visited.push(`Assistant › ${t}`);
          const err = await errorShown();
          if (err) errors.push(`assistant ${t} : ${err}`);
        }
        await shot('assistant');
      }
    } catch (e) {
      errors.push(`tour interrompu : ${String(e)}`);
    }
    fs.writeFileSync(path.join(outDir, 'tour.json'), JSON.stringify({ visited, errors }, null, 2));
    log(`tour interface : ${visited.length} écrans, ${errors.length} erreur(s)`);
    win.destroy();
  });
}
