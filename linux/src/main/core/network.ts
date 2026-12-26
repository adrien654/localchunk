import { execFile } from 'node:child_process';
import * as os from 'node:os';
import * as path from 'node:path';
import { UserError } from './errors';
import { netshExe, powershellExe } from './winpaths';
import { isInside } from './fsSafe';
import { t } from '../../shared/i18n';

// ---------------------------------------------------------------------------
// Adresses IP privées (pour jouer en Wi-Fi local)
// ---------------------------------------------------------------------------
const VIRTUAL = /^(?:docker|br-|virbr|veth|tun|wg|lxc|podman)|vEthernet|VirtualBox|VMware|Hyper-V|WSL|Loopback|Tailscale|ZeroTier|vpn|TAP|Bluetooth/i;

export function isPrivateIPv4(ip: string): boolean {
  const p = ip.split('.').map(Number);
  if (p.length !== 4 || p.some((x) => !Number.isInteger(x) || x < 0 || x > 255)) return false;
  return p[0] === 10 || (p[0] === 172 && p[1]! >= 16 && p[1]! <= 31) || (p[0] === 192 && p[1] === 168);
}

/** Adresses IPv4 privées des cartes réseau physiques (Wi-Fi / Ethernet), la plus probable en premier. */
export function privateAddresses(): string[] {
  const out: { ip: string; score: number }[] = [];
  for (const [name, list] of Object.entries(os.networkInterfaces())) {
    for (const a of list ?? []) {
      if (a.family !== 'IPv4' || a.internal || !isPrivateIPv4(a.address)) continue;
      let score = VIRTUAL.test(name) ? 0 : 2;
      if (/wi-?fi|wlan|sans fil/i.test(name)) score += 2;
      if (a.address.startsWith('192.168.')) score += 1;
      out.push({ ip: a.address, score });
    }
  }
  return out.sort((a, b) => b.score - a.score).map((x) => x.ip);
}

// ---------------------------------------------------------------------------
// Profil réseau Windows (Privé / Public)
// ---------------------------------------------------------------------------
const PS = powershellExe;
const NETSH = netshExe;

function run(file: string, args: string[], timeout = 15_000): Promise<{ code: number; out: string }> {
  // execFile : pas de shell ; tous les arguments sont fixes ou validés.
  return new Promise((resolve) => {
    execFile(file, args, { windowsHide: true, timeout }, (err, stdout) => {
      const code = err ? (typeof (err as NodeJS.ErrnoException & { code?: unknown }).code === 'number' ? ((err as unknown as { code: number }).code) : 1) : 0;
      resolve({ code, out: String(stdout ?? '') });
    });
  });
}

/** Catégories des réseaux connectés (valeurs non traduites : Public, Private, DomainAuthenticated). */
export async function networkCategories(): Promise<string[]> {
  if (process.platform !== 'win32') return [];
  const r = await run(PS(), ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', '(Get-NetConnectionProfile).NetworkCategory | ForEach-Object { $_.ToString() }']);
  return r.out
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter((s) => /^(Public|Private|DomainAuthenticated)$/.test(s));
}

// ---------------------------------------------------------------------------
// Pare-feu Windows : une règle précise par serveur
// (ce java.exe, ce port TCP, réseaux PRIVÉS uniquement, entrant)
// ---------------------------------------------------------------------------
export function ruleName(serverId: string): string {
  if (!/^[a-f0-9-]{36}$/.test(serverId)) throw new Error(t('id invalide'));
  return `LocalChunk-${serverId}`;
}

export async function ruleExists(serverId: string): Promise<boolean> {
  if (process.platform !== 'win32') return true;
  // Le code de retour de netsh ne dépend pas de la langue de Windows (0 = la règle existe).
  const r = await run(NETSH(), ['advfirewall', 'firewall', 'show', 'rule', `name=${ruleName(serverId)}`]);
  return r.code === 0;
}

/** PowerShell ferme aussi une chaîne avec les apostrophes typographiques (profil Windows « O’Brien ») : toutes sont doublées. */
export function psQuote(s: string): string {
  return `'${s.replace(/['\u2018-\u201b]/g, '$&$&')}'`;
}

/** Lance un script PowerShell FIXE en administrateur (fenêtre UAC que l'utilisateur doit accepter). */
async function runElevated(innerScript: string, logFile?: string): Promise<void> {
  const encoded = Buffer.from(innerScript, 'utf16le').toString('base64');
  const outer = `try { $p = Start-Process -FilePath ${psQuote(PS())} -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','${encoded}'; exit $p.ExitCode } catch { exit 1223 }`;
  const r = await run(PS(), ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', outer], 120_000);
  if (r.code === 1223) {
    throw new UserError(t('La règle de pare-feu n\'a pas été créée : la demande Windows (administrateur) a été refusée.'), t('Relance et clique « Oui » dans la fenêtre Windows, ou passe le serveur en mode « Ce PC uniquement ».'));
  }
  if (r.code !== 0) {
    throw new UserError(
      t('Windows n\'a pas pu modifier le pare-feu (code {0}).', r.code),
      logFile ? t('Le détail est dans le fichier {0}. En attendant, passe le serveur en mode « Ce PC uniquement ».', logFile) : t('Réessaie ; si ça recommence, passe le serveur en mode « Ce PC uniquement ».'),
    );
  }
}

/**
 * Crée (ou remplace) la règle entrante du serveur. Valeurs strictement validées :
 * id (UUID), port (entier), chemin de java.exe (dans le dossier Java de l'application, sans guillemets).
 */
export async function ensureFirewallRule(serverId: string, port: number, javaExe: string, runtimesDir: string, logFile?: string): Promise<void> {
  const name = ruleName(serverId);
  // Validation d'abord, sur tous les systèmes (aucune valeur douteuse n'atteint jamais une commande).
  if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new Error(t('port invalide'));
  if (!isInside(runtimesDir, javaExe) || !(process.platform === 'win32' ? /\\java\.exe$/i : /\/java$/).test(javaExe) || /["'`$\r\n]/.test(javaExe)) throw new Error(t('chemin java invalide'));
  if (process.platform !== 'win32') return; // Linux : pas de règle automatique (pare-feu géré par l'utilisateur)
  if (logFile && /['"`$\r\n]/.test(logFile)) logFile = undefined;
  // La sortie de netsh (sans aucun secret) est écrite dans un journal pour diagnostiquer un échec.
  const script = [
    `& ${psQuote(NETSH())} advfirewall firewall delete rule ${psQuote(`name=${name}`)} | Out-Null`,
    `$out = & ${psQuote(NETSH())} advfirewall firewall add rule ${psQuote(`name=${name}`)} dir=in action=allow ${psQuote(`program=${javaExe}`)} protocol=TCP localport=${port} remoteip=localsubnet profile=private enable=yes 2>&1 | Out-String`,
    '$code = $LASTEXITCODE',
    // No elevated writes to user-writable filesystem paths.
    'exit $code',
  ].join('\n');
  await runElevated(script);
  if (!(await ruleExists(serverId))) throw new UserError(t('La règle de pare-feu n\'a pas été créée.'), t('Réessaie ; si ça recommence, passe le serveur en mode « Ce PC uniquement ».'));
}

export async function removeFirewallRule(serverId: string): Promise<void> {
  if (process.platform !== 'win32' || !(await ruleExists(serverId))) return;
  await runElevated(`& ${psQuote(NETSH())} advfirewall firewall delete rule ${psQuote(`name=${ruleName(serverId)}`)} | Out-Null\nexit $LASTEXITCODE`);
}
