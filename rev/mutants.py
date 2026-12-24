import pathlib, subprocess, re

ROOT = pathlib.Path("native/aac-usage/src")
SI, OMP, FSX = ROOT / "scan_index.rs", ROOT / "read/omp.rs", ROOT / "fsx.rs"
HTTP = pathlib.Path("crates/aac-http/src/analytics_writers.rs")

USAGE = [
    "cargo", "test", "--locked", "--manifest-path", "native/aac-usage/Cargo.toml", "--no-fail-fast",
    "--lib", "--test", "slow_passes", "--test", "scan_index", "--test", "sealed_folders", "--test", "passes_again",
]
HTTP_TEST = [
    "cargo", "test", "--locked", "-p", "aac-http", "--lib", "trimmed_book",
]

MUTANTS = {
    "header_ignores_size": (SI, "|| entry.size != meta.len() ", "", USAGE),
    "header_ignores_identity": (SI, "entry.device != device || entry.inode != inode || ", "", USAGE),
    "header_ignores_change": (SI, " || entry.changed != changed {", " {", USAGE),
    "deleted_logs_stay": (SI, "self.logs.retain(|_, entry| entry.mark == pass);", "let _ = pass;", USAGE),
    "finish_logs_after_a_cut_pass": (ROOT / "read/codex.rs", "book.finish_logs(complete);", "let _ = complete; book.finish_logs(true);", USAGE),
    "omp_not_dropped_without_base": (OMP, "        book.drop_omp();\n", "", USAGE),
    "trim_keeps_oldest": (SI, "order.sort_by_key(|entry| std::cmp::Reverse(entry.0));", "order.sort_by_key(|entry| entry.0);", USAGE),
    "sandbox_keeps_children": (OMP, "book.drop_children(id);\n", "", USAGE),
    "folder_not_settled": (FSX, "settled(changed.filter(|value| *value != 0)?)", "changed.filter(|value| *value != 0)", USAGE),
    "unseen_dirs_silent": (OMP, "                truncated = true;\n            }", "            }", USAGE),
    "checkout_not_dropped": (SI, "&& !is_checkout(home, path)", "", USAGE),
    "linked_result_not_dropped": (SI, "&& within_home(home, path) ", "", USAGE),
    "book_of_another_home": (SI, "if reader.name()? != Name::from_os(home.as_os_str()) {", "if reader.name()? != Name::from_os(home.as_os_str()) && false {", USAGE),
    "book_checksum_ignored": (SI, "!= &bytes[body_end..] {", "!= &bytes[body_end..] && false {", USAGE),
    "unsettled_log_saved": (SI, "crate::read::codex::settled_change(changed).is_none() || ", "", USAGE),
    "omp_tree_not_dropped_at_cap": (SI, "                self.drop_tree(Root::Omp);\n                trimmed.listings", "                trimmed.listings", USAGE),
    "probe_keeps_a_stamp": (SI, "        let (holds, failed) = discover::holds_logs(kind, path);", "        let (holds, failed) = (false, false);\n        let _ = kind;", USAGE),
    "roots_refuse_links": (SI, "        fsx::Links::Follow\n", "        fsx::Links::Refuse\n", USAGE),
    "freed_slot_keeps_a_root": (SI, "            if current == self.omp_root {\n                self.omp_root = NONE;\n            }\n", "", USAGE),
    "failed_listing_keeps_a_stamp": (SI, "        self.dirty = true;\n        if failure {\n            self.fail(id, depth);\n        }\n        Fresh::Listed", "        self.dirty = true;\n        let _ = failure;\n        Fresh::Listed", USAGE),
    "log_tree_keeps_empty_folders": (SI, "        self.drop_empty_log_folders();\n", "", USAGE),
    "reparse_point_is_any_reparse": (FSX, "    attributes & REPARSE_POINT != 0 && tag & NAME_SURROGATE != 0", "    attributes & REPARSE_POINT != 0", USAGE),
    "gone_root_not_resolved_again": (SI, "        let root = self.root_of(Root::Home);\n        self.result(root, home, cut)", "        self.result(root, home, cut)", USAGE),
    "trimmed_book_silent": (HTTP, '    (answer.read(tool)["bookTrimmed"] == true)', '    (false && answer.read(tool)["bookTrimmed"] == true)', HTTP_TEST),
}

originals = {path: path.read_text() for path, _, _, _ in MUTANTS.values()}
survived = []
for name, (path, old, new, command) in MUTANTS.items():
    text = originals[path]
    if text.count(old) != 1:
        print(f"MUTANT {name}: PATTERN {text.count(old)}", flush=True)
        survived.append(name)
        continue
    path.write_text(text.replace(old, new))
    done = subprocess.run(command, capture_output=True, text=True)
    path.write_text(text)
    failed = re.findall(r"^test (\S+) \.\.\. FAILED", done.stdout, re.M)
    broke = "could not compile" in done.stderr or "error[E" in done.stderr
    verdict = "DID NOT COMPILE" if broke else f"caught by {failed[:3]}" if done.returncode else "SURVIVED"
    print(f"MUTANT {name}: {verdict}", flush=True)
    if done.returncode == 0 or broke:
        survived.append(name)
    if broke:
        print("\n".join(done.stderr.splitlines()[-15:]), flush=True)
print(f"MUTANTS total={len(MUTANTS)} not_caught={len(survived)} names={','.join(survived) if survived else 'none'}", flush=True)
