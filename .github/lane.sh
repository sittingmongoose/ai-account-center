set -euo pipefail
case "$(uname -s)" in
  Linux|MINGW*|MSYS*|CYGWIN*)
    date -u +"FINAL start %s %FT%TZ"
    cargo fmt -p aac-store --check
    cargo fmt --manifest-path native/aac-usage/Cargo.toml --check
    for check in personal inventory line-endings docs one-file-policy wire-words; do
      cargo run --locked -p aac-xtask -- check "$check"
    done
    if [ "$(uname -s)" = Linux ]; then
      cargo clippy -p aac-store --release --all-targets --locked -- -D warnings
      cargo test --locked -p aac-store --no-fail-fast
    else
      cp crates/aac-store/src/fsx.rs /tmp/fsx.rs.orig
      perl -0pi -e 's/let file = OpenOptions::new\(\)\n        \.access_mode\(0\)\n        \.share_mode\(FILE_SHARE_READ \| FILE_SHARE_WRITE \| FILE_SHARE_DELETE\)\n        \.open\(path\)\n        \.ok\(\)\?;/let file = File::open(path).ok()?;/' crates/aac-store/src/fsx.rs
      grep -q 'let file = File::open(path).ok()?;' crates/aac-store/src/fsx.rs
      set +e
      timeout 420 cargo test --locked -p aac-store --test store_runs held_sealed_segments_keep_the_clean_close_shortcut_and_query -- --exact > /tmp/red-h2-final.log 2>&1
      rc=$?
      set -e
      cp /tmp/fsx.rs.orig crates/aac-store/src/fsx.rs
      if [ "$rc" -eq 0 ] || [ "$rc" -eq 124 ]; then
        echo "RED_H2_FINAL_BAD rc=$rc"
        tail -60 /tmp/red-h2-final.log
        exit 1
      fi
      grep -q 'share mode 0' /tmp/red-h2-final.log
      echo "RED_H2_FINAL_OK rc=$rc"
      cargo test --locked -p aac-store --no-fail-fast
    fi
    date -u +"FINAL end %s %FT%TZ"
    ;;
esac
echo FINAL_OK
