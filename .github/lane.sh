set -u
cargo test --locked -p aac-agent --lib -- signin_session::journal::tests::rev2_how_often --show-output > agent.log 2>&1
echo "agent exit $?"; grep -E "^REV2|^error|^test " agent.log | sed 's/^/RESULT-OFTEN /'
exit 0
