import argparse
import datetime as dt
import itertools
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def json_bytes(value):
    return json.dumps(value, separators=(",", ":")).encode()


def stamp(at):
    return at.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def turn(session, number, start):
    count = 40 + ((session * 7 + number * 3) % 83)
    tokens = {
        "inputTokens": count, "outputTokens": 7, "cachedReadTokens": 17,
        "cacheCreationTokens": 0, "reasoningTokens": 2,
        "totalTokens": count + 7, "modelCalls": 1,
    }
    return {
        **tokens, "turnId": f"grok-turn-{session:06d}-{number:04d}", "turnNumber": number,
        "endedAt": stamp(start + dt.timedelta(minutes=3 * number)),
        "primaryModelId": "grok-4.6", "modelUsage": {"grok-4.6": tokens},
    }


def create_grok(home, count, orphans, start):
    sessions = home / ".grok/agent-host/sessions"
    source = [f"session-{i:05d}" for i in range(count)]
    forks = 100 if count == 3000 else 80
    for i, name in enumerate(source):
        directory = sessions / name
        directory.mkdir(parents=True)
        turns = [turn(i, number, start) for number in range(40)]
        if i >= count - forks - orphans:
            ancestor = i % 60
            orphan = i >= count - orphans
            parent = f"gone-{i:05d}" if orphan else source[ancestor]
            turns[:20] = [turn(ancestor, j, start) for j in range(20)]
            (directory / "grok-fork").write_text(parent)
        (directory / "usage.json").write_bytes(json_bytes({"sessionId": name, "turns": turns}))
        (directory / "meta.json").write_bytes(json_bytes({"workspacePaths": [str(home / "project")]}))
    index = (count - 1) % 60 if orphans else 100
    active = sessions / source[index] / "usage.json"
    content = json.loads(active.read_bytes())
    content["turns"].append(turn(index, 40, start))
    return active, json_bytes(content)


def create_codex(home, start):
    day = start.strftime("%Y/%m/%d")
    today = home / ".codex/sessions" / day
    today.mkdir(parents=True)
    files = []
    at = stamp(start)
    for i in range(3500):
        session = f"00000000-0000-4000-8000-{i:012x}"
        base = [
            {"timestamp": at, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": str(home / "project")}},
            {"timestamp": at, "type": "turn_context", "payload": {"model": "gpt-5.4"}},
        ]
        for j in range(1, 17):
            base.append({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": 100 * j, "cached_input_tokens": 10 * j, "output_tokens": 20 * j},
                "last_token_usage": {"input_tokens": 100, "cached_input_tokens": 10, "output_tokens": 20},
            }}})
        path = today / f"rollout-{day.replace('/', '-')}T01-00-00-{session}.jsonl"
        path.write_bytes(b"\n".join(map(json_bytes, base[:-1])) + b"\n")
        if i % 10 == 0:
            files.append((path, b"\n".join(map(json_bytes, base)) + b"\n"))
    return files


def settle_fixture():
    time.sleep(2.05)


def request(kinds, start, messages, cwd):
    return {
        "kinds": kinds, "minDateMs": int((start - dt.timedelta(days=30)).timestamp() * 1000),
        "deadlineMs": 60_000, "messages": messages, "cwd": cwd,
    }


def call(binary, home, body, rss=None, tracer=None):
    env = {"HOME": str(home), "PATH": os.defpath, "NO_COLOR": "1"}
    command = [str(binary)]
    if rss:
        command = ["/usr/bin/time", "-f", "%M", "-o", str(rss), *command]
    if tracer:
        env["LD_PRELOAD"] = str(tracer)
    args = json_bytes(body)
    assert len(args) <= 8 * 1024 * 1024, f"fixture request outside scanner bounds: {len(args)}"
    before = time.monotonic()
    completed = subprocess.run(command, input=args, env=env, capture_output=True, timeout=70, check=True)
    elapsed = (time.monotonic() - before) * 1000
    return completed.stdout, elapsed, completed.stderr


def warm(binary, home, args):
    fingerprints = {}
    for _ in range(25):
        sent = {**args, "fingerprints": fingerprints}
        raw, _, _ = call(binary, home, sent)
        answer = json.loads(raw)
        kinds = answer["kinds"]
        for kind, reading in kinds.items():
            assert reading["state"] == "ok", f"fixture scanner failed for {kind}"
            fingerprints[kind] = {**fingerprints.get(kind, {}), **reading["fingerprints"]}
        if not (answer["rows"] or answer["srows"] or answer.get("messages") or answer.get("messagesCut")) and all(
            not reading.get("partial") for reading in kinds.values()
        ):
            return {**args, "fingerprints": fingerprints}
    raise AssertionError(f"{binary.name} did not finish its fixture warm-up in 25 passes")


