import * as path from 'node:path';

/**
 * dossier Windows validé. %SystemRoot% est une variable d'environnement qu'un programme
 * de l'utilisateur peut redéfinir : sans contrôle, PowerShell/netsh — y compris la commande lancée
 * avec l'accord administrateur (UAC) pour le pare-feu — pourraient être remplacés par un faux.
 */
export function systemRoot(): string {
  const v = process.env.SystemRoot ?? '';
  return /^[A-Za-z]:\\Windows$/i.test(v) ? v : 'C:\\Windows';
}
export const powershellExe = () => path.join(systemRoot(), 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
export const netshExe = () => path.join(systemRoot(), 'System32', 'netsh.exe');
export const system32 = () => path.join(systemRoot(), 'System32');
