import argparse
from contextlib import contextmanager
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

from grok_ownership_budget import call, create_grok, json_bytes, log_stats, request, settle_fixture, turn, warm


@contextmanager
def changed_usage(path, contents):
    previous, meta = path.read_bytes(), path.stat()
    try:
        path.write_bytes(contents)
        yield
    finally:
        path.write_bytes(previous)
        os.utime(path, ns=(meta.st_atime_ns, meta.st_mtime_ns))


@contextmanager
def denied_folder(path):
    mode = path.stat().st_mode & 0o7777
    try:
        path.chmod(0o600)
        try:
            (path / "usage.json").stat()
        except PermissionError:
            yield
        else:
            raise AssertionError("the benchmark runner can search the denied fixture folder")
    finally:
        path.chmod(mode)


def feedback(args, answer):
    reading = answer["kinds"]["grok"]
    assert reading["state"] == "ok", "fixture Grok scanner did not finish"
    prints = dict(args["fingerprints"]["grok"])
    for file in reading.get("replacedFiles", []):
        prints.pop(file, None)
    prints.update(reading["fingerprints"])
    return {**args, "fingerprints": {"grok": prints}}


def timed(home, label, mode, binaries, requests, pairs, rss, tracer, compared, limit, warm_rss, usage_opens):
    rows = log_stats(home, binaries, requests, mode, pairs, rss, tracer, [])
    after, baseline = rows["candidate"], rows[compared]
    speed = after["median_ms"] <= baseline["median_ms"] * limit
    memory = not warm_rss or after["peak_kib"] <= rows["r78"]["peak_kib"] + 4096
    print(json.dumps({"case": label, "mode": mode, "pairs": pairs, "speed": speed,
                      "memory": memory, "comparison": compared, "results": rows}), flush=True)
    if usage_opens is not None:
        assert after["opens"]["usage"] == usage_opens, "a settled usage file reopened outside the unverified units"
    return speed and memory


def check_size(workspace, count, binaries, start, pairs, rss, tracer):
    home = workspace / f"edge-{count}"
    orphans = 20
    active, appended = create_grok(home, count, orphans, start)
    sessions = active.parent.parent
    label = f"grok edge {count} 20 messages=0 cwd=1"
    args = request(["grok"], start, False, True)
    bare = {name: args for name in binaries}
    settle_fixture()
    cached = {name: warm(binary, home, args) for name, binary in binaries.items()}
    assert all("grokTurns" not in value for value in cached["r79"]["fingerprints"]["grok"].values())
    failed = []

    def measure(mode, requests, compared="r78", limit=1.25, warm_rss=True, runs=binaries, usage_opens=None):
        if not timed(home, label, mode, runs, requests, pairs, rss, tracer, compared, limit, warm_rss, usage_opens):
            failed.append(f"{label} {mode}")

    denied = sessions / f"session-{count - 21:05d}"
    with denied_folder(denied):
        measure("denied-fork-cold", bare, limit=1.0, warm_rss=False)
        measure("denied-fork-warm", cached)
        answer = json.loads(call(binaries["candidate"], home, cached["candidate"])[0])
        assert answer["kinds"]["grok"].get("partial"), "a denied fork was reported complete"
        assert not answer["rows"] and not answer["srows"], "a denied fork changed a verified group"

    unreadable = sessions / "session-00101" / "usage.json"
    with changed_usage(unreadable, b"{"):
        measure("unreadable-cold", bare, limit=1.0, warm_rss=False)
        measure("unreadable-warm", cached, usage_opens=1)
        with changed_usage(active, appended):
            older = cached["r79"]
            older_requests = dict.fromkeys(binaries, older)
            run_binaries = {**binaries, "r78_cold": binaries["r78"]}
            upgrade_requests = {**older_requests, "r78_cold": args}
            measure("first-upgraded-pass", upgrade_requests, "r78_cold", 1.0, False, run_binaries)
            settle_fixture()
            initial = {name: json.loads(call(binary, home, older)[0]) for name, binary in binaries.items()}
            active_key = hashlib.sha256(b"grok\0" + os.fsencode(active)).hexdigest()
            changed = initial["candidate"]
            assert changed["kinds"]["grok"].get("partial"), "upgrade dropped the unreadable source state"
            assert "grokTurns" in changed["kinds"]["grok"]["fingerprints"][active_key], "upgrade withheld the readable changed group"
            assert any(row["f"] == active_key for row in changed["rows"]), "the changed group did not publish usage"
            assert not initial["before"]["rows"], "the pre-fix build unexpectedly passed the upgrade witness"
            following = {name: feedback(older, answer) for name, answer in initial.items()}
            quiet = json.loads(call(binaries["candidate"], home, following["candidate"])[0])
            assert quiet["kinds"]["grok"].get("partial"), "the unreadable file is still on disk"
            assert not quiet["rows"] and not quiet["srows"], "migrated usage was sent twice"
            measure("post-upgrade-warm", following, usage_opens=orphans + 1)
    settle_fixture()
    repaired = following["candidate"]
    for _ in range(6):
        answer = json.loads(call(binaries["candidate"], home, repaired)[0])
        repaired = feedback(repaired, answer)
        if not answer["kinds"]["grok"].get("partial"):
            break
    else:
        raise AssertionError("legacy upgrade did not settle within six repaired passes")
    raw, _, traced = call(binaries["candidate"], home, repaired, tracer=tracer)
    quiet = json.loads(raw)
    assert not quiet["rows"] and not quiet["srows"], "settled upgrade sent usage again"
    assert not quiet["kinds"]["grok"].get("partial"), "settled upgrade stayed incomplete"
    opened = [line for line in traced.decode().splitlines() if line.startswith("opens ")]
    assert len(opened) == 1 and int(opened[0].split()[2]) == 0, "settled upgrade reopened usage files"
    return failed


