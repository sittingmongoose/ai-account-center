# The dashboard's agent swap, Windows: the prologue the swap text runs with (shipping-windows.ps1).
#
# shipping.rs substitutes __AAC_AGENT_SHA256__ here and in the body, writes the two of them beside
# the agent, and runs them by path with -File, so this text never travels on a command line. The
# launcher half of the same platform is prepared and probed by shipping-windows-prepare.ps1 and
# shipping-windows-probe.ps1; this text is the one that moves an agent.
#
# The four outcomes are the POSIX side's exit codes: 0 the requested agent is live, verified and
# launched; 3 a verified, launchable agent is live and the read-back names it; 87 the staged file
# was wrong or did not launch and nothing moved; 4 no verified, launchable agent is live and the
# read-back names every copy that still holds one.
#
# Get-FileHash throws for a missing, unreadable or sharing-locked file, so every read goes through
# St, which answers 'absent', 'not-a-file' or 'unreadable' instead of terminating.
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$d=Join-Path $env:LOCALAPPDATA 'ai-account-center\bin'
$f=Join-Path $d 'aac-agent.exe'
$p=Join-Path $d ('aac-agent-__AAC_AGENT_SHA256__.part')
$s=Join-Path $d ('aac-agent-__AAC_AGENT_SHA256__.staged.exe')
$h='__AAC_AGENT_SHA256__'

function St([string]$n) {
  if ([System.IO.Directory]::Exists($n)) { return 'not-a-file' }
  if (-not [System.IO.File]::Exists($n)) { return 'absent' }
  try {
    return (Get-FileHash -LiteralPath $n -Algorithm SHA256).Hash.ToLowerInvariant()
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

# Every kept copy on this host as name:digest. Eight names are listed and the count is the whole
# truth, so a host with more copies still reports how many it has.
function Kept {
  $names = @(Get-ChildItem -LiteralPath $d -Filter 'aac-agent-*.keep.exe' -ErrorAction SilentlyContinue | ForEach-Object { $_.Name } | Sort-Object)
  if ($names.Count -eq 0) { return 'none' }
  $shown = @()
  foreach ($name in ($names | Select-Object -First 8)) { $shown += ($name + ':' + (St (Join-Path $d $name))) }
  $text = $shown -join ','
  if ($names.Count -gt 8) { $text = $text + '(+' + ($names.Count - 8) + ')' }
  return $text
}

function Rb([string]$o) {
  [Console]::Out.WriteLine('readback: outcome=' + $o + ' live=' + (St $f) + ' staged=' + (St $s) + ' keeps=' + (Kept))
}

# Report and leave. 3 needs the evidence it claims: the live name reads as a digest and launches.
# Anything less is 4, with the read-back naming every copy that still holds an agent.
function Fin([string]$o, [int]$c) {
  if ($c -eq 3) { if ((St $f).Length -eq 64 -and (Launch $f) -ne '') { $c = 3 } else { $c = 4 } }
  Rb $o
  exit $c
}
