import pathlib, subprocess, re
ROOT = pathlib.Path("native/aac-usage/src")
SI, OMP, FSX = ROOT / "scan_index.rs", ROOT / "read/omp.rs", ROOT / "fsx.rs"
MUTANTS = {
    "header_ignores_size": (SI, "|| entry.size != meta.len() ", ""),
    "header_ignores_identity": (SI, "entry.device != device || entry.inode != inode || ", ""),
    "header_ignores_change": (SI, " || entry.changed != changed {", " {"),
    "deleted_logs_stay": (SI, "self.logs.retain(|_, entry| entry.mark == pass);", "let _ = pass;"),
    "finish_logs_after_a_cut_pass": (ROOT / "read/codex.rs", "book.finish_logs(complete);", "let _ = complete; book.finish_logs(true);"),
    "omp_not_dropped_without_base": (OMP, "        book.drop_omp();\n", ""),
    "trim_keeps_oldest": (SI, "order.sort_by_key(|entry| std::cmp::Reverse(entry.0));", "order.sort_by_key(|entry| entry.0);"),
    "sandbox_keeps_children": (OMP, "book.drop_children(id);\n", ""),
    "folder_not_settled": (FSX, "settled(changed.filter(|value| *value != 0)?)", "changed.filter(|value| *value != 0)"),
    "unseen_dirs_silent": (OMP, "                truncated = true;\n            }", "            }"),
    "checkout_not_dropped": (SI, "&& !is_checkout(home, path)", ""),
    "linked_result_not_dropped": (SI, "&& within_home(home, path) ", ""),
    "book_of_another_home": (SI, "if reader.name()? != Name::from_os(home.as_os_str()) {", "if reader.name()? != Name::from_os(home.as_os_str()) && false {"),
    "book_checksum_ignored": (SI, "!= &bytes[body_end..] {", "!= &bytes[body_end..] && false {"),
    "unsettled_log_saved": (SI, "crate::read::codex::settled_change(changed).is_none() || ", ""),
    "omp_tree_not_dropped_at_cap": (SI, "                self.drop_tree(Root::Omp);\n                trimmed.listings", "                trimmed.listings"),
}
originals = {path: path.read_text() for path, _, _ in MUTANTS.values()}
for name, (path, old, new) in MUTANTS.items():
    text = originals[path]
    if text.count(old) != 1:
        print(f"MUTANT {name}: PATTERN {text.count(old)}", flush=True)
        continue
    path.write_text(text.replace(old, new))
    done = subprocess.run(
        ["cargo", "test", "--locked", "--manifest-path", "native/aac-usage/Cargo.toml", "--no-fail-fast", "--lib", "--test", "slow_passes",
         "--test", "scan_index", "--test", "sealed_folders"],
        capture_output=True, text=True)
    path.write_text(text)
    failed = re.findall(r"^test (\S+) \.\.\. FAILED", done.stdout, re.M)
    broke = "could not compile" in done.stderr
    verdict = "DID NOT COMPILE" if broke else f"caught by {failed[:4]}" if done.returncode else "SURVIVED"
    print(f"MUTANT {name}: {verdict}", flush=True)
    if broke:
        print("\n".join(done.stderr.splitlines()[-20:]))
