import contextlib
import datetime
import hashlib
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
WRITER = HERE / "aac-usage"
PINNED = Path("/mnt/Cursor/PM-Experiments/worknode-integration/rules/revision/top26")
LAYOUT_PATH = Path(os.environ.get("AAC_LAYOUT_JSON", PINNED / "layout.json"))
CASES_PATH = Path(os.environ.get("AAC_LAYOUT_CASES", PINNED / "layout-cases.json"))
SHARED_SHA = "069219217385bce22e9e3a9e256e0a0ea08f145df66cea13ad44b94c566bda41"
SKIP_LIST_SHA = "dcd5259f4a62642e4bb63e0a29c1a301f0a528bbce52ad9216da4686d6b6ebd2"
SKIP_CASES_PATH = HERE / "skip-list-cases.json"
PLACES_PATH = HERE / "rule-places.json"
PLACES_SHA = "d397cf42ca1a9aa65eb2fb9b641069c0c256690b7c0305afce9735676ed29183"
KIT_SHA = "513402ab3c8f147a0fdcc72c3ad71d46440731d598be302787fc4a2dc16803d8"
SKIP_CASES_SHA = "bb9ca449e45c8d65f5c526a169ea0caec5e37a20b7ccae5ac1dc0215b4bdbdce"
LAYOUT_SHA = "db791d4ac0a0c3dba6aad99dc09a39896294c7d846eb658d8103a80951fa5d9e"
CASES_SHA = "7f9c88a2937ea44ed54aee8cbb149694c5d757c504d853e04e5fc2c6c237eb35"
SLOT = "aac-usage rules"


def load_writer():
    namespace = {"__file__": str(WRITER), "__name__": "aac_usage_stage_a_tests", "__doc__": ""}
    exec(compile(WRITER.read_bytes(), str(WRITER), "exec"), namespace)
    return namespace


LIB = load_writer()
BEGIN = LIB["BEGIN"]
END = LIB["END"]
OPENING = LIB["RULE_OPENING"]
CLOSING = LIB["RULE_CLOSING"]
HISTORY = LIB["RULE_LAYOUT"]["history"]


def legacy(body="Old body\n"):
    return ("%s\n%s%s\n" % (BEGIN, body, END)).encode()


def tree(home):
    found = {}
    for path in sorted(home.rglob("*")):
        rel = str(path.relative_to(home))
        if path.is_symlink():
            found[rel] = ("link", os.readlink(path))
        elif path.is_file():
            info = path.lstat()
            found[rel] = ("file", path.read_bytes(), stat.S_IMODE(info.st_mode), info.st_nlink)
        else:
            found[rel] = ("dir", stat.S_IMODE(path.lstat().st_mode))
    return found


class CliCase(unittest.TestCase):
    def setUp(self):
        self.keep = tempfile.TemporaryDirectory()
        self.home = Path(self.keep.name).resolve()
        self.env = {"HOME": str(self.home), "USERPROFILE": str(self.home), "PATH": os.defpath,
                    "TMPDIR": str(self.home), "LC_ALL": "C.UTF-8"}

    def tearDown(self):
        self.keep.cleanup()

    def write(self, rel, data):
        path = self.home / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def cli(self, refuse=False):
        before = tree(self.home) if refuse else None
        proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"], env=self.env,
                              capture_output=True, timeout=60)
        out = proc.stdout.decode()
        err = proc.stderr.decode()
        self.assertNotIn("Traceback", err)
        self.assertEqual(proc.returncode, 1 if refuse else 0, out + err)
        if refuse:
            strip = lambda rows: {k: v for k, v in rows.items() if HISTORY not in k}
            self.assertEqual(strip(before), strip(tree(self.home)), out + err)
        return out

    def history_dirs(self):
        root = self.home / HISTORY
        if not root.exists():
            return []
        return sorted(p.name for p in root.iterdir())


class TestEmbedded(unittest.TestCase):
    def test_embedded_shared_hash(self):
        raw = WRITER.read_bytes()
        start = raw.index(b'RULE_SHARED_BEGIN = "')
        start = raw.index(b"\n", start) + 1
        stop = raw.index(b'RULE_SHARED_END = "')
        self.assertEqual(hashlib.sha256(raw[start:stop]).hexdigest(), SHARED_SHA)

    def test_embedded_skip_list_hash(self):
        raw = WRITER.read_bytes()
        start = raw.index(b'RULE_SKIP_LIST_BEGIN = "')
        start = raw.index(b"\n", start) + 1
        stop = raw.index(b'RULE_SKIP_LIST_END = "')
        self.assertEqual(hashlib.sha256(raw[start:stop]).hexdigest(), SKIP_LIST_SHA)

    def test_layout_constants_when_pinned_present(self):
        if not LAYOUT_PATH.exists():
            self.skipTest("pinned layout.json not present on this machine")
        raw = LAYOUT_PATH.read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), LAYOUT_SHA)
        spec = json.loads(raw)
        layout = LIB["RULE_LAYOUT"]
        for key in ("key", "opening", "closing", "starts", "history", "verbs", "sequence", "backup",
                    "done", "cancelled", "lock"):
            self.assertEqual(layout[key], spec[key], key)
        self.assertEqual(list(layout["starts"]), list(spec["starts"]))

    def test_vectors(self):
        if not CASES_PATH.exists():
            self.skipTest("pinned layout-cases.json not present on this machine")
        raw = CASES_PATH.read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), CASES_SHA)
        cases = json.loads(raw)
        self.assertEqual(len(cases), 280)
        self.assertEqual(sum(case["expected"] is not None for case in cases), 236)
        for case in cases:
            edit = {case["name"]: case["body"]}
            try:
                actual = LIB["rule_edit"](case["existing"] or "", edit, case["recorded"])
            except ValueError:
                actual = None
            self.assertEqual(actual, case["expected"], case["case"])
            if actual is not None:
                self.assertEqual(LIB["rule_edit"](actual, edit, actual), actual, case["case"])


