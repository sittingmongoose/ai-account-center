import argparse
import datetime as dt
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

from grok_ownership_budget import create_grok, json_bytes, request, settle_fixture


def scan(binary, home, query):
    environment = {key: value for key, value in os.environ.items()
                   if key.upper() in {"SYSTEMROOT", "WINDIR", "PATH", "COMSPEC"}}
    environment.update(HOME=str(home), USERPROFILE=str(home), GROK_HOME=str(home / ".grok"),
                       CCS_HOME=str(home / "account-cache"), TEMP=str(home), TMP=str(home), NO_COLOR="1")
    started = time.monotonic()
    output = subprocess.run([str(binary)], input=json_bytes(query), env=environment,
                            capture_output=True, check=True, timeout=70).stdout
    elapsed = (time.monotonic() - started) * 1000
    result = json.loads(output)
    assert result["kinds"]["grok"]["state"] == "ok", "fixture scanner could not read Grok usage"
    return result, elapsed


def ready(binary, home, query):
    prints = {}
    for _ in range(25):
        query = {**query, "fingerprints": {"grok": prints}}
        result, _ = scan(binary, home, query)
        current = result["kinds"]["grok"]
        prints.update(current["fingerprints"])
        if not (current.get("partial") or result["rows"] or result["srows"] or result.get("messages")):
            return query
    raise AssertionError("the Windows fixture did not converge within 25 passes")


def bench(home, paths, query, active, pairs, flags):
    ready_by_reader = {key: ready(path, home, query) for key, path in paths.items()}
    file, appended = active
    original = file.read_bytes()
    modified = file.stat().st_mtime_ns
    for mode in ("idle", "active"):
        timings = {key: [] for key in paths}
        keys = list(paths)
        try:
            if mode == "active":
                file.write_bytes(appended)
            for pair in range(pairs):
                rotation = pair % len(keys)
                for key in keys[rotation:] + keys[:rotation]:
                    result, elapsed = scan(paths[key], home, ready_by_reader[key])
                    if mode == "idle":
                        assert not result["rows"] and not result["srows"] and not result.get("messages")
                        assert not result["kinds"]["grok"].get("partial")
                    else:
                        assert result["rows"], f"{key} did not publish the appended turn"
                    timings[key].append(elapsed)
        finally:
            if mode == "active":
                file.write_bytes(original)
                os.utime(file, ns=(file.stat().st_atime_ns, modified))
        stats = {key: {"median_ms": round(statistics.median(times), 2), "min_ms": round(min(times), 2),
                       "max_ms": round(max(times), 2)} for key, times in timings.items()}
        ratio = stats["candidate"]["median_ms"] / stats["r78"]["median_ms"]
        print("Windows budget " + json.dumps({"mode": mode, "flags": flags, "pairs": pairs,
                                             "ratio": ratio, "results": stats}), flush=True)
        yield ratio <= 1.25


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("r78", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--pairs", type=int, default=7)
    options = parser.parse_args()
    if options.pairs < 5:
        parser.error("use at least five interleaved pairs")
    paths = {name: getattr(options, name).resolve(strict=True) for name in ("r78", "candidate")}
    start = dt.datetime.now(dt.timezone.utc).replace(minute=0, second=0, microsecond=0) - dt.timedelta(hours=4)
    with tempfile.TemporaryDirectory(prefix="grok-windows-budget-") as scratch:
        home = Path(scratch)
        active = create_grok(home, 3_000, 20, start)
        results = []
        for messages, cwd in ((False, False), (True, True)):
            settle_fixture()
            flags = {"messages": messages, "cwd": cwd}
            results.extend(bench(home, paths, request(["grok"], start, messages, cwd), active, options.pairs, flags))
    if not all(results):
        raise SystemExit("a Windows workload exceeded 1.25 times release 78")


if __name__ == "__main__":
    main()
