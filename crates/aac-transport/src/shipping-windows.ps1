# The dashboard's agent swap, Windows side. shipping.rs substitutes __AAC_AGENT_SHA256__ and
# __AAC_MODE__ and sends this text as one -EncodedCommand.
#
# The four outcomes are the POSIX side's exit codes: 0 the requested agent is live, verified and
# launched; 3 a step failed or was refused and a launchable agent is live; 87 the staged file was
# wrong or did not launch and nothing moved; 4 no launchable agent is live.
#
# A running image can be renamed but not overwritten, so the replaced agent is renamed aside to
# a name its own digest spells, the verified staged copy is renamed in, and every failure is
# decided from Get-FileHash and --version afterwards, never from the step that was attempted.
# Get-FileHash throws for a missing, unreadable or sharing-locked file, so every read goes
# through St, which answers 'absent', 'not-a-file' or 'unreadable' instead of terminating.
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$d=Join-Path $env:LOCALAPPDATA 'ai-account-center\bin'
$f=Join-Path $d 'aac-agent.exe'
$p=Join-Path $d 'aac-agent-__AAC_AGENT_SHA256__.part'
$s=Join-Path $d 'aac-agent-__AAC_AGENT_SHA256__.staged.exe'
$h='__AAC_AGENT_SHA256__'
$mode='__AAC_MODE__'

function St([string]$n) {
  if ([System.IO.Directory]::Exists($n)) { return 'not-a-file' }
  if (-not [System.IO.File]::Exists($n)) { return 'absent' }
  try {
    $read = Get-FileHash -LiteralPath $n -Algorithm SHA256
    return $read.Hash.ToLowerInvariant()
  } catch {
    return 'unreadable'
  }
}

function Launch([string]$n) {
  if ((St $n).Length -ne 64) { return '' }
  try {
    $v = @(& $n --version 2>$null)
    if ($LASTEXITCODE -ne 0) { return '' }
    return ($v -join "`n")
  } catch { return '' }
}

function Kept {
  $names = @(Get-ChildItem -LiteralPath $d -Filter 'aac-agent-*.keep.exe' -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
  if ($names.Count -eq 0) { return 'none' }
  $shown = @()
  foreach ($name in ($names | Sort-Object | Select-Object -First 8)) { $shown += ($name + ':' + (St (Join-Path $d $name))) }
  $text = $shown -join ','
  if ($names.Count -gt 8) { $text = $text + '(+' + ($names.Count - 8) + ')' }
  return $text
}

function Rb([string]$o) {
  [Console]::Out.WriteLine('readback: outcome=' + $o + ' live=' + (St $f) + ' staged=' + (St $s) + ' part=' + (St $p) + ' keeps=' + (Kept))
}

function Fin([string]$o, [int]$c) {
  if ($c -eq 3 -and (Launch $f) -eq '') { $c = 4 }
  Rb $o
  exit $c
}

if ($mode -eq 'prepare') {
  New-Item -ItemType Directory -Force -Path $d | Out-Null
  if (-not [System.IO.Directory]::Exists($d)) { Fin 'prepare-failed' 1 }
  @{partPath=$p} | ConvertTo-Json -Compress
  exit 0
}

if ($mode -eq 'commit') {
  if ((St $p) -ne $h) { Fin 'staged-mismatch' 87 }
  $live = St $f
  if ($live -eq 'not-a-file') { Fin 'live-not-a-file' 87 }
  if ($live -ne 'absent' -and $live.Length -ne 64) { Fin 'no-keep' 3 }
  try {
    [System.IO.File]::Copy($p, $s, $true)
  } catch {
    Fin 'staged-not-writable' 87
  }
  if ((St $s) -ne $h) { Fin 'staged-mismatch' 87 }
  if ((Launch $s) -eq '') { Fin 'staged-not-launchable' 87 }

  $keep = ''
  if ($live.Length -eq 64) {
    $keep = Join-Path $d ('aac-agent-' + $live + '.keep.exe')
    if ([System.IO.File]::Exists($keep)) {
      try { [System.IO.File]::Delete($f) } catch { $keep = '' }
    } else {
      try { [System.IO.File]::Move($f, $keep) } catch { $keep = '' }
    }
    if ($keep -ne '' -and (St $keep) -ne $live) { $keep = ''; Fin 'no-keep' 3 }
  }

  try {
    [System.IO.File]::Move($s, $f)
  } catch {
    Fin 'move-failed' 3
  }
  if ((St $f) -eq $h) {
    $v = Launch $f
    if ($v -ne '') {
      try { [System.IO.File]::Delete($p) } catch { }
      Rb 'committed'
      [Console]::Out.Write($v)
      exit 0
    }
  }

  $candidates = @()
  if ($keep -ne '') { $candidates += $keep }
  $candidates += @(Get-ChildItem -LiteralPath $d -Filter 'aac-agent-*.keep.exe' -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
  foreach ($k in $candidates) {
    if (-not [System.IO.File]::Exists($k)) { continue }
    $want = ($k -replace '^.*\\', '') -replace '^aac-agent-', '' -replace '\.keep\.exe$', ''
    if ((St $k) -ne $want) { continue }
    try { [System.IO.File]::Copy($k, $f, $true) } catch { }
    if ((St $f) -eq $want) {
      if ((Launch $f) -ne '') { Rb 'recovered-copy'; exit 3 }
    }
    try { [System.IO.File]::Move($k, $f, $true) } catch { }
    if ((St $f) -eq $want) {
      if ((Launch $f) -ne '') { Rb 'recovered-move'; exit 3 }
    }
  }
  Fin 'failed' 4
}

# run executes only bytes that already match the pin: the digest check comes first.
if ((St $f) -ne $h) { Fin 'probe-not-pinned' 87 }
if ($mode -eq 'run') { & $f; exit $LASTEXITCODE }
$v = Launch $f
if ($v -eq '') { Fin 'probe-not-launchable' 87 }
Rb 'live'
[Console]::Out.Write($v)
exit 0
