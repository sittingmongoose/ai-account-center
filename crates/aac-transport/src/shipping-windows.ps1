# The dashboard's agent swap, Windows: commit. Runs after shipping-windows-prologue.ps1, which
# defines $d/$f/$p/$s/$h, St, Launch, Kept, Rb and Fin.
#
# A running image can be renamed but not overwritten or deleted, so the agent being replaced is
# renamed aside to a name its own digest spells, the verified staged copy is renamed in, and every
# outcome is decided from Get-FileHash and --version afterwards, never from the step attempted.

# The name a kept copy of these bytes goes under. A different file that squats the digest name is
# left alone: this run writes a sibling name of its own instead of overwriting evidence.
function KeepName([string]$digest) {
  $name = Join-Path $d ('aac-agent-' + $digest + '.keep.exe')
  if ([System.IO.File]::Exists($name) -or [System.IO.Directory]::Exists($name)) {
    if ((St $name) -ne $digest) { $name = Join-Path $d ('aac-agent-' + $digest + '.' + $PID + '.keep.exe') }
  }
  return $name
}

# Keep the agent being replaced before anything touches the live name. A rename never loses bytes:
# it moves them to the keep name, and the name stays recorded even when the read-back that follows
# is refused, so recovery can still find it.
function KeepLive([string]$digest) {
  $name = KeepName $digest
  if ((St $name) -eq $digest) { return $name }
  try { [System.IO.File]::Move($f, $name) } catch { return '' }
  return $name
}

# Every recorded copy, this run's first. Non-consuming: a candidate is copied to a name this run
# owns, verified and launched there, and only then promoted and verified at the live name. No keep
# is moved or deleted, so a failed attempt cannot consume the only good copy.
function Recover {
  $names = @()
  if ($keep -ne '') { $names += $keep }
  $names += @(Get-ChildItem -LiteralPath $d -Filter 'aac-agent-*.keep.exe' -ErrorAction SilentlyContinue | Sort-Object Name | ForEach-Object { $_.FullName })
  $i = 0
  foreach ($k in $names) {
    $want = ($k -replace '^.*\\', '') -replace '^aac-agent-', ''
    $want = $want -replace '(\.[0-9]+)?\.keep\.exe$', ''
    if ($want.Length -ne 64) { continue }
    if ((St $k) -ne $want) { continue }
    $i = $i + 1
    $cand = Join-Path $d ('aac-agent-recover-' + $i + '.exe')
    try { [System.IO.File]::Copy($k, $cand, $true) } catch { continue }
    if ((St $cand) -ne $want) { try { [System.IO.File]::Delete($cand) } catch { }; continue }
    if ((Launch $cand) -eq '') { try { [System.IO.File]::Delete($cand) } catch { }; continue }
    # Only the bytes this run installed may leave the live name; they are still staged at $p.
    if ((St $f) -eq $h) { try { [System.IO.File]::Delete($f) } catch { } }
    try { [System.IO.File]::Copy($cand, $f, $true) } catch {
      if (-not [System.IO.File]::Exists($f)) { try { [System.IO.File]::Move($cand, $f) } catch { } }
    }
    if ((St $f) -eq $want -and (Launch $f) -ne '') { try { [System.IO.File]::Delete($cand) } catch { }; Rb 'recovered-copy'; exit 3 }
    try { [System.IO.File]::Delete($cand) } catch { }
  }
}

# I1: the staged file must be the pin, and it must launch at a staging name beside the live one
# before anything touches the live name.
if ((St $p) -ne $h) { Fin 'staged-mismatch' 87 }
$live = St $f
if ($live -eq 'not-a-file') { Fin 'live-not-a-file' 87 }
if ($live -ne 'absent' -and $live.Length -ne 64) { Fin 'no-keep' 3 }
try { [System.IO.File]::Copy($p, $s, $true) } catch { Fin 'staged-not-writable' 87 }
if ((St $s) -ne $h) { Fin 'staged-mismatch' 87 }
if ((Launch $s) -eq '') { Fin 'staged-not-launchable' 87 }

# I2: the agent being replaced keeps a verified copy before the live name changes.
$keep = ''
if ($live.Length -eq 64) {
  $keep = KeepLive $live
  if ($keep -eq '') { Fin 'no-keep' 3 }
  # A running image cannot be deleted, so a refused delete renames it to a copy this run owns
  # instead of failing the swap.
  if ([System.IO.File]::Exists($f)) {
    try { [System.IO.File]::Delete($f) } catch {
      try { [System.IO.File]::Move($f, (Join-Path $d ('aac-agent-' + $live + '.' + $PID + '.keep.exe'))) } catch { }
    }
  }
}
try { [System.IO.File]::Move($s, $f) } catch {
  if ($live -eq 'absent') { Fin 'move-failed' 3 }
}

# Decide from the disk, never from the step that was attempted.
if ((St $f) -eq $h) {
  $v = Launch $f
  if ($v -ne '') {
    try { [System.IO.File]::Delete($p) } catch { }
    Rb 'committed'
    [Console]::Out.Write($v)
    exit 0
  }
}
# The agent that was live may never have left, in which case it is still the answer: name it.
if ((St $f).Length -eq 64 -and (Launch $f) -ne '') { Fin 'kept-live' 3 }
Recover
Fin 'failed' 4
