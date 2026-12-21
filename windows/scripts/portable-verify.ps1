# Embarque dans le lanceur portable : 0 = l'app decompressee est intacte, 1 = a decompresser de nouveau.
# Seuls des objets .NET sont utilises (rapide, aucun module PowerShell a charger).
param([string]$Dir, [string]$List)
$ErrorActionPreference = 'Stop'
try {
  $sha = New-Object System.Security.Cryptography.SHA256CryptoServiceProvider
  $want = @{}
  foreach ($l in [IO.File]::ReadAllLines($List)) { if ($l.Length -gt 65) { $want[$l.Substring(65)] = $l.Substring(0, 64) } }
  $n = 0
  foreach ($f in [IO.Directory]::GetFiles($Dir, '*', 'AllDirectories')) {
    $r = $f.Substring($Dir.Length + 1)
    if ($r -eq '.lc-unpacked') { continue }
    # Fichier en trop : une DLL deposee a cote de l'app serait chargee par Windows.
    if (-not $want.ContainsKey($r)) { exit 1 }
    $s = New-Object IO.FileStream($f, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
    try { $h = [BitConverter]::ToString($sha.ComputeHash($s)).Replace('-', '') } finally { $s.Close() }
    if ($h -ne $want[$r]) { exit 1 }
    $n++
  }
  if ($n -eq 0 -or $n -ne $want.Count) { exit 1 }
  exit 0
} catch { exit 1 }
