set -uo pipefail
status=0
cargo test --manifest-path native/aac-usage/Cargo.toml --test discovery a_cursor -- --nocapture 2>&1 | tail -50 || status=1
cargo test --manifest-path native/aac-usage/Cargo.toml --test discovery a_linked_cursor -- --nocapture 2>&1 | tail -25 || status=1
cargo test --manifest-path native/aac-usage/Cargo.toml --test discovery -- --ignored --nocapture ten_thousand 2>&1 | tail -15 || status=1
cargo test -p aac-http a_cursor_answer_saying_the_listing_was_whole_and_empty_is_no_usage -- --nocapture 2>&1 | tail -40 || status=1
cargo test -p aac-http an_unused_cursor_reaches_the_store_as_complete -- --nocapture 2>&1 | tail -40 || status=1
exit $status
