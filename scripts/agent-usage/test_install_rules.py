import contextlib
import hashlib
import io
import json
import os
import stat
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
WRITER = HERE / "aac-usage"
PINNED = Path("/mnt/Cursor/PM-Experiments/worknode-integration/rules/revision/top26")
LAYOUT_PATH = Path(os.environ.get("AAC_LAYOUT_JSON", PINNED / "layout.json"))
CASES_PATH = Path(os.environ.get("AAC_LAYOUT_CASES", PINNED / "layout-cases.json"))
SHARED_SHA = "3c7d5cd87af33bc077ba64f921c0b5f289a9fa5d177d7f8013166f689918001e"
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
                                  env={**self.env, "HOME": str(home)}, capture_output=True, timeout=60)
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
                                      env={**self.env, "HOME": str(home)}, capture_output=True, timeout=60)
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
                                  env={**self.env, "HOME": str(home)}, capture_output=True, timeout=60)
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

    def test_windows_guard_refuses_to_store_history(self):
        self.write(".claude/CLAUDE.md", b"# Mine\n")
        lib = load_writer()
        fake_os = types.ModuleType("os")
        fake_os.__dict__.update(os.__dict__)
        fake_os.name = "nt"
        lib["os"] = fake_os
        old_home = os.environ.get("HOME")
        stream = io.StringIO()
        try:
            os.environ["HOME"] = str(self.home)
            with contextlib.redirect_stdout(stream):
                failed = lib["cmd_install_rules"](SimpleNamespace(dir=None))
        finally:
            if old_home is None:
                os.environ.pop("HOME", None)
            else:
                os.environ["HOME"] = old_home
        self.assertTrue(failed)
        self.assertIn("cannot verify private history", stream.getvalue())
        self.assertEqual((self.home / ".claude/CLAUDE.md").read_bytes(), b"# Mine\n")
        self.assertFalse((self.home / HISTORY).exists())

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
        stream = io.StringIO()
        try:
            os.environ["HOME"] = str(self.home)
            with contextlib.redirect_stdout(stream):
                failed = lib["cmd_install_rules"](SimpleNamespace(dir=None))
        finally:
            if old_home is None:
                os.environ.pop("HOME", None)
            else:
                os.environ["HOME"] = old_home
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


if __name__ == "__main__":
    unittest.main()
