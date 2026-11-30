# The dashboard's agent swap, POSIX side. shipping.rs substitutes __AAC_AGENT_SHA256__ and
# __AAC_MODE__ and sends this text as one remote command.
#
# The four outcomes are exit codes the caller acts on:
#   0  the requested agent is live, verified and launched
#   3  a step failed or was refused and a verified, launchable agent is live; the read-back names it
#   87 the staged file was wrong or did not launch and nothing moved
#   4  no verified, launchable agent is live; the read-back names every file that still holds one
#
# Every message is one `readback:` line built from the bytes on disk, never from the step that
# was attempted. The live name is not renamed, replaced or removed until its replacement is
# digest-verified and launched at a staging name beside it, and the replaced agent keeps a
# verified copy named by its own digest before anything moves. Recovery copies a candidate to a
# name this run owns, verifies and launches it there, and only then promotes it: no keep is ever
# moved or deleted, and a name that still launches is never overwritten.
set -u
umask 077
d="$HOME/.cache/ai-account-center/bin"
f="$d/aac-agent"
p="$d/aac-agent-__AAC_AGENT_SHA256__.part"
h='__AAC_AGENT_SHA256__'
mode='__AAC_MODE__'
readback_done=0

hash_file() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" 2>/dev/null | cut -d ' ' -f 1
  else shasum -a 256 "$1" 2>/dev/null | cut -d ' ' -f 1
  fi
}

# What a name holds: its digest, or why it holds none. A symlink, a directory and an unreadable
# file read back as themselves instead of as the digest of what they point at.
state() {
  if [ -L "$1" ]; then printf 'symlink'
  elif [ -d "$1" ]; then printf 'not-a-file'
  elif [ -f "$1" ]; then
    found=$(hash_file "$1")
    if [ -n "${found:-}" ]; then printf '%s' "$found"; else printf 'unreadable'; fi
  else printf 'absent'; fi
}

# Every kept copy on this host as name:digest. Eight names are listed and the count is the whole
# truth, so a host with more copies still reports how many it has.
kept() {
  out=
  count=0
  for k in "$d"/aac-agent-*.keep; do
    [ -f "$k" ] && [ ! -L "$k" ] || continue
    count=$((count + 1))
    [ "$count" -le 8 ] || continue
    out="$out,${k##*/}:$(state "$k")"
  done
  if [ "$count" = 0 ]; then
    printf 'none'
  else
    printf '%s' "${out#,}"
    [ "$count" -le 8 ] || printf '(+%s)' "$((count - 8))"
  fi
}

readback() {
  [ "$readback_done" = 0 ] || return 0
  readback_done=1
  printf 'readback: outcome=%s live=%s staged=%s keeps=%s\n' \
    "$1" "$(state "$f")" "$(state "$p")" "$(kept)"
}

# A name launches when it is a regular file whose `--version` exits 0 and says something.
launches() {
  [ -f "$1" ] && [ ! -L "$1" ] || return 1
  line=$("$1" --version 2>/dev/null) || return 1
  [ -n "${line:-}" ]
}

# Report and leave. 3 and 4 are decided from the disk, never from the step that failed, and 3
# needs the evidence it claims: the live name reads back as a digest *and* launches. A launch
# alone, with a refused hash, is not a verified agent and is reported as 4, with the read-back
# naming the copies that still hold one.
finish() {
  code=$2
  case "$code" in
    3|4)
      live_state=$(state "$f")
      if [ "${#live_state}" = 64 ] && launches "$f"; then code=3; else code=4; fi
      ;;
  esac
  readback "$1"
  exit "$code"
}

# A step that exits on its own still reports the disk it leaves behind.
trap 'unexpected=$?; if [ "$readback_done" = 0 ]; then readback "unexpected-exit-$unexpected"; fi' EXIT

case "$mode" in
prepare)
  if ! mkdir -p "$d" 2>/dev/null || [ -L "$d" ] || ! chmod 700 "$d" 2>/dev/null; then
    finish prepare-failed 1
  fi
  readback ready
  exit 0
  ;;
