path+=("$HOME/.local/bin" "$HOME/.bun/bin" /opt/homebrew/bin)

newest_xcode() {
  local xcode
  local -A found
  for xcode in "$1"/Xcode*.app(N-/); do
    found[$(plutil -extract CFBundleShortVersionString raw "$xcode/Contents/Info.plist")]=${xcode:A}/Contents/Developer
  done
  local versions=(${(Onk)found})
  print -r -- "${versions:+$found[$versions[1]]}"
}

if [[ -z ${DEVELOPER_DIR:-} ]] && ! xcrun --find actool > /dev/null 2>&1; then
  developer=$(newest_xcode /Applications)
  if [[ -n $developer ]]; then export DEVELOPER_DIR=$developer; fi
fi