class TestInstall(CliCase):
    def test_fresh_install_then_unchanged_then_note_edit(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n- keep\n")
        (self.home / ".codex").mkdir()
        out = self.cli()
        self.assertIn("updated", out)
        self.assertIn("skip", out)
        self.assertIn("Receipt ", out)
        text = claude.read_bytes().decode()
        self.assertTrue(text.startswith(OPENING + "\n" + BEGIN + "\n"))
        self.assertTrue(text.endswith("# Mine\n- keep\n"))
        codex = self.home / ".codex/AGENTS.md"
        self.assertTrue(codex.read_bytes().decode().startswith(OPENING))
        self.assertEqual(self.history_dirs(), ["%020d" % 1])
        txn = self.home / HISTORY / ("%020d" % 1)
        if os.name == "nt":
            self.assertTrue(LIB["rule_private"](self.home / HISTORY, True)[1])
            self.assertTrue(LIB["rule_private"](txn, True)[1])
            self.assertTrue(LIB["rule_private"](txn / "backup.json", False)[1])
        else:
            self.assertEqual(stat.S_IMODE((self.home / HISTORY).lstat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE(txn.lstat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE((txn / "backup.json").lstat().st_mode), 0o600)
        self.assertEqual((txn / "done").read_bytes(), (txn / "backup.json").read_bytes())
        rows = json.loads((txn / "backup.json").read_bytes())[2]
        self.assertEqual({row[0] for row in rows}, {str(claude), str(codex)})
        self.assertIn([str(codex), None, codex.read_bytes().decode()], rows)
        snap = tree(self.home)
        out = self.cli()
        self.assertIn("unchanged", out)
        self.assertNotIn("Receipt ", out)
        self.assertEqual(tree(self.home), snap)
        claude.write_bytes(claude.read_bytes() + b"- later note\n")
        out = self.cli()
        self.assertIn("unchanged", out)
        self.assertEqual(self.history_dirs(), ["%020d" % 1])
        self.assertTrue(claude.read_bytes().decode().endswith("- later note\n"))

    def test_no_change_creates_nothing(self):
        self.write(".claude/CLAUDE.md", b"<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n")
        out = self.cli()
        self.assertIn("managed", out)
        self.assertFalse((self.home / HISTORY).exists())

    def test_legacy_pair_refuses_and_blocks_earlier_target(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.write(".codex/AGENTS.md", b"# Theirs\n" + legacy())
        out = self.cli(refuse=True)
        self.assertIn("error", out)
        self.assertIn("agent-rules adopt", out)
        self.assertEqual(claude.read_bytes(), b"# Mine\n")
        self.assertFalse((self.home / HISTORY).exists())

    def test_unowned_section_refuses(self):
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.cli()
        sectioned = (self.home / ".claude/CLAUDE.md").read_bytes()
        other = Path(self.keep.name).resolve()
        self.assertEqual(other, self.home)
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder).resolve()
            path = home / ".claude/CLAUDE.md"
            path.parent.mkdir(parents=True)
            path.write_bytes(sectioned)
            proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env={**self.env, "HOME": str(home), "USERPROFILE": str(home)}, capture_output=True, timeout=60)
            self.assertEqual(proc.returncode, 1, proc.stdout.decode() + proc.stderr.decode())
            self.assertIn("agent-rules", proc.stdout.decode())
            self.assertFalse((home / HISTORY).exists())

    def test_edited_slot_refuses(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.cli()
        claude.write_bytes(claude.read_bytes().replace(b"AI account usage", b"Edited usage", 1))
        self.cli(refuse=True)

    def test_bad_files_refuse(self):
        for data in (b"---\nname: x\n", b"\x80\x81\n", b"a\x00b\n", b"---\n" + legacy() + b"...\n"):
            with tempfile.TemporaryDirectory() as folder:
                home = Path(folder).resolve()
                path = home / ".claude/CLAUDE.md"
                path.parent.mkdir(parents=True)
                path.write_bytes(data)
                proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                      env={**self.env, "HOME": str(home), "USERPROFILE": str(home)}, capture_output=True, timeout=60)
                self.assertEqual(proc.returncode, 1, proc.stdout.decode() + proc.stderr.decode())
                self.assertEqual(path.read_bytes(), data)
                self.assertFalse((home / HISTORY).exists())

    def test_project_guide_routed_and_broken_starter_refuses(self):
        guide = b"<!-- pm-instructions: v2 start -->\nProject\n<!-- pm-instructions: v2 end -->\n"
        self.write(".codex/AGENTS.md", guide)
        out = self.cli()
        self.assertIn("routed", out)
        self.assertFalse((self.home / HISTORY).exists())
        self.write(".codex/AGENTS.md", b"<!-- agent-core: v1 -->\nCore\n")
        self.cli(refuse=True)

    def test_migrated_home_routes_missing_and_unmarked(self):
        plain = self.write(".claude/CLAUDE.md", b"# Mine\n")
        (self.home / ".codex").mkdir()
        self.write(".agent-guides/receipt.json", b"{}\n")
        out = self.cli()
        self.assertIn("routed", out)
        self.assertEqual(plain.read_bytes(), b"# Mine\n")
        self.assertFalse((self.home / ".codex/AGENTS.md").exists())
        self.assertFalse((self.home / HISTORY).exists())
        (self.home / ".agent-guides/receipt.json").unlink()
        (self.home / ".agent-guides/receipt.json").symlink_to(self.home / "missing")
        out = self.cli()
        self.assertIn("routed", out)
        self.assertFalse((self.home / ".codex/AGENTS.md").exists())

    def test_migrated_home_legacy_still_refuses(self):
        self.write(".claude/CLAUDE.md", b"# Mine\n" + legacy())
        self.write(".agent-guides/receipt.json", b"{}\n")
        self.cli(refuse=True)

    def test_symlink_alias_linked_and_foreign_link_refuses(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        (self.home / ".codex").mkdir()
        (self.home / ".codex/AGENTS.md").symlink_to(claude)
        out = self.cli()
        self.assertIn("linked", out)
        self.assertTrue((self.home / ".codex/AGENTS.md").is_symlink())
        self.assertTrue(claude.read_bytes().decode().startswith(OPENING))
        rows = json.loads((self.home / HISTORY / ("%020d" % 1) / "backup.json").read_bytes())[2]
        self.assertEqual([row[0] for row in rows], [str(claude)])
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder).resolve()
            outside = home / "outside.md"
            outside.write_bytes(b"# Outside\n")
            (home / ".claude").mkdir()
            (home / ".claude/CLAUDE.md").symlink_to(outside)
            good = home / ".codex/AGENTS.md"
            good.parent.mkdir(parents=True)
            good.write_bytes(b"# Good\n")
            proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env={**self.env, "HOME": str(home), "USERPROFILE": str(home)}, capture_output=True, timeout=60)
            self.assertEqual(proc.returncode, 1, proc.stdout.decode() + proc.stderr.decode())
            self.assertEqual(outside.read_bytes(), b"# Outside\n")
            self.assertEqual(good.read_bytes(), b"# Good\n")
            self.assertFalse((home / HISTORY).exists())

    def test_hardlink_aliases_once_each_and_unaccounted_refuses(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        codex = self.home / ".codex/AGENTS.md"
        codex.parent.mkdir(parents=True)
        os.link(claude, codex)
        out = self.cli()
        self.assertIn("linked", out)
        self.assertTrue(claude.samefile(codex))
        rows = json.loads((self.home / HISTORY / ("%020d" % 1) / "backup.json").read_bytes())[2]
        self.assertEqual({row[0] for row in rows}, {str(claude), str(codex)})
        extra = self.home / "extra.md"
        os.link(claude, extra)
        claude.write_bytes(claude.read_bytes() + b"- note\n")
        out = self.cli(refuse=True)
        self.assertIn("unaccounted hard link", out)

    def test_codex_t3_absent_never_created_but_present_updated(self):
        (self.home / ".codex-t3").mkdir()
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.cli()
        self.assertFalse((self.home / ".codex-t3/AGENTS.override.md").exists())
        present = self.write(".codex-t3/AGENTS.override.md", b"# Override\n")
        self.cli()
        self.assertTrue(present.read_bytes().decode().startswith(OPENING))

    def test_per_account_file_updated(self):
        path = self.write(".claude-t3/first/CLAUDE.md", b"# Account\n")
        self.cli()
        self.assertTrue(path.read_bytes().decode().startswith(OPENING))

    def test_busy_lock_refuses(self):
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        lock = self.home / HISTORY / "writing"
        lock.mkdir(parents=True)
        os.chmod(self.home / HISTORY, 0o700)
        os.chmod(lock, 0o700)
        out = self.cli(refuse=True)
        self.assertIn("error", out)
        self.assertTrue(lock.is_dir())

    def test_lock_drafts_preserve_for_interruption_and_recovery(self):
        def run_cli(home):
            env = {"HOME": str(home), "USERPROFILE": str(home), "PATH": os.defpath,
                   "TMPDIR": str(home), "LC_ALL": "C.UTF-8"}
            return subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env=env, capture_output=True, timeout=60)

        for scenario in ("start_half", "done_half_pending",
                         "done_cancelled_half_pending", "done_half_cancelled_record"):
            with tempfile.TemporaryDirectory() as folder:
                home = Path(folder).resolve()
                claude = home / ".claude" / "CLAUDE.md"
                claude.parent.mkdir(parents=True)
                claude.write_bytes(b"Mine.\n")
                proc = run_cli(home)
                self.assertEqual(proc.returncode, 0, proc.stdout.decode() + proc.stderr.decode())
                current = claude.read_bytes().decode()
                lib = load_writer()
                after = lib["rule_edit"](current, {SLOT: "new body"}, current)
                payload = lib["rule_payload"]("install", [[str(claude), current, after]])
                root = home / HISTORY
                child = root / "00000000000000000002"
                if scenario != "start_half":
                    lib["rule_directory"](child)
                    lib["rule_private_write"](child / "backup.json", payload)
                    if scenario == "done_half_cancelled_record":
                        lib["rule_private_write"](child / "cancelled", payload)
                lock = root / "writing"
                lib["rule_directory"](lock)
                lib["rule_private_write"](lock / "writer-v1",
                                          b"rule-guard-v1 " + b"a" * 64 + b"\n")
                drafts = {}
                if scenario == "start_half":
                    lib["rule_directory"](lock / "start")
                    drafts[Path("start/backup.json")] = payload[:len(payload) // 2]
                elif scenario == "done_cancelled_half_pending":
                    drafts[Path("done")] = payload[:len(payload) // 2]
                    drafts[Path("cancelled")] = payload[:len(payload) // 2]
                else:
                    drafts[Path("done")] = payload[:len(payload) // 2]
                for rel, data in drafts.items():
                    lib["rule_private_write"](lock / rel, data)

                proc = run_cli(home)
                self.assertEqual(proc.returncode, 1, scenario + proc.stdout.decode())
                self.assertIn("Another profile writer holds the lock", proc.stdout.decode(), scenario)
                for rel, data in drafts.items():
                    self.assertEqual((lock / rel).read_bytes(), data, scenario)

                new_target = home / ".claude-t3" / "CLAUDE.md"
                new_target.parent.mkdir()
                new_target.write_bytes(b"# New\n")
                proc = run_cli(home)
                self.assertEqual(proc.returncode, 1, scenario + proc.stdout.decode())
                self.assertEqual(new_target.read_bytes(), b"# New\n", scenario)
                for rel, data in drafts.items():
                    self.assertEqual((lock / rel).read_bytes(), data, scenario)
                new_target.unlink()
                new_target.parent.rmdir()

                pin, pending = lib["rule_interruption"](home)
                for rel, data in drafts.items():
                    self.assertEqual((lock / rel).read_bytes(), data, scenario)
                lib["rule_interruption"](home, pin)
                self.assertFalse(lock.exists(), scenario)
                archive = home / ".agent-rules-interruptions-v1" / pin
                for rel, data in drafts.items():
                    self.assertEqual((archive / rel).read_bytes(), data, scenario)
                if pending:
                    saved = lib["RuleHistory"](home, pending=True)
                    lib["rule_recover"](saved, pending, lambda: None)
                self.assertFalse((child / "done").exists(), scenario)
                if scenario != "start_half":
                    self.assertTrue((child / "cancelled").is_file(), scenario)
                new_target.parent.mkdir()
                new_target.write_bytes(b"# New\n")
                proc = run_cli(home)
                self.assertEqual(proc.returncode, 0, scenario + proc.stdout.decode() + proc.stderr.decode())
                self.assertIn("updated", proc.stdout.decode(), scenario)
                self.assertTrue(new_target.read_bytes().decode().startswith(OPENING), scenario)

    def test_gapped_unknown_and_inconsistent_history_refuse(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.cli()
        txn = self.home / HISTORY / ("%020d" % 1)
        os.rename(txn, self.home / HISTORY / ("%020d" % 2))
        self.cli(refuse=True)
        os.rename(self.home / HISTORY / ("%020d" % 2), txn)
        (txn / "done").write_bytes(b"tampered\n")
        os.chmod(txn / "done", 0o600)
        self.cli(refuse=True)
        (self.home / HISTORY / "junk").mkdir()
        self.cli(refuse=True)

    def test_windows_verifier_binding(self):
        self.assertNotIn("cannot verify private history on Windows yet", WRITER.read_text())
        if os.name == "nt":
            self.assertEqual(LIB["rule_private_windows"].__name__, "_windows_rule_private")
            self.assertTrue(callable(LIB["_win_admit_owner_only"]))
            self.assertTrue(callable(LIB["_win_create_owner_only"]))

    def test_second_write_failure_rolls_back(self):
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        codex = self.write(".codex/AGENTS.md", b"# Theirs\n")
        lib = load_writer()
        calls = []
        real = lib["rule_write_once"]

        def wrapped(*args):
            calls.append(args[0])
            if len(calls) == 2:
                raise OSError("injected second write failure (os error 5)")
            return real(*args)

        lib["rule_write_once"] = wrapped
        old_home = os.environ.get("HOME")
        old_userprofile = os.environ.get("USERPROFILE")
        stream = io.StringIO()
        try:
            os.environ["HOME"] = str(self.home)
            os.environ["USERPROFILE"] = str(self.home)
            with contextlib.redirect_stdout(stream):
                failed = lib["cmd_install_rules"](SimpleNamespace(dir=None))
        finally:
            if old_home is None:
                os.environ.pop("HOME", None)
            else:
                os.environ["HOME"] = old_home
            if old_userprofile is None:
                os.environ.pop("USERPROFILE", None)
            else:
                os.environ["USERPROFILE"] = old_userprofile
        self.assertTrue(failed, stream.getvalue())
        self.assertEqual(claude.read_bytes(), b"# Mine\n")
        self.assertEqual(codex.read_bytes(), b"# Theirs\n")
        txn = self.home / HISTORY / ("%020d" % 1)
        self.assertEqual((txn / "cancelled").read_bytes(), (txn / "backup.json").read_bytes())
        self.assertFalse((txn / "done").exists())
        out = self.cli()
        self.assertIn("updated", out)
        self.assertEqual(self.history_dirs(), ["%020d" % 1, "%020d" % 2])

    def test_personal_suffix_exception_from_adopted_history(self):
        lib = load_writer()
        claude = self.write(".claude/CLAUDE.md", b"placeholder\n")
        example = BEGIN + "\nExample body\n" + END + "\n"
        before = "note\n" + example
        after = LIB["rule_edit"]("", {SLOT: "Seed\n"}) + before
        claude.write_bytes(before.encode())
        history = lib["RuleHistory"](self.home)
        lib["rule_apply"](history, "adopt", [[str(claude), before, after]], lambda: None)
        out = self.cli()
        self.assertIn("updated", out)
        self.assertTrue(claude.read_bytes().decode().endswith(before))
        claude.write_bytes(claude.read_bytes() + b"edited note\n")
        self.cli(refuse=True)


def exact_tree(home):
    found = {}
    for path in sorted(home.rglob("*")):
        rel = str(path.relative_to(home))
        info = path.lstat()
        attrs = getattr(info, "st_file_attributes", 0)
        if attrs & 0x400:
            data = ("reparse",)
        elif path.is_symlink():
            data = ("link", os.readlink(path))
        elif stat.S_ISREG(info.st_mode):
            data = ("file", path.read_bytes())
        elif stat.S_ISDIR(info.st_mode):
            data = ("dir",)
        else:
            data = ("other",)
        found[rel] = (attrs, info.st_nlink, data)
    return found


class TestRulePlaces(CliCase):
    def every_place(self):
        spec = json.loads(PLACES_PATH.read_bytes())
        for rel in spec["places"] + spec["not_places"]:
            self.write(rel, b"# Mine\n")
        return spec

    def journal_names(self):
        rows = json.loads((self.home / HISTORY / ("%020d" % 1) / "backup.json").read_bytes())[2]
        return {row[0] for row in rows}

    def run_writer(self):
        proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"], env=self.env,
                              capture_output=True, timeout=60)
        self.assertNotIn("Traceback", proc.stderr.decode())
        return proc.returncode, proc.stdout.decode()

    def linked_case(self):
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder).resolve()
            path = home / ".codex/AGENTS.md"
            path.parent.mkdir(parents=True)
            path.write_bytes(b"# Mine\n")
            (home / ".codex/AGENTS.override.md").symlink_to(path)
            proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env={**self.env, "HOME": str(home), "USERPROFILE": str(home)},
                                  capture_output=True, timeout=60)
            self.assertEqual(proc.returncode, 0, proc.stdout.decode() + proc.stderr.decode())
            self.assertEqual(path.read_bytes().decode().count(OPENING), 1)
            return proc.stdout.decode()

    def test_the_fixture_is_cut_from_the_kit(self):
        raw = PLACES_PATH.read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), PLACES_SHA)
        spec = json.loads(raw)
        self.assertEqual(spec["from"], "puppet-master/2026-12-30-shared-rules/rule_files.py")
        self.assertEqual(spec["from_sha256"], KIT_SHA)
        self.assertEqual(len(spec["places"]), len(set(spec["places"])))
        self.assertFalse(set(spec["places"]) & set(spec["not_places"]))

    def test_one_case_per_kind_of_place_is_filled(self):
        cases = {
            "the file Codex reads first": [".codex/AGENTS.override.md"],
            "the Gemini CLI's second place": [".gemini/config/GEMINI.md"],
            "a T3 account folder": [".claude-t3-other/CLAUDE.md", ".codex-t3-other/AGENTS.override.md",
                                    ".codex-t3-other/AGENTS.md", ".gemini-t3-other/GEMINI.md"],
            "a folder below a T3 account folder": [".claude-t3/work/CLAUDE.md", ".claude-t3/work/deep/CLAUDE.md",
                                                   ".codex-t3/work/deep/AGENTS.md", ".gemini-t3/work/GEMINI.md"],
            "the three Antigravity places": [
                ".t3/userdata/providers/antigravity/one/config/GEMINI.md",
                ".t3/userdata/providers/antigravity/one/config/.gemini/GEMINI.md",
                ".t3/userdata/providers/antigravity/one/config/.gemini/config/GEMINI.md"],
        }
        for kind, places in cases.items():
            with tempfile.TemporaryDirectory() as folder:
                home = Path(folder).resolve()
                for rel in places:
                    path = home / rel
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(b"# Mine\n")
                proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                      env={**self.env, "HOME": str(home), "USERPROFILE": str(home)},
                                      capture_output=True, timeout=60)
                out = proc.stdout.decode()
                self.assertEqual(proc.returncode, 0, kind + out + proc.stderr.decode())
                for rel in places:
                    self.assertTrue((home / rel).read_bytes().decode().startswith(OPENING), (kind, rel, out))
                if kind == "the file Codex reads first":
                    self.assertIn("linked", self.linked_case())

    def test_the_writer_finds_every_place_in_the_fixture(self):
        spec = self.every_place()
        self.cli()
        for rel in spec["places"]:
            self.assertTrue((self.home / rel).read_bytes().decode().startswith(OPENING), rel)
        for rel in spec["not_places"]:
            self.assertEqual((self.home / rel).read_bytes(), b"# Mine\n", rel)
        self.assertEqual(self.journal_names(), {str(self.home / rel) for rel in spec["places"]})
        found = [path.relative_to(self.home).as_posix() for _, path, _, _ in LIB["rules_targets"](self.home)[0]]
        self.assertEqual(sorted(found), sorted(spec["places"]))

    def test_a_folder_without_the_file_gets_no_file(self):
        for rel in (".claude-t3/work", ".codex-t3/work", ".gemini-t3/work", ".codex",
                    ".t3/userdata/providers/antigravity/one/config/.gemini/config", ".gemini/config"):
            (self.home / rel).mkdir(parents=True)
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.cli()
        for rel in (".claude-t3/work/CLAUDE.md", ".codex-t3/work/AGENTS.override.md",
                    ".codex-t3/work/AGENTS.md", ".gemini-t3/work/GEMINI.md", ".codex/AGENTS.override.md",
                    ".gemini/config/GEMINI.md", ".t3/userdata/providers/antigravity/one/config/GEMINI.md",
                    ".t3/userdata/providers/antigravity/one/config/.gemini/GEMINI.md",
                    ".t3/userdata/providers/antigravity/one/config/.gemini/config/GEMINI.md"):
            self.assertFalse((self.home / rel).exists(), rel)

    def test_a_link_to_a_file_already_listed_is_written_once(self):
        codex = self.write(".codex/AGENTS.md", b"# Mine\n")
        (self.home / ".codex/AGENTS.override.md").symlink_to(codex)
        self.cli()
        self.assertEqual(codex.read_bytes().decode().count(OPENING), 1)
        self.assertEqual(self.journal_names(), {str(codex)})
        self.assertTrue((self.home / ".codex/AGENTS.override.md").is_symlink())

    def test_a_file_named_in_skip_files_stays_untouched(self):
        config = self.home / ("AppData/Roaming" if os.name == "nt" else ".config") / "t3-superpowers"
        config.mkdir(parents=True)
        kept = self.home / ".t3/userdata/providers/antigravity/one/config/GEMINI.md"
        claude = self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.write(".t3/userdata/providers/antigravity/one/config/GEMINI.md", b"# Keep\n")
        (config / "machine.json").write_text(
            json.dumps({"skip_files": ["~/.t3/userdata/providers/antigravity/one/config/GEMINI.md",
                                       str(claude)]}), encoding="utf-8")
        out = self.cli()
        self.assertEqual(kept.read_bytes(), b"# Keep\n")
        self.assertIn("skip      %s (listed in skip_files)" % claude, out)

    def test_a_second_run_changes_nothing(self):
        self.every_place()
        self.cli()
        snapshot = tree(self.home)
        out = self.cli()
        self.assertIn("unchanged", out)
        self.assertNotIn("updated", out)
        self.assertEqual(tree(self.home), snapshot)

    def test_an_old_section_in_a_new_place_is_never_overwritten(self):
        places = (".codex/AGENTS.override.md", ".gemini/config/GEMINI.md", ".claude-t3-other/CLAUDE.md",
                  ".codex-t3/work/AGENTS.md", ".gemini-t3/work/deep/GEMINI.md",
                  ".t3/userdata/providers/antigravity/one/config/GEMINI.md")
        for rel in places:
            self.write(rel, b"# Theirs\n" + legacy())
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.run_writer()
        for rel in places:
            self.assertEqual((self.home / rel).read_bytes(), b"# Theirs\n" + legacy(), rel)

    def test_a_migrated_home_routes_every_place(self):
        spec = self.every_place()
        self.write(".agent-guides/receipt.json", b"{}\n")
        out = self.cli()
        for rel in spec["places"]:
            self.assertEqual((self.home / rel).read_bytes(), b"# Mine\n", rel)
            self.assertIn("%-9s %s" % ("routed", self.home / rel), out)
        self.assertFalse((self.home / HISTORY).exists())

    def test_a_link_that_leads_nowhere_is_a_line_not_an_error(self):
        loop = self.home / ".claude-t3-other/CLAUDE.md"
        loop.parent.mkdir(parents=True)
        loop.symlink_to(loop)
        folder_loop = self.home / ".codex-t3-other"
        folder_loop.symlink_to(folder_loop)
        dead = self.home / ".codex-t3/AGENTS.override.md"
        dead.parent.mkdir()
        dead.symlink_to(self.home / "nowhere")
        other = self.write(".gemini-t3-other/GEMINI.md", b"# Mine\n")
        out = self.cli()
        for path in (loop, folder_loop, dead):
            self.assertIn("%-9s %s (a link that leads nowhere)" % ("skip", path), out)
        self.assertTrue(other.read_bytes().decode().startswith(OPENING))

    def assert_a_line_and_the_others_written(self, out, line):
        self.assertIn(line, out)
        self.assertTrue((self.home / ".claude/CLAUDE.md").read_bytes().decode().startswith(OPENING), out)
        self.assertTrue((self.home / ".gemini-t3-other/GEMINI.md").read_bytes().decode().startswith(OPENING), out)

    @contextlib.contextmanager
    def a_home_of_its_own(self):
        kept_home, kept_env = self.home, self.env
        with tempfile.TemporaryDirectory() as folder:
            self.home = Path(folder).resolve()
            self.env = {**kept_env, "HOME": str(self.home), "USERPROFILE": str(self.home)}
            try:
                yield
            finally:
                self.home, self.env = kept_home, kept_env

    def others(self):
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        self.write(".gemini-t3-other/GEMINI.md", b"# Mine\n")

    def skip_line(self, path, reason):
        return "%-9s %s (%s" % ("skip", path, reason)

    @unittest.skipUnless(os.name == "posix" and os.geteuid() != 0, "an unreadable folder is a POSIX permission check")
    def test_an_unreadable_folder_is_a_line_not_an_error(self):
        cases = {
            ".gemini-t3/work/deep/GEMINI.md": ".gemini-t3/work",
            ".codex-t3/work/deep/AGENTS.md": ".codex-t3/work/deep",
            ".codex-t3/AGENTS.override.md": ".codex-t3",
            ".t3/userdata/providers/antigravity/one/config/GEMINI.md": ".t3/userdata/providers/antigravity/one/config",
            ".t3/userdata/providers/antigravity/two/config/GEMINI.md": ".t3/userdata",
            ".gemini/config/GEMINI.md": ".gemini/config",
        }
        for rel, closed in cases.items():
            for mode in (0, 0o400):
                with self.subTest(closed=closed, mode=oct(mode)), self.a_home_of_its_own():
                    self.others()
                    kept = self.write(rel, b"# Keep\n")
                    folder = self.home / closed
                    os.chmod(folder, mode)
                    try:
                        out = self.cli()
                    finally:
                        os.chmod(folder, 0o700)
                    self.assert_a_line_and_the_others_written(out, self.skip_line(folder, "cannot be read:"))
                    self.assertEqual(out.count("cannot be read:"), 1, out)
                    self.assertEqual(kept.read_bytes(), b"# Keep\n")

    @unittest.skipUnless(os.name == "posix" and os.geteuid() != 0, "a closed folder is a POSIX permission check")
    def test_a_link_into_a_closed_folder_is_a_line(self):
        for link, rel in ((".codex-t3/one", "AGENTS.md"), (".claude-t3-x", "CLAUDE.md"),
                          (".codex-t3/one/AGENTS.md", "")):
            for mode, reason in ((0, "cannot be read:"), (0o700, "")):
                with self.subTest(link=link, mode=oct(mode)), self.a_home_of_its_own():
                    self.others()
                    theirs = self.write("closed/profile/" + (rel or "AGENTS.md"), b"# Theirs\n")
                    path = self.home / link
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.symlink_to(theirs.parent if rel else theirs)
                    os.chmod(self.home / "closed", mode)
                    try:
                        out = self.cli()
                    finally:
                        os.chmod(self.home / "closed", 0o700)
                    place = path if reason or not rel else path / rel
                    self.assert_a_line_and_the_others_written(out, self.skip_line(place, reason or "%s is a link;" % place))
                    self.assertEqual(out.count("cannot be read:"), 1 if reason else 0, out)
                    self.assertEqual(theirs.read_bytes(), b"# Theirs\n")

    def test_a_found_place_aac_cannot_write_stops_no_other_place(self):
        def linked_folder(home):
            theirs = self.write("elsewhere/skills/AGENTS.md", b"# Theirs\n")
            (home / ".codex-t3/one").mkdir(parents=True)
            (home / ".codex-t3/one/skills").symlink_to(theirs.parent, target_is_directory=True)
            return theirs, home / ".codex-t3/one/skills/AGENTS.md", "%s is a link;"

        def folder_that_leads_up(home):
            theirs = self.write("project/CLAUDE.md", b"# Theirs\n")
            (home / ".claude-t3").mkdir()
            (home / ".claude-t3/up").symlink_to(home, target_is_directory=True)
            return theirs, home / ".claude-t3/up/project/CLAUDE.md", "%s is a link;"

        def second_name(home):
            theirs = self.write("elsewhere/AGENTS.md", b"# Theirs\n")
            (home / ".codex-t3/one").mkdir(parents=True)
            os.link(theirs, home / ".codex-t3/one/AGENTS.md")
            return theirs, home / ".codex-t3/one/AGENTS.md", "%s has an unaccounted hard link;"

        def no_text(home):
            theirs = self.write(".codex-t3/one/AGENTS.md", b"\xff\xfe# Theirs\n")
            return theirs, theirs, ""

        def unreadable_file(home):
            theirs = self.write(".codex-t3/one/AGENTS.md", b"# Theirs\n")
            os.chmod(theirs, 0)
            return theirs, theirs, ""

        def read_only_file(home):
            theirs = self.write(".codex-t3/one/AGENTS.md", b"# Theirs\n")
            os.chmod(theirs, 0o444)
            return theirs, theirs, "Profile is not writable at %s)"

        def locked_file(home):
            theirs = self.write(".codex-t3/one/AGENTS.md", b"# Theirs\n")
            words = ["chflags", "uchg", str(theirs)] if sys.platform == "darwin" else ["icacls", str(theirs), "/deny",
                                                                                      "*S-1-1-0:(WD)"]
            subprocess.run(words, check=True, capture_output=True)
            return theirs, theirs, "Profile is not writable at %s)"

        def folder_without_a_text_name(home):
            folder = os.fsencode(home / ".codex-t3") + b"/\xff"
            os.makedirs(folder)
            theirs = Path(os.fsdecode(folder)) / "AGENTS.md"
            theirs.write_bytes(b"# Theirs\n")
            return theirs, Path(str(theirs).replace("\udcff", "\\udcff")), "'utf-8' codec can't encode"

        cases = [linked_folder, folder_that_leads_up, second_name, no_text, read_only_file]
        if os.name == "posix" and os.geteuid() != 0:
            cases.append(unreadable_file)
        cases.append(folder_without_a_text_name if sys.platform == "linux" else locked_file)
        for case in cases:
            with self.subTest(case=case.__name__), self.a_home_of_its_own():
                self.others()
                theirs, place, reason = case(self.home)
                kept = theirs.lstat()
                out = self.cli()
                if case is locked_file:
                    subprocess.run(["chflags", "nouchg", str(theirs)] if sys.platform == "darwin" else
                                   ["icacls", str(theirs), "/reset"], check=True, capture_output=True)
                if "%s" in reason:
                    reason %= place
                self.assert_a_line_and_the_others_written(out, self.skip_line(place, reason))
                seen = theirs.lstat()
                self.assertEqual((seen.st_ino, seen.st_size, seen.st_mtime_ns),
                                 (kept.st_ino, kept.st_size, kept.st_mtime_ns))

    def test_a_linked_folder_without_a_rule_file_is_no_line(self):
        self.others()
        (self.home / "elsewhere/skills").mkdir(parents=True)
        (self.home / ".codex-t3/one").mkdir(parents=True)
        (self.home / ".codex-t3/one/skills").symlink_to(self.home / "elsewhere/skills", target_is_directory=True)
        (self.home / ".codex-t3/one/gone").symlink_to(self.home / "nowhere")
        (self.home / ".codex-t3/one/again").symlink_to(self.home / ".codex-t3/one", target_is_directory=True)
        out = self.cli()
        self.assert_a_line_and_the_others_written(out, "updated")
        self.assertNotIn(".codex-t3/one/", out)

    def test_a_found_place_that_is_current_needs_no_right_to_write(self):
        self.others()
        found = self.write(".codex-t3/one/AGENTS.md", b"# Theirs\n")
        self.cli()
        kept = found.read_bytes()
        self.assertTrue(kept.decode().startswith(OPENING))
        os.chmod(found, 0o444)
        try:
            out = self.cli()
        finally:
            os.chmod(found, 0o600)
        self.assertIn("unchanged %s\n" % found, out)
        self.assertNotIn("skip      %s" % found, out)
        self.assertEqual(found.read_bytes(), kept)

    def test_a_place_aac_names_that_is_read_only_still_stops_everything(self):
        mine = self.write(".claude/CLAUDE.md", b"# Mine\n")
        named = self.write(".codex/AGENTS.md", b"# Theirs\n")
        os.chmod(named, 0o444)
        try:
            out = self.cli(refuse=True)
        finally:
            os.chmod(named, 0o600)
        self.assertIn("error     %s (Profile is not writable at %s)" % (named, named), out)
        self.assertEqual((mine.read_bytes(), named.read_bytes()), (b"# Mine\n", b"# Theirs\n"))

    def test_a_place_that_is_named_and_found_is_one_line(self):
        self.others()
        named = self.write(".codex-t3/AGENTS.override.md", b"# Mine\n")
        out = self.cli()
        self.assertEqual([line for line in out.splitlines() if "AGENTS.override.md" in line], ["updated   %s" % named])

    def test_a_place_aac_names_that_is_a_link_still_stops_everything(self):
        theirs = self.write("elsewhere/AGENTS.md", b"# Theirs\n")
        mine = self.write(".claude/CLAUDE.md", b"# Mine\n")
        (self.home / ".codex").mkdir()
        (self.home / ".codex/AGENTS.md").symlink_to(theirs)
        out = self.cli(refuse=True)
        self.assertIn("error     %s (" % (self.home / ".codex/AGENTS.md"), out)
        self.assertEqual((mine.read_bytes(), theirs.read_bytes()), (b"# Mine\n", b"# Theirs\n"))

    def test_a_place_aac_names_that_links_to_itself_is_an_error_line(self):
        mine = self.write(".claude/CLAUDE.md", b"# Mine\n")
        (self.home / ".codex").mkdir()
        loop = self.home / ".codex/AGENTS.md"
        loop.symlink_to(loop)
        out = self.cli(refuse=True)
        self.assertIn("error     %s (" % loop, out)
        self.assertEqual(mine.read_bytes(), b"# Mine\n")

    def test_an_old_section_in_each_new_place_is_named(self):
        places = (".codex/AGENTS.override.md", ".gemini/config/GEMINI.md", ".codex-t3/work/AGENTS.override.md",
                  ".t3/userdata/providers/antigravity/one/config/GEMINI.md")
        for rel in places:
            self.write(rel, b"# Theirs\n" + legacy())
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        out = self.cli(refuse=True)
        for rel in places:
            self.assertIn("error     %s" % (self.home / rel), out)