commit)
  if [ ! -f "$p" ] || [ -L "$p" ]; then finish staged-absent 87; fi
  if [ "$(state "$p")" != "$h" ]; then finish staged-mismatch 87; fi
  chmod 700 "$p" 2>/dev/null || finish staged-not-writable 87
  if ! launches "$p"; then finish staged-not-launchable 87; fi
  # A directory or symlink at the live name is left alone: `mv` would move the staged file
  # inside it and the read-back would have to explain a name it changed without meaning to.
  if [ -L "$f" ] || { [ -e "$f" ] && [ ! -f "$f" ]; }; then finish live-not-a-file 87; fi

  # The agent being replaced keeps a verified copy named by its own digest. A copy that already
  # holds these bytes is used as it is; a different file that squats the digest name is left
  # alone, and this run writes a name of its own instead of overwriting or deleting evidence.
  keep=
  if [ -f "$f" ] && [ ! -L "$f" ]; then
    old=$(state "$f")
    if [ "${#old}" = 64 ]; then
      keep="$d/aac-agent-$old.keep"
      if [ -e "$keep" ] && [ "$(state "$keep")" != "$old" ]; then
        keep="$d/aac-agent-$old.$$.keep"
      fi
      if [ ! -f "$keep" ]; then
        ln -f "$f" "$keep" 2>/dev/null || cp -p "$f" "$keep" 2>/dev/null || keep=
      fi
      if [ -n "$keep" ] && [ "$(state "$keep")" != "$old" ]; then keep=; fi
    fi
    if [ -z "$keep" ]; then finish no-keep 3; fi
  fi

  mv -f "$p" "$f" 2>/dev/null || :
  if [ "$(state "$f")" = "$h" ]; then
    line=$("$f" --version 2>/dev/null) || line=
    if [ -n "${line:-}" ]; then
      readback committed
      printf '%s\n' "$line"
      exit 0
    fi
  fi

  # The agent that was live may never have left. Never overwrite a name that still launches: that
  # name is the only runnable copy this host has.
  if launches "$f"; then finish kept-live 3; fi

  # Recover from every recorded copy, the one this run kept first. A keep is never moved or
  # deleted: each candidate is copied to a name this run owns, verified and launched there, and
  # only then promoted and verified at the live name, so a failed attempt cannot consume the only
  # good copy.
  for k in "$keep" "$d"/aac-agent-*.keep; do
    [ -n "$k" ] && [ -f "$k" ] && [ ! -L "$k" ] || continue
    want=${k##*/}
    want=${want#aac-agent-}
    want=${want%.keep}
    case "$want" in *.[0-9]*) want=${want%.*} ;; esac
    [ "${#want}" = 64 ] || continue
    [ "$(state "$k")" = "$want" ] || continue
    cand="$d/aac-agent-recover-$want"
    if ! cp -p "$k" "$cand" 2>/dev/null || ! chmod 700 "$cand" 2>/dev/null || ! launches "$cand"; then
      rm -f "$cand" 2>/dev/null
      continue
    fi
    # Only the bytes this run installed may leave the live name: they are still staged at "$p".
    if [ "$(state "$f")" = "$h" ]; then rm -f "$f" 2>/dev/null; fi
    if mv -f "$cand" "$f" 2>/dev/null && launches "$f"; then
      readback "recovered-copy"
      exit 3
    fi
    rm -f "$cand" 2>/dev/null
  done
  finish failed 4
  ;;
esac

# run executes only bytes that already match the pin: the digest check comes first, as it did
# before the read-back existed.
if [ "$(state "$f")" != "$h" ]; then finish probe-not-pinned 87; fi
if [ "$mode" = run ]; then exec "$f"; fi
line=$("$f" --version 2>/dev/null) || line=
if [ -z "${line:-}" ]; then finish probe-not-launchable 87; fi
readback live
printf '%s\n' "$line"
exit 0
