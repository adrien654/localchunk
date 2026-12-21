import { app, dialog } from 'electron';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { t } from '../shared/i18n';

/**
 * Le lanceur de l'AppImage ajoute « --no-sandbox » quand le système interdit les espaces de noms utilisateur
 * (sinon l'app ne démarrerait pas). L'isolation de Chromium est alors réduite : on le dit, une seule fois.
 * Lu dans process.argv : app.enableSandbox() retire l'option de app.commandLine.
 */
export function warnIfUnsandboxed(log: (msg: string) => void): void {
  if (process.platform !== 'linux' || !process.argv.includes('--no-sandbox')) return;
  log('isolation Chromium réduite (--no-sandbox)');
  const marker = path.join(app.getPath('userData'), 'sandbox-notice');
  if (fs.existsSync(marker)) return;
  try {
    fs.writeFileSync(marker, '');
  } catch {
    /* affiché à nouveau la prochaine fois */
  }
  void dialog.showMessageBox({
    type: 'warning',
    title: 'LocalChunk',
    message: t('Une protection du système est désactivée'),
    detail: t('Ton système Linux bloque l\'isolation de l\'interface dans la version AppImage. LocalChunk fonctionne, mais avec une protection en moins. Pour la retrouver, installe la version .deb (Ubuntu, Debian).'),
    noLink: true,
  });
}
