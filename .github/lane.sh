set -u
status=0
mkdir -p proof
say() { echo "RESULT $*"; }
os=$(uname -s)
case "$os" in
  Linux) MACHINE=Linux ;;
  Darwin) MACHINE=Mac ;;
  *) MACHINE=Windows ;;
esac
echo "machine $MACHINE ($os)"
if [ "$MACHINE" = Mac ]; then
  ( cd macos-bar && swift build ) >proof/build.log 2>&1 || { say "Mac: build FAILED"; tail -20 proof/build.log; exit 1; }
  ( cd macos-bar && swift run ccs-bar-check ) >proof/check.log 2>&1
  code=$?
  grep -h "^PASS \|^FAIL " proof/check.log | grep -c "^PASS " | sed 's/^/mac PASS count: /'
  grep -h -A6 "^FAIL " proof/check.log | head -40
  if [ "$code" -ne 0 ]; then say "Mac: the check is red as it should be"; else say "Mac: the check stayed green and it must be red"; status=1; fi
fi
if [ "$MACHINE" = Windows ]; then
  pwsh -NoProfile -File windows-bar/scripts/Install-Sdk.ps1 >proof/sdk.log 2>&1 || { say "Windows: sdk FAILED"; tail -15 proof/sdk.log; exit 1; }
  pwsh -NoProfile -File windows-bar/scripts/Build.ps1 >proof/build.log 2>&1 || { say "Windows: build FAILED"; tail -20 proof/build.log; exit 1; }
  pwsh -NoProfile -File windows-bar/scripts/Check.ps1 >proof/check.log 2>&1
  code=$?
  grep -h "FAIL" proof/check.log | head -30
  grep -h "count-up\|pack_button\|pack_amounts\|meter_counts\|count_up" proof/check.log | head -10
  if [ "$code" -ne 0 ]; then say "Windows: the check is red as it should be"; else say "Windows: the check stayed green and it must be red"; status=1; fi
fi
exit $status