def deadline_probe(workspace, binaries, start):
    count = 5_000
    home = workspace / "deadline"
    sessions = home / ".grok/agent-host/sessions"
    for index in range(count):
        folder = sessions / f"deadline-{index:05d}"
        folder.mkdir(parents=True)
        turns = [turn(index, number, start) for number in range(80)]
        (folder / "usage.json").write_bytes(json_bytes({"sessionId": folder.name, "turns": turns}))
    settle_fixture()
    args = {**request(["grok"], start, False, False), "deadlineMs": 1_000, "fingerprints": {"grok": {}}}
    for name, settled in (("before", True), ("r78", True), ("candidate", True), ("candidate", False)):
        if not settled:
            mtime = (dt.datetime.now(dt.timezone.utc) + dt.timedelta(seconds=2)).timestamp()
            for folder in sessions.iterdir():
                os.utime(folder / "usage.json", (mtime, mtime))
        binary = binaries[name]
        readings = []
        current = args
        limit = 3 if name == "before" else 20
        for index in range(limit):
            raw, elapsed, _ = call(binary, home, current)
            answer = json.loads(raw)
            state = answer["kinds"]["grok"]
            current = feedback(current, answer)
            count_saved = len(current["fingerprints"]["grok"])
            readings.append({"pass": index + 1, "ms": round(elapsed, 2), "saved": count_saved,
                             "rows": len(answer["rows"]), "partial": bool(state.get("partial")),
                             "read_failures": state.get("readFailures", 0)})
            if count_saved == count and not state.get("partial"):
                break
        print("deadline " + json.dumps({"reader": name, "settled": settled, "readings": readings}), flush=True)
        if name == "candidate":
            assert readings[0]["saved"] > 0, "a deadline cut must commit verified prefix files"
            assert readings[-1]["saved"] == count and not readings[-1]["partial"], "the deadline home did not converge in 20 scans"
            assert not any(row["read_failures"] for row in readings), "a budget cut reported a false read failure"


def main():
    parser = argparse.ArgumentParser()
    for name in ("r78", "r79", "before", "candidate"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--pairs", type=int, default=7)
    parser.add_argument("--deadline-probe", action="store_true")
    options = parser.parse_args()
    if options.pairs < 5:
        parser.error("use at least five interleaved pairs")
    binaries = {name: getattr(options, name).resolve(strict=True) for name in ("r78", "r79", "before", "candidate")}
    start = dt.datetime.now(dt.timezone.utc).replace(minute=0, second=0, microsecond=0) - dt.timedelta(hours=4)
    with tempfile.TemporaryDirectory(prefix="grok-upgrade-budget-") as scratch:
        workspace = Path(scratch)
        rss, tracer = workspace / "rss", workspace / "opens.so"
        subprocess.run(["cc", "-std=c11", "-O2", "-fPIC", "-shared",
                        str(Path(__file__).with_name("grok_ownership_opens.c")), "-ldl", "-o", str(tracer)],
                       timeout=30, check=True)
        failed = []
        for count in (500, 3000):
            failed.extend(check_size(workspace, count, binaries, start, options.pairs, rss, tracer))
        if options.deadline_probe:
            deadline_probe(workspace, binaries, start)
    if failed:
        raise SystemExit("Outside budget: " + ", ".join(failed))


if __name__ == "__main__":
    main()