class TestWindows(CliCase):
    def install_history(self):
        self.write(".claude/CLAUDE.md", b"# Mine\r\n")
        out = self.cli()
        self.assertIn("updated", out)
        backup = self.home / HISTORY / "00000000000000000001" / "backup.json"
        self.assertTrue(backup.is_file())
        return backup

    def icacls(self, *args, require=True):
        proc = subprocess.run(["icacls", *(str(arg) for arg in args)], capture_output=True, timeout=30)
        if require:
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        return proc

    def refuse_unchanged(self):
        before = exact_tree(self.home)
        proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"], env=self.env,
                              capture_output=True, timeout=60)
        out = proc.stdout.decode()
        err = proc.stderr.decode()
        self.assertNotIn("Traceback", err)
        self.assertEqual(proc.returncode, 1, out + err)
        self.assertEqual(exact_tree(self.home), before, out + err)
        return out

    def native_usage(self):
        native_value = os.environ.get("AAC_NATIVE_USAGE")
        self.assertTrue(native_value, "AAC_NATIVE_USAGE is required on Windows")
        native = Path(native_value)
        self.assertTrue(native.is_file())
        return native

    def test_windows_acceptance_owner_only_and_native_journal_parity(self):
        if os.name != "nt":
            return
        native = self.native_usage()
        home = self.home / "parity"

        def setup():
            shutil.rmtree(home, ignore_errors=True)
            (home / ".claude").mkdir(parents=True)
            (home / ".codex").mkdir(parents=True)
            (home / ".claude" / "CLAUDE.md").write_bytes(b"# Mine\r\n- keep\r\n")
            (home / ".codex" / "AGENTS.md").write_bytes(b"# Theirs\r\n")

        def run(cmd):
            env = {"USERPROFILE": str(home), "HOME": str(home), "PATH": os.environ.get("PATH", os.defpath)}
            return subprocess.run(cmd, env=env, capture_output=True, timeout=60)

        def collect(proc):
            txn = home / HISTORY / "00000000000000000001"
            return {"rc": proc.returncode, "stdout": proc.stdout, "stderr": proc.stderr,
                    "backup": (txn / "backup.json").read_bytes() if (txn / "backup.json").exists() else None,
                    "done": (txn / "done").read_bytes() if (txn / "done").exists() else None,
                    "claude": (home / ".claude" / "CLAUDE.md").read_bytes(),
                    "codex": (home / ".codex" / "AGENTS.md").read_bytes(),
                    "tree": exact_tree(home)}

        setup()
        python_result = collect(run([sys.executable, "-IB", str(WRITER), "install-rules"]))
        setup()
        native_result = collect(run([str(native), "install-rules"]))
        self.assertEqual(python_result["rc"], 0, python_result["stderr"])
        self.assertEqual(native_result["rc"], 0, native_result["stderr"])
        self.assertEqual(python_result["stdout"], native_result["stdout"])
        self.assertEqual(python_result["stderr"], native_result["stderr"])
        for key in ("backup", "done", "claude", "codex", "tree"):
            self.assertEqual(python_result[key], native_result[key], key)
        self.assertEqual(python_result["backup"], python_result["done"])
        backup = home / HISTORY / "00000000000000000001" / "backup.json"
        self.assertTrue(LIB["rule_private"](backup, False)[1])

    def test_windows_new_history_and_rule_file_owned_by_user(self):
        if os.name != "nt":
            return
        home = self.home / "owned"
        shutil.rmtree(home, ignore_errors=True)
        (home / ".claude").mkdir(parents=True)
        env = {"USERPROFILE": str(home), "HOME": str(home), "PATH": os.environ.get("PATH", os.defpath)}
        proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"], env=env,
                              capture_output=True, timeout=60)
        out = proc.stdout.decode()
        err = proc.stderr.decode()
        self.assertEqual(proc.returncode, 0, out + err)
        import ctypes
        user, user_data = LIB["_win_current_user_sid"]()
        adv = LIB["_win_advapi32"]
        k32 = LIB["_win_kernel32"]
        for rel in (HISTORY, HISTORY + "/00000000000000000001", ".claude/CLAUDE.md"):
            path = home / rel
            handle = k32.CreateFileW(str(path), 0x00020080, 7, None, 3, 0x02200000, None)
            self.assertNotIn(handle, (None, LIB["_WIN_INVALID_HANDLE_VALUE"]))
            owner = ctypes.c_void_p()
            descriptor = ctypes.c_void_p()
            try:
                status = adv.GetSecurityInfo(ctypes.c_void_p(handle), LIB["_WIN_SE_FILE_OBJECT"],
                                             LIB["_WIN_OWNER_SECURITY_INFORMATION"],
                                             ctypes.byref(owner), None, None, None,
                                             ctypes.byref(descriptor))
                self.assertEqual(status, 0)
                self.assertTrue(adv.EqualSid(owner, ctypes.c_void_p(user)), rel)
            finally:
                if descriptor.value:
                    k32.LocalFree(descriptor)
                k32.CloseHandle(handle)

    def test_machines_prints_the_documents_own_problems_in_the_words_of_the_markdown(self):
        folder = self.home / "machines-problems"
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        problem = "Entry 2 of the fleet file has no usable name; it is not listed."
        stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")
        (folder / "machines.json").write_text(json.dumps({
            "version": 1,
            "generatedAt": stamp,
            "readEverySeconds": 60,
            "staleAfterSeconds": 300,
            "problems": [problem],
            "machines": [{"id": "home", "label": "Home", "readAt": None, "stale": True,
                          "cpu": {"cores": 8}, "problems": []}],
        }), encoding="utf-8")
        before = exact_tree(folder)
        stream = io.StringIO()
        with contextlib.redirect_stdout(stream):
            LIB["cmd_machines"](SimpleNamespace(dir=str(folder), json=False, machine=None))
        out = stream.getvalue()
        self.assertIn("WARNING: " + problem, out)
        self.assertEqual(exact_tree(folder), before, "aac-usage machines wrote nothing")

    def test_duplicate_receipt_search_uses_newest_active(self):
        history = SimpleNamespace(active=[("same", [["/a", "old", "older"]]),
                                          ("same", [["/a", "old", "newest"]])])
        first = LIB["RuleHistory"].undo_rows(history, "same")
        self.assertEqual(first, [["/a", "newest", "old"]])
        history.active.pop()
        second = LIB["RuleHistory"].undo_rows(history, "same")
        self.assertEqual(second, [["/a", "older", "old"]])

    def test_windows_loose_home_directory_refuses_both_writers_without_writes(self):
        if os.name != "nt":
            return
        native = self.native_usage()
        for label, cmd in (("python", [sys.executable, "-IB", str(WRITER), "install-rules"]),
                           ("native", [str(native), "install-rules"])):
            home = self.home / ("loose-" + label)
            shutil.rmtree(home, ignore_errors=True)
            (home / ".claude").mkdir(parents=True)
            (home / ".claude" / "CLAUDE.md").write_bytes(b"# Mine\r\n")
            (home / HISTORY).mkdir()
            self.icacls(home / HISTORY, "/grant", "*S-1-5-32-545:(OI)(CI)(M)")
            before = exact_tree(home)
            env = {"USERPROFILE": str(home), "HOME": str(home), "PATH": os.environ.get("PATH", os.defpath)}
            proc = subprocess.run(cmd, env=env, capture_output=True, timeout=60)
            out = proc.stdout.decode()
            err = proc.stderr.decode()
            self.assertNotIn("Traceback", err)
            self.assertEqual(proc.returncode, 1, label + ":" + out + err)
            self.assertIn("History must be private to its owner", out + err)
            self.assertEqual(exact_tree(home), before, label + ":" + out + err)

    def test_windows_legacy_refusal_output_matches_native(self):
        if os.name != "nt":
            return
        native = self.native_usage()
        home = self.home / "error"

        def setup():
            shutil.rmtree(home, ignore_errors=True)
            (home / ".claude").mkdir(parents=True)
            (home / ".claude" / "CLAUDE.md").write_bytes(b"# Mine\r\n" + legacy())

        def run(cmd):
            env = {"USERPROFILE": str(home), "HOME": str(home), "PATH": os.environ.get("PATH", os.defpath)}
            return subprocess.run(cmd, env=env, capture_output=True, timeout=60)

        setup()
        python_result = run([sys.executable, "-IB", str(WRITER), "install-rules"])
        python_file = (home / ".claude" / "CLAUDE.md").read_bytes()
        setup()
        native_result = run([str(native), "install-rules"])
        native_file = (home / ".claude" / "CLAUDE.md").read_bytes()
        self.assertEqual(python_result.returncode, 1)
        self.assertEqual(native_result.returncode, 1)
        self.assertEqual(python_result.stdout, native_result.stdout)
        self.assertEqual(python_result.stderr, native_result.stderr)
        self.assertEqual(python_file, native_file)
        self.assertFalse((home / HISTORY).exists())

    def test_windows_extra_everyone_ace_refuses_without_changes(self):
        if os.name != "nt":
            return
        backup = self.install_history()
        self.icacls(backup, "/grant", "*S-1-1-0:R")
        out = self.refuse_unchanged()
        self.assertIn("History must be private to its owner", out)

    def test_windows_inherited_equivalent_acl_is_accepted(self):
        if os.name != "nt":
            return
        import ctypes
        from ctypes import wintypes
        backup = self.install_history()
        txn = backup.parent
        backup_data = backup.read_bytes()
        done_data = (txn / "done").read_bytes()
        original = self.home / "txn-original"
        os.rename(txn, original)
        attributes, keepalive = LIB["_win_owner_only_security_attributes"](True)
        create_dir = LIB["_win_kernel32"].CreateDirectoryW
        create_dir.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(LIB["_WIN_SECURITY_ATTRIBUTES"])]
        create_dir.restype = wintypes.BOOL
        self.assertTrue(create_dir(str(txn), ctypes.byref(attributes)))
        for name, data in (("backup.json", backup_data), ("done", done_data)):
            path = txn / name
            fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_BINARY, 0o600)
            try:
                self.assertEqual(os.write(fd, data), len(data))
            finally:
                os.close(fd)
        user, user_data = LIB["_win_current_user_sid"]()
        set_named = LIB["_win_advapi32"].SetNamedSecurityInfoW
        set_named.argtypes = [wintypes.LPCWSTR, ctypes.c_int, wintypes.DWORD, ctypes.c_void_p,
                              ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
        set_named.restype = wintypes.DWORD
        for name in ("backup.json", "done"):
            status = set_named(str(txn / name), LIB["_WIN_SE_FILE_OBJECT"], LIB["_WIN_OWNER_SECURITY_INFORMATION"],
                               ctypes.c_void_p(user), None, None, None)
            self.assertEqual(status, 0)

        def inherited_user_ace(path):
            fd = os.open(path, os.O_RDONLY | os.O_BINARY)
            try:
                owner = ctypes.c_void_p()
                dacl = ctypes.c_void_p()
                descriptor = ctypes.c_void_p()
                status = LIB["_win_advapi32"].GetSecurityInfo(
                    ctypes.c_void_p(__import__("msvcrt").get_osfhandle(fd)), LIB["_WIN_SE_FILE_OBJECT"],
                    LIB["_WIN_OWNER_SECURITY_INFORMATION"] | LIB["_WIN_DACL_SECURITY_INFORMATION"],
                    ctypes.byref(owner), None, ctypes.byref(dacl), None, ctypes.byref(descriptor))
                self.assertEqual(status, 0)
                try:
                    count = ctypes.c_ushort.from_address(dacl.value + 4).value
                    for index in range(count):
                        entry = ctypes.c_void_p()
                        self.assertTrue(LIB["_win_advapi32"].GetAce(dacl, index, ctypes.byref(entry)))
                        kind = ctypes.c_ubyte.from_address(entry.value).value
                        flags = ctypes.c_ubyte.from_address(entry.value + 1).value
                        grantee = ctypes.c_void_p(entry.value + 8)
                        if (kind == LIB["_WIN_ACCESS_ALLOWED_ACE_TYPE"] and flags & 0x10
                                and LIB["_win_advapi32"].EqualSid(grantee, ctypes.c_void_p(user))):
                            return True
                finally:
                    LIB["_win_kernel32"].LocalFree(descriptor)
            finally:
                os.close(fd)
            return False

        self.assertTrue(inherited_user_ace(txn / "backup.json"))
        self.assertTrue(inherited_user_ace(txn / "done"))
        shutil.rmtree(original)
        out = self.cli()
        self.assertIn("unchanged", out)
        self.assertNotIn("Receipt ", out)
        self.assertEqual((txn / "backup.json").read_bytes(), backup_data)
        self.assertEqual((txn / "done").read_bytes(), done_data)

    def test_windows_inherited_non_equivalent_acl_refuses_without_changes(self):
        if os.name != "nt":
            return
        backup = self.install_history()
        self.icacls(backup.parent, "/grant", "*S-1-1-0:(OI)(CI)(R)")
        self.icacls(backup, "/inheritance:e")
        out = self.refuse_unchanged()
        self.assertIn("History must be private to its owner", out)

    def test_windows_wrong_owner_refuses_without_changes_when_constructible(self):
        if os.name != "nt":
            return
        backup = self.install_history()
        constructed = False
        for sid in ("*S-1-5-32-544", "*S-1-5-18"):
            if self.icacls(backup, "/setowner", sid, require=False).returncode == 0:
                constructed = True
                break
        if constructed:
            out = self.refuse_unchanged()
            self.assertIn("History must be private to its owner", out)
            return
        import ctypes
        user, user_data = LIB["_win_current_user_sid"]()
        _, keepalive = LIB["_win_owner_only_security_attributes"]()
        acl_pointer = ctypes.cast(keepalive[1], ctypes.c_void_p).value
        everyone = ctypes.create_string_buffer(b"\x01\x01\x00\x00\x00\x00\x00\x01\x00\x00\x00\x00")
        foreign = ctypes.cast(everyone, ctypes.c_void_p).value
        self.assertTrue(LIB["_win_admit_descriptor"](user, user, acl_pointer))
        self.assertFalse(LIB["_win_admit_descriptor"](user, foreign, acl_pointer))

    def test_windows_hardlinked_history_item_refuses_without_changes(self):
        if os.name != "nt":
            return
        backup = self.install_history()
        os.link(backup, self.home / "backup-alias")
        out = self.refuse_unchanged()
        self.assertIn("Unverified history item", out)

    def test_windows_reparse_history_item_refuses_without_changes(self):
        if os.name != "nt":
            return
        backup = self.install_history()
        txn = backup.parent
        real = self.home / "txn-real"
        os.rename(txn, real)
        proc = subprocess.run(["cmd", "/c", "mklink", "/J", str(txn), str(real)], capture_output=True, timeout=30)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        out = self.refuse_unchanged()
        self.assertIn("Unverified history item", out)
        txn.rmdir()
        os.rename(real, txn)

    def test_windows_recovery_at_four_interruption_points(self):
        if os.name != "nt":
            return
        for completed in range(4):
            with tempfile.TemporaryDirectory() as folder:
                root = Path(folder).resolve()
                lib = load_writer()
                ordinary = root / "ordinary"
                one = root / "one"
                two = root / "two"
                new = root / "new" / "home"
                paths = [ordinary, one, two, new]
                ordinary.write_bytes(b"\xef\xbb\xbf---\r\nx: y\r\n...\r\n  text   \r\n")
                one.write_bytes(b"note\n\n")
                os.link(one, two)
                history = lib["RuleHistory"](root)
                rows = []
                for path in paths:
                    old = path.read_bytes().decode() if path.exists() else None
                    new_text = lib["rule_edit"](old or "", {"aac-usage rules": "copy"}, history.prior(path))
                    if old != new_text:
                        rows.append([str(path), old, new_text])
                payload = (json.dumps([lib["RULE_VERSION"], "install", rows], ensure_ascii=False,
                                      separators=(",", ":")) + "\n").encode()
                before = [path.read_bytes() if path.exists() else None for path in paths]
                groups = lib["rule_classify"](rows)
                with history.lock() as held:
                    child = history.root / "00000000000000000001"
                    lib["rule_directory"](child)
                    lib["rule_deposit"](history.root, child, "backup.json", payload, held)
                    for aliases, pin, data, _, after in groups[:completed]:
                        lib["rule_write_once"](aliases, pin, data, after)
                with self.assertRaises((OSError, ValueError, RuntimeError)):
                    lib["RuleHistory"](root)
                saved = lib["RuleHistory"](root, pending=True)
                with self.assertRaises((OSError, ValueError, RuntimeError)):
                    lib["rule_recover"](saved, "bad", lambda: None)
                lib["rule_recover"](saved, hashlib.sha256(payload).hexdigest(), lambda: None)
                after = [path.read_bytes() if path.exists() else None for path in paths]
                self.assertEqual(after, before)
                self.assertTrue(one.samefile(two))
                self.assertFalse(lib["RuleHistory"](root).active)


class TestSkipList(unittest.TestCase):
    def setUp(self):
        raw = SKIP_CASES_PATH.read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), SKIP_CASES_SHA)
        self.cases = json.loads(raw)
        self.lib = load_writer()

    def _subst(self, value, home, mail):
        if isinstance(value, str):
            return value.replace("{home}", str(home)).replace("{mail}", str(mail))
        if isinstance(value, list):
            return [self._subst(item, home, mail) for item in value]
        if isinstance(value, dict):
            return {key: self._subst(item, home, mail) for key, item in value.items()}
        return value

    def _disk_kind(self, folder):
        probe = folder / "CaseProbe"
        probe.write_text("x", encoding="utf-8")
        return "ignores case" if (folder / "caseprobe").exists() else "tells case apart"

    def test_skip_list_cases(self):
        keys = ("HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "T3SP_CONFIG_HOME", "TMPDIR")
        saved = {key: os.environ.get(key) for key in keys}
        try:
            for case in self.cases:
                with tempfile.TemporaryDirectory() as folder:
                    root = Path(folder).resolve()
                    if case.get("disk") and self._disk_kind(root) != case["disk"]:
                        continue
                    home, mail = root / "home", root / "mail"
                    home.mkdir()
                    mail.mkdir()
                    (home / "notes").mkdir()
                    for rel in (".claude/CLAUDE.md", ".gemini/GEMINI.md"):
                        path = home / rel
                        path.parent.mkdir(parents=True, exist_ok=True)
                        path.write_text("own\n", encoding="utf-8")
                    (home / ".omp/agent").mkdir(parents=True)
                    for step in case.get("make", []):
                        kind = step[0]
                        if kind == "link":
                            path = home / step[1]
                            path.parent.mkdir(parents=True, exist_ok=True)
                            os.symlink(home / step[2], path)
                        elif kind == "remove":
                            (home / step[1]).unlink()
                        elif kind == "linked folder":
                            os.symlink(home / step[2], home / step[1], target_is_directory=True)
                        elif kind == "second name":
                            link = home / step[1]
                            link.parent.mkdir(parents=True, exist_ok=True)
                            os.link(home / step[2], link)
                        else:
                            raise AssertionError(step)
                    for key in keys:
                        os.environ.pop(key, None)
                    os.environ["HOME"] = str(home)
                    os.environ["USERPROFILE"] = str(home)
                    os.environ["TMPDIR"] = str(root)
                    settings_in = case.get("settings_in")
                    if settings_in is None:
                        config = root / "config"
                        os.environ["T3SP_CONFIG_HOME"] = str(config)
                    elif settings_in == "the folder the system names":
                        if os.name == "nt":
                            base = root / "appdata"
                            os.environ["APPDATA"] = str(base)
                            config = base / "t3-superpowers"
                        else:
                            base = root / "xdg"
                            os.environ["XDG_CONFIG_HOME"] = str(base)
                            config = base / "t3-superpowers"
                    elif settings_in == "the home folder":
                        config = (home / "AppData/Roaming/t3-superpowers" if os.name == "nt"
                                  else home / ".config/t3-superpowers")
                    elif settings_in == "a linked folder":
                        target = root / "config-real"
                        target.mkdir(parents=True)
                        config = root / "config-link"
                        os.symlink(target, config, target_is_directory=True)
                        os.environ["T3SP_CONFIG_HOME"] = str(config)
                    elif settings_in == "a dead link":
                        config = root / "config-dead"
                        os.symlink(root / "missing", config, target_is_directory=True)
                        os.environ["T3SP_CONFIG_HOME"] = str(config)
                    else:
                        raise AssertionError(settings_in)
                    if settings_in != "a dead link":
                        config.mkdir(parents=True, exist_ok=True)
                        machine = config / "machine.json"
                        if "machine" in case:
                            machine.write_text(json.dumps(self._subst(case["machine"], home, mail)),
                                               encoding="utf-8")
                        elif "machine_text" in case:
                            machine.write_bytes(self._subst(case["machine_text"], home, mail).encode("utf-8"))
                        elif case.get("machine_is") == "a folder":
                            machine.mkdir()
                        elif case.get("machine_is") == "a dead link":
                            os.symlink(root / "missing", machine)
                    if "mail_settings" in case:
                        (mail / "settings.json").write_text(
                            json.dumps(self._subst(case["mail_settings"], home, mail)), encoding="utf-8")
                    elif "mail_settings_text" in case:
                        (mail / "settings.json").write_bytes(
                            self._subst(case["mail_settings_text"], home, mail).encode("utf-8"))
                    writers = [Path(item) for item in self._subst(case.get("writer_names", []), home, mail)]
                    refused = case.get("refused_naming")
                    if refused is not None:
                        with self.assertRaises(SystemExit, msg=case["case"]) as caught:
                            self.lib["rule_file_guard"](home, *writers)
                        self.assertIn(os.path.normpath(self._subst(refused, home, mail)),
                                      str(caught.exception), case["case"])
                        self.assertFalse((home / ".omp/agent/AGENTS.md").exists(), case["case"])
                        continue
                    may_write = self.lib["rule_file_guard"](home, *writers)
                    written = set(case["written"])
                    left = set(case["left_alone"])
                    for rel in (".claude/CLAUDE.md", ".gemini/GEMINI.md", ".omp/agent/AGENTS.md"):
                        allowed = may_write(home / rel)
                        if rel in written:
                            self.assertTrue(allowed, (case["case"], rel))
                        elif rel in left:
                            self.assertFalse(allowed, (case["case"], rel))
                        else:
                            self.fail((case["case"], rel))
        finally:
            for key, value in saved.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def test_cli_uses_inbox_beside_own_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            home = root / "home"
            (home / ".claude").mkdir(parents=True)
            claude = home / ".claude/CLAUDE.md"
            claude.write_bytes(b"# Mine\n")
            gemini = home / ".gemini/GEMINI.md"
            gemini.parent.mkdir()
            gemini.write_bytes(b"# Mine\n")
            snapshot = root / "aac-usage"
            snapshot.mkdir()
            shutil.copy2(WRITER, snapshot / "aac-usage")
            inbox = root / "Inbox"
            inbox.mkdir()
            (inbox / "settings.json").write_text(
                json.dumps({"skip_files": [str(claude)]}), encoding="utf-8")
            config = root / "config"
            config.mkdir()
            env = {"HOME": str(home), "USERPROFILE": str(home), "PATH": os.defpath,
                   "TMPDIR": str(root), "LC_ALL": "C.UTF-8", "T3SP_CONFIG_HOME": str(config)}
            proc = subprocess.run([sys.executable, "-IB", str(snapshot / "aac-usage"), "install-rules"],
                                  env=env, capture_output=True, timeout=60)
            out = proc.stdout.decode()
            self.assertEqual(proc.returncode, 0, out + proc.stderr.decode())
            self.assertIn("skip      %s (listed in skip_files)" % claude, out)
            self.assertEqual(claude.read_bytes(), b"# Mine\n")
            self.assertTrue(gemini.read_bytes().decode().startswith(OPENING))

    def test_cli_leaves_listed_file_and_reports_skip(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            home = root / "home"
            (home / ".claude").mkdir(parents=True)
            claude = home / ".claude/CLAUDE.md"
            claude.write_bytes(b"# Mine\n")
            gemini = home / ".gemini/GEMINI.md"
            gemini.parent.mkdir()
            gemini.write_bytes(b"# Mine\n")
            config = root / "config"
            config.mkdir()
            (config / "machine.json").write_text(
                json.dumps({"skip_files": [str(claude)]}), encoding="utf-8")
            env = {"HOME": str(home), "USERPROFILE": str(home), "PATH": os.defpath,
                   "TMPDIR": str(root), "LC_ALL": "C.UTF-8", "T3SP_CONFIG_HOME": str(config)}
            proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env=env, capture_output=True, timeout=60)
            out = proc.stdout.decode()
            self.assertEqual(proc.returncode, 0, out + proc.stderr.decode())
            self.assertIn("skip      %s (listed in skip_files)" % claude, out)
            self.assertEqual(claude.read_bytes(), b"# Mine\n")
            self.assertTrue(gemini.read_bytes().decode().startswith(OPENING))
            (config / "machine.json").write_text(json.dumps({"skip_files": [".claude/CLAUDE.md"]}),
                                                 encoding="utf-8")
            before = tree(home)
            proc = subprocess.run([sys.executable, "-IB", str(WRITER), "install-rules"],
                                  env=env, capture_output=True, timeout=60)
            out, err = proc.stdout.decode(), proc.stderr.decode()
            self.assertNotIn("Traceback", out + err)
            self.assertNotEqual(proc.returncode, 0, out + err)
            self.assertIn("machine.json can't be used, so nothing that depends on it was changed", out + err)
            self.assertEqual(tree(home), before)


class TestWriterDirectoryAcl(unittest.TestCase):
    @unittest.skipUnless(os.name == "nt", "Windows writer directory ACL")
    def test_shared_directory_acl_table(self):
        import ctypes
        from ctypes import wintypes
        table = json.loads((HERE / "writer-directory-acl-cases.json").read_text())
        holders = table["holders"]
        adv = LIB["_win_advapi32"]
        k32 = LIB["_win_kernel32"]
        adv.ConvertStringSidToSidW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(ctypes.c_void_p)]
        adv.ConvertStringSidToSidW.restype = wintypes.BOOL
        user, user_data = LIB["_win_current_user_sid"]()

        def sid_for(token):
            if token == "self":
                return user, None
            obj = ctypes.c_void_p()
            if not adv.ConvertStringSidToSidW(holders[token], ctypes.byref(obj)):
                raise AssertionError("ConvertStringSidToSidW %s" % holders[token])
            return obj.value, obj

        failures = []
        for group, expected in (("valid", True), ("refused", False)):
            for case in table[group]:
                kept = []
                owner, owner_obj = sid_for(case["owner"])
                if owner_obj is not None:
                    kept.append(owner_obj)
                try:
                    if not case["dacl"]:
                        admitted = LIB["_win_admit_directory_descriptor"](user, owner, None)
                    else:
                        entries = case["entries"]
                        size = (ctypes.sizeof(LIB["_WIN_ACL"])
                                + len(entries) * (ctypes.sizeof(LIB["_WIN_ACCESS_ALLOWED_ACE"]) + 68))
                        buf = ctypes.create_string_buffer(size)
                        acl_pointer = ctypes.cast(buf, ctypes.c_void_p)
                        if not adv.InitializeAcl(acl_pointer, size, LIB["_WIN_ACL_REVISION"]):
                            raise AssertionError("InitializeAcl")
                        for index, entry in enumerate(entries):
                            grantee, grantee_obj = sid_for(entry["grantee"])
                            if grantee_obj is not None:
                                kept.append(grantee_obj)
                            kind = entry["type"]
                            self.assertIn(kind, ("allow", "unknown"))
                            if not adv.AddAccessAllowedAceEx(
                                    acl_pointer, LIB["_WIN_ACL_REVISION"], entry["flags"], entry["mask"],
                                    ctypes.c_void_p(grantee)):
                                raise AssertionError("AddAccessAllowedAceEx")
                            if index == 0 and kind == "unknown":
                                ctypes.c_ubyte.from_address(
                                    ctypes.addressof(buf) + ctypes.sizeof(LIB["_WIN_ACL"])).value = 9
                        admitted = LIB["_win_admit_directory_descriptor"](
                            user, owner, ctypes.addressof(buf))
                    if bool(admitted) != expected:
                        failures.append("%s %s: %r" % (group, case["name"], admitted))
                finally:
                    for obj in kept:
                        k32.LocalFree(obj)
        self.assertFalse(failures, "\n".join(failures))


if __name__ == "__main__":
    unittest.main()
