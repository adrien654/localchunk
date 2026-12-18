import type { BrowserWindow } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';

/**
 * Scénario de test de l'interface, UNIQUEMENT en développement (jamais chargé dans l'app installée) :
 * clique « Démarrer », attend « En ligne », envoie « list », puis ferme la fenêtre
 * pour vérifier l'arrêt propre à la fermeture.
 */
export function runDevE2E(win: BrowserWindow, outDir: string, log: (m: string) => void): void {
  const js = (code: string) => win.webContents.executeJavaScript(code, true);
  const shot = async (name: string) => fs.writeFileSync(path.join(outDir, name), (await win.webContents.capturePage()).toPNG());
  const waitFor = async (cond: string, timeoutMs: number) => {
    const t0 = Date.now();
    while (Date.now() - t0 < timeoutMs) {
      if (await js(cond)) return true;
      await new Promise((r) => setTimeout(r, 500));
    }
    return false;
  };
  const clickButton = (label: string) => js(`(() => { const b = [...document.querySelectorAll('button')].find(x => x.textContent.trim() === ${JSON.stringify(label)}); if (!b || b.disabled) return false; b.click(); return true; })()`);

  win.webContents.once('did-finish-load', async () => {
    try {
      await new Promise((r) => setTimeout(r, 1500));
      if (process.env.MCM_DEV_E2E_SETTINGS) {
        await js(`[...document.querySelectorAll('.sidebar .item.nav')].pop().click()`);
        await new Promise((r) => setTimeout(r, 2500));
        await shot('e2e-parametres-playit.png');
        win.close();
        return;
      }
      const clickSel = (sel: string) => js(`(() => { const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return false; e.click(); return true; })()`);
      if (process.env.MCM_DEV_E2E_TABS) {
        const pick = process.env.MCM_DEV_E2E_SERVER;
        if (pick) await js(`[...document.querySelectorAll('.sidebar .item:not(.nav)')].find(e => e.textContent.includes(${JSON.stringify(pick)}))?.click()`);
        else await clickSel('.sidebar .item:not(.nav)');
        await new Promise((r) => setTimeout(r, 800));
        for (const name of (process.env.MCM_DEV_E2E_TABS === '1' ? ['Joueurs', 'Fichiers', 'Réglages'] : process.env.MCM_DEV_E2E_TABS!.split(','))) {
          await js(`[...document.querySelectorAll('.tabs button')].find(b => b.textContent === ${JSON.stringify(name)}).click()`);
          await new Promise((r) => setTimeout(r, 2500));
          await shot(`e2e-onglet-${(pick ?? '').replace(/\W/g, '')}-${name}.png`);
        }
        win.close();
        return;
      }
      log(`[e2e] clic serveur: ${await clickSel('.sidebar .item:not(.nav)')}`);
      await new Promise((r) => setTimeout(r, 500));
      log(`[e2e] clic Démarrer: ${await clickButton('Démarrer')}`);
      const ok = await waitFor(`document.querySelector('.badge.on')?.textContent === 'En ligne'`, 180_000);
      log(`[e2e] en ligne: ${ok}`);
      const tab = (name: string) => js(`[...document.querySelectorAll('.tabs button')].find(b => b.textContent === ${JSON.stringify(name)}).click()`);
      await tab('Console');
      await new Promise((r) => setTimeout(r, 500));
      await js(`(() => { const i = document.querySelector('.console input'); const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; set.call(i, 'list'); i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
      await new Promise((r) => setTimeout(r, 300));
      await js(`document.querySelector('.console form').requestSubmit()`);
      const listed = await waitFor(`document.querySelector('.console .out').textContent.includes('players online')`, 10_000);
      log(`[e2e] commande list affichée: ${listed}`);
      await shot('e2e-console.png');
      await tab('Aperçu');
      await new Promise((r) => setTimeout(r, 9000));
      await shot('e2e-apercu.png');
      await clickSel('.sidebar .item.nav');
      await new Promise((r) => setTimeout(r, 2500));
      await shot('e2e-accueil.png');
      await js(`[...document.querySelectorAll('.sidebar .item.nav')].pop().click()`);
      await new Promise((r) => setTimeout(r, 2500));
      await shot('e2e-parametres.png');
      log('[e2e] fermeture de la fenêtre');
      win.close();
      await new Promise((r) => setTimeout(r, 1500));
      if (!win.isDestroyed()) await shot('e2e-closing.png');
    } catch (e) {
      log(`[e2e] erreur: ${(e as Error).message}`);
    }
  });
}
