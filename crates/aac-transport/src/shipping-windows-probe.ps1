# The dashboard's agent swap, Windows: probe and run. 87 means the live agent is not the pinned one.
$ErrorActionPreference='Stop'
$d=Join-Path $env:LOCALAPPDATA 'ai-account-center\bin'
$f=Join-Path $d 'aac-agent.exe'
$p=Join-Path $d ('aac-agent-__AAC_AGENT_SHA256__.part')
$h='__AAC_AGENT_SHA256__'
$mode='__AAC_MODE__'
if ($mode -ne 'probe' -and $mode -ne 'run') { exit 1 }
# What a name holds: its digest, or why it holds none. The same read as the swap text's St.
function St([string]$n){ if([System.IO.Directory]::Exists($n)){return 'not-a-file'}; if(-not[System.IO.File]::Exists($n)){return 'absent'}; try{return (Get-FileHash -LiteralPath $n -Algorithm SHA256).Hash.ToLowerInvariant()}catch{return 'unreadable'} }
$l=St $f; $q=St $p; $r='readback: outcome='
if ($l -ne $h) { [Console]::Out.WriteLine($r+'probe-not-pinned live='+$l+' staged='+$q); exit 87 }
if ($mode -eq 'run') { & $f; exit $LASTEXITCODE }
$v=@(& $f --version 2>$null)
if ($LASTEXITCODE -ne 0 -or ($v -join '').Length -eq 0) { [Console]::Out.WriteLine($r+'probe-not-launchable live='+$l+' staged='+$q); exit 87 }
[Console]::Out.WriteLine($r+'live live='+$l+' staged='+$q)
[Console]::Out.Write(($v -join [char]10))
exit 0
