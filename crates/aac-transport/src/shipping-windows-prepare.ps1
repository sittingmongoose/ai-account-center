# The dashboard's agent swap, Windows: prepare, on the command line.
#
# shipping.rs substitutes __AAC_AGENT_SHA256__ and sends this text as one -Command, so the swap
# script itself never travels on the command line: prepare creates the cache directory, writes
# shipping-windows.ps1 there from stdin, and replies with the two paths the caller needs.
$ErrorActionPreference='Stop'
$mode='__AAC_MODE__'
if ($mode -ne 'prepare') { exit 1 }
$d=Join-Path $env:LOCALAPPDATA 'ai-account-center\bin'
$p=Join-Path $d ('aac-agent-__AAC_AGENT_SHA256__.part')
New-Item -ItemType Directory -Force -Path $d | Out-Null
if (-not [System.IO.Directory]::Exists($d)) { exit 1 }
$w=Join-Path $d 'aac-agent-swap.ps1'
$t=[Console]::In.ReadToEnd()
if ($t.Length -eq 0) { exit 1 }
[System.IO.File]::WriteAllText($w, $t, [System.Text.UTF8Encoding]::new($false))
@{partPath=$p;scriptPath=$w} | ConvertTo-Json -Compress
exit 0
