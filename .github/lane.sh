set -u
mkdir -p proof
AAC_WRITE_TRAY_NUMBER_WORDS=1 cargo test --locked -p aac-views --lib -- number_words --nocapture >proof/write.log 2>&1 && echo "write passed" || { echo "write FAILED"; tail -30 proof/write.log; }
cp tests/fixtures/tray-number-words.txt proof/tray-number-words.txt
head -3 proof/tray-number-words.txt; grep -c "^sample" proof/tray-number-words.txt
grep -n "sample	24	\|sample	25	" proof/tray-number-words.txt | head -3
cargo test --locked -p aac-views --lib -- number_words >proof/check.log 2>&1 && echo "check passed" || { echo "check FAILED"; tail -20 proof/check.log; }
exit 0
