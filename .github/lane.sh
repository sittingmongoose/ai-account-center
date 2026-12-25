set -uo pipefail
if command -v swift >/dev/null 2>&1; then
  cd macos-bar && swift build 2>&1 | tail -15 && swift run ccs-bar-check 2>&1 | tail -40 && cd ..
fi
if command -v pwsh >/dev/null 2>&1; then
  pwsh -NoProfile -File windows-bar/scripts/Install-Sdk.ps1 2>&1 | tail -3
  pwsh -NoProfile -File windows-bar/scripts/Build.ps1 2>&1 | tail -10
  pwsh -NoProfile -File windows-bar/scripts/Check.ps1 2>&1 | tail -40
fi
echo red-bars-done