def log_stats(home, binaries, requests, mode, pairs, rss_file, tracer, modified):
    saved = [(file, file.read_bytes(), file.stat()) for file, _ in modified]
    timings = {name: [] for name in binaries}
    peaks = {name: [] for name in binaries}
    opens = {}
    rotation = list(binaries)
    try:
        for file, data in modified:
            file.write_bytes(data)
        for sample in range(pairs):
            for name in rotation[sample % len(rotation):] + rotation[:sample % len(rotation)]:
                raw, elapsed, _ = call(binaries[name], home, requests[name], rss=rss_file)
                answer = json.loads(raw)
                assert all(k["state"] == "ok" for k in answer["kinds"].values()), f"{name} could not scan test home"
                if mode == "idle":
                    assert not answer["rows"] and not answer["srows"] and not answer.get("messages"), f"{name} was not warm"
                    assert all(not k.get("partial") for k in answer["kinds"].values()), f"{name} was partial while idle"
                timings[name].append(elapsed)
                peaks[name].append(int(rss_file.read_text().strip()))
        for name, binary in binaries.items():
            _, _, traced = call(binary, home, requests[name], tracer=tracer)
            opened = [line for line in traced.decode().splitlines() if line.startswith("opens ")]
            assert len(opened) == 1, f"{name}: scanner did not report one file-open sample"
            opens[name] = list(map(int, opened[0].split()[1:]))
            if "grok" in requests[name]["kinds"]:
                assert opens[name][3] > 0, f"{name}: file-open trace saw no Grok fork opens"
    finally:
        for file, content, stat in saved:
            file.write_bytes(content)
            os.utime(file, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    return {
        name: {
            "median_ms": round(statistics.median(timings[name]), 2),
            "min_ms": round(min(timings[name]), 2), "max_ms": round(max(timings[name]), 2),
            "peak_kib": max(peaks[name]),
            "opens": dict(zip(("other", "usage", "meta", "fork", "codex"), opens[name])),
        }
        for name in binaries
    }


def check(home, label, binaries, args, modes, fixtures, pairs, rss_file, tracer):
    mixed = label.startswith("mixed")
    bare = {name: args for name in binaries}
    if mixed:
        binaries = {**binaries, "r79_live": binaries["r79"]}
        bare["r79_live"] = {**args, "kinds": ["codex"]}
    settle_fixture()
    requests = {name: warm(binary, home, bare[name]) for name, binary in binaries.items()}
    missed = []
    for mode in modes:
        stats = log_stats(home, binaries, bare if mode == "cold" else requests,
                          mode, pairs, rss_file, tracer, fixtures.get(mode, []))
        candidate, r78 = (stats[name] for name in ("candidate", "r78"))
        base, factor = (stats["r79_live"], 1.05) if mixed else (r78, 1.0 if mode == "cold" else 1.25)
        speed = candidate["median_ms"] <= base["median_ms"] * factor
        memory = mode == "cold" or candidate["peak_kib"] <= r78["peak_kib"] + 4096
        print(json.dumps({"case": label, "mode": mode, "pairs": pairs, "speed": speed,
                          "memory": memory, "results": stats}), flush=True)
        if not speed or not memory:
            missed.append(f"{label} {mode} speed={speed} memory={memory}")
    return missed


def main():
    cli = argparse.ArgumentParser()
    for key in ("r78", "r79", "candidate"):
        cli.add_argument(key, type=Path)
    cli.add_argument("--pairs", type=int, default=5)
    cli.add_argument("--smoke", action="store_true")
    options = cli.parse_args()
    if options.pairs < 5:
        cli.error("the paired budget requires at least five rounds")
    binaries = {name: getattr(options, name).resolve(strict=True) for name in ("r78", "r79", "candidate")}
    start = dt.datetime.now(dt.timezone.utc).replace(minute=0, second=0, microsecond=0) - dt.timedelta(hours=4)
    failures = []
    with tempfile.TemporaryDirectory(prefix="grok-budget-") as workspace:
        workspace = Path(workspace)
        rss_file = workspace / "rss"
        tracer = workspace / "opens.so"
        subprocess.run(["cc", "-std=c11", "-O2", "-fPIC", "-shared",
                        str(Path(__file__).with_name("grok_ownership_opens.c")), "-ldl", "-o", str(tracer)],
                       timeout=30, check=True)
        homes = [(3000, 1)] if options.smoke else list(itertools.product((3000, 500), (0, 1, 20, 50)))
        flags = [(False, False), (True, True)] if options.smoke else list(itertools.product((False, True), repeat=2))
        for count, orphan_count in homes:
            home = workspace / f"grok-{count}-{orphan_count}"
            active = create_grok(home, count, orphan_count, start)
            for messages, cwd in flags:
                args = request(["grok"], start, messages, cwd)
                modes = ("idle", "active") if options.smoke else ("cold", "idle", "active")
                label = f"grok {count} {orphan_count} messages={int(messages)} cwd={int(cwd)}"
                failures.extend(check(home, label, binaries, args, modes, {"active": [active]},
                                      options.pairs, rss_file, tracer))
        home = workspace / "mixed"
        active = create_grok(home, 500, 20, start)
        codex = create_codex(home, start)
        args = request(["codex", "grok"], start, True, True)
        for label, changed in [("mixed", []), ("mixed 350 changed Codex rollouts", codex)]:
            failures.extend(check(home, label, binaries, args, ("idle" if not changed else "other", "active"),
                                  {"other": changed, "active": [*changed, active]}, options.pairs, rss_file, tracer))
    if failures:
        raise SystemExit("Outside budget: " + ", ".join(failures))


if __name__ == "__main__":
    main()
