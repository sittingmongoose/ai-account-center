set -u
cargo build --locked -p aac-agent 2>&1 | tail -3
cargo test --locked -p aac-http --test it rev_cancel -- --test-threads=1 --nocapture 2>&1 | tail -80
cargo test --locked -p aac-http --test it antigravity_signin_from_the_button_renews_the_login_on_another_computer -- --nocapture 2>&1 | tail -8
echo DONE
