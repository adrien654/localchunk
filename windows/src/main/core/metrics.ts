import { spawn, type ChildProcessByStdio } from 'node:child_process';
import type { Readable, Writable } from 'node:stream';
import { EventEmitter } from 'node:events';
import * as os from 'node:os';
import * as path from 'node:path';
import type { MetricsSample } from '../../shared/types';
import { powershellExe } from './winpaths';

/**
 * Script PowerShell FIXE (aucun texte utilisateur) lancé une seule fois, qui répond à chaque ligne reçue :
 * entrée  : liste de PID séparés par des virgules (entiers validés côté Node)
 * sortie  : "gpu=<pourcentage>|pid,cpuMs,octets;pid,cpuMs,octets"
 * GPU : compteur « GPU Engine » (nom anglais, non traduit par Windows) ; moteur 3D, max par carte graphique.
 */
const SAMPLER_SCRIPT = `
$ErrorActionPreference = 'SilentlyContinue'
while ($null -ne ($line = [Console]::In.ReadLine())) {
  $gpu = -1
  try {
    $s = (Get-Counter -Counter '\\GPU Engine(*engtype_3D)\\Utilization Percentage' -MaxSamples 1).CounterSamples
    $byAdapter = @{}
    foreach ($x in $s) {
      if ($x.InstanceName -match 'luid_(0x[0-9a-f]+_0x[0-9a-f]+)') { $k = $Matches[1] } else { $k = 'x' }
      $byAdapter[$k] = [double]$byAdapter[$k] + $x.CookedValue
    }
    $gpu = 0
    foreach ($v in $byAdapter.Values) { if ($v -gt $gpu) { $gpu = $v } }
  } catch { $gpu = -1 }
  $out = @()
  foreach ($id in $line.Split(',')) {
    if ($id -match '^[0-9]{1,10}$') {
      try {
        $p = [System.Diagnostics.Process]::GetProcessById([int]$id)
        $out += ('{0},{1},{2}' -f $id, [long]$p.TotalProcessorTime.TotalMilliseconds, $p.WorkingSet64)
      } catch {}
    }
  }
  [Console]::Out.WriteLine('gpu=' + ([math]::Round($gpu, 1)).ToString([Globalization.CultureInfo]::InvariantCulture) + '|' + ($out -join ';'))
  [Console]::Out.Flush()
}
`;

const HISTORY = 150; // 150 × 2 s = 5 minutes

export class MetricsSampler extends EventEmitter {
  private ps: ChildProcessByStdio<Writable, Readable, null> | null = null;
  private timer: NodeJS.Timeout | null = null;
  private buf = '';
  private waiting = false;
  private lastCpu = cpuTotals();
  private lastProc = new Map<number, { cpuMs: number; t: number }>();
  private history: MetricsSample[] = [];

  constructor(private readonly pids: () => Map<string, number>) {
    super();
  }

  start(): void {
    if (this.timer) return;
    this.spawnSampler();
    this.timer = setInterval(() => this.tick(), 2000);
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    this.ps?.stdin.end();
    this.ps?.kill();
    this.ps = null;
  }

  getHistory(): MetricsSample[] {
    return this.history.slice();
  }

  private spawnSampler(): void {
    if (process.platform !== 'win32') return;
    const exe = powershellExe();
    const ps = spawn(exe, ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', SAMPLER_SCRIPT], {
      shell: false,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'ignore'],
    });
    ps.stdout.setEncoding('utf8');
    ps.stdout.on('data', (d: string) => {
      this.buf += d;
      let i: number;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i).trim();
        this.buf = this.buf.slice(i + 1);
        this.waiting = false;
        if (line.startsWith('gpu=')) this.onReply(line);
      }
    });
    ps.on('exit', () => {
      if (this.ps === ps) {
        this.ps = null;
        this.waiting = false;
        // Relance si le script s'arrête de façon inattendue (avec un délai pour éviter une boucle).
        if (this.timer) setTimeout(() => this.timer && !this.ps && this.spawnSampler(), 10_000);
      }
    });
    ps.on('error', () => undefined);
    ps.stdin.on('error', () => undefined);
    this.ps = ps;
  }

  private tick(): void {
    if (this.ps && !this.waiting) {
      const ids = [...this.pids().values()].filter((p) => Number.isInteger(p) && p > 0);
      this.waiting = true;
      this.ps.stdin.write(`${ids.join(',')}\n`);
    } else if (!this.ps) {
      this.onReply('gpu=-1|');
    }
  }

  private onReply(line: string): void {
    const now = Date.now();
    const [gpuPart, procPart = ''] = line.split('|');
    const gpuRaw = Number(gpuPart!.slice(4));
    const cpuNow = cpuTotals();
    const idle = cpuNow.idle - this.lastCpu.idle;
    const total = cpuNow.total - this.lastCpu.total;
    this.lastCpu = cpuNow;
    const cores = os.cpus().length || 1;

    const byPid = new Map<number, { cpu: number; ramMb: number }>();
    for (const item of procPart.split(';')) {
      const [pidS, cpuS, wsS] = item.split(',');
      const pid = Number(pidS);
      const cpuMs = Number(cpuS);
      const ws = Number(wsS);
      if (!pid || Number.isNaN(cpuMs) || Number.isNaN(ws)) continue;
      const prev = this.lastProc.get(pid);
      const cpu = prev ? Math.max(0, Math.min(100, ((cpuMs - prev.cpuMs) / (now - prev.t) / cores) * 100)) : 0;
      this.lastProc.set(pid, { cpuMs, t: now });
      byPid.set(pid, { cpu: round1(cpu), ramMb: Math.round(ws / 1024 / 1024) });
    }
    const servers: MetricsSample['servers'] = {};
    for (const [id, pid] of this.pids()) {
      const m = byPid.get(pid);
      if (m) servers[id] = m;
    }
    for (const pid of this.lastProc.keys()) if (!byPid.has(pid)) this.lastProc.delete(pid);

    const sample: MetricsSample = {
      t: now,
      cpu: total > 0 ? round1(100 * (1 - idle / total)) : 0,
      ramUsedMb: Math.round((os.totalmem() - os.freemem()) / 1024 / 1024),
      ramTotalMb: Math.round(os.totalmem() / 1024 / 1024),
      gpu: Number.isFinite(gpuRaw) && gpuRaw >= 0 ? round1(Math.min(100, gpuRaw)) : null,
      servers,
    };
    this.history.push(sample);
    if (this.history.length > HISTORY) this.history.shift();
    this.emit('sample', sample);
  }
}

function cpuTotals(): { idle: number; total: number } {
  let idle = 0;
  let total = 0;
  for (const c of os.cpus()) {
    idle += c.times.idle;
    total += c.times.idle + c.times.user + c.times.nice + c.times.sys + c.times.irq;
  }
  return { idle, total };
}

function round1(n: number): number {
  return Math.round(n * 10) / 10;
}
