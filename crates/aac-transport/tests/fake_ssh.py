#!/usr/bin/python3
"""Offline SSH/SCP script. Records argv and simulates a private remote cache in this fixture."""
import hashlib
import base64
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import sys
import time

if "-G" in sys.argv[1:]:
    sys.exit(0)

root = Path(__file__).parent
scenario = json.loads((root / "scenario.json").read_text())
tool = Path(sys.argv[0]).name
argv = sys.argv[1:]
with (root / "trace.jsonl").open("a") as log:
    log.write(json.dumps({"tool": tool, "argv": argv, "at": time.monotonic(), "pid": os.getpid(), "event": "start"}) + "\n")
mode = scenario.get("mode", "ok")
if mode == "unreachable":
    sys.exit(255)
if mode == "host-key":
    sys.stderr.write("Host key verification failed")
    sys.exit(255)
if mode == "sleep":
    time.sleep(scenario.get("seconds", 5))
elif mode == "flood":
    sys.stdout.write("x" * 65536)
    sys.stdout.flush()
    sys.stderr.write("x" * 65536)
elif mode == "shipping":
    if tool == "scp":
        if scenario.get("uploadFailure"):
            sys.exit(1)
        shutil.copyfile(argv[-2], root / "upload.part")
        if scenario.get("corruptUpload"):
            (root / "upload.part").write_bytes(b"damaged upload")
        sys.exit(0)
    command = shlex.split(argv[-1])
    windows = command[0] == "powershell.exe"
    if windows:
        # The outer layer is always the same: PowerShell source, UTF-16LE/Base64 encoded.
        outer = base64.b64decode(command[-1]).decode("utf-16-le")
        if "'-File' '" in outer:
            # commit runs the swap script the host wrote, by path, with its mode and pin.
            match = re.search(r"'-Mode' '(commit)'", outer)
            script = ""
            stage = match[1] if match else None
        else:
            match = re.search(r"'-Command' '(.*)'; exit \$LASTEXITCODE$", outer, re.S)
            if not match:
                raise RuntimeError("unexpected launcher command")
            script = match[1].replace("''", "'")
    else:
        script = command[-1]
        stage = None
    # Every launcher spells its stage as `mode='<stage>'`; the shell syntax around it differs,
    # and tests/shipping_swap.rs runs the real POSIX text rather than this imitation.
    match = re.search(r"\bmode='(probe|prepare|commit|run)'", script)
    if match:
        stage = match[1]
    if stage is None:
        raise RuntimeError("unexpected launcher command")
    # The stage the launcher asked for, in its own file so a test can pick one out without
    # matching shell text and without changing what `trace.jsonl` already means.
    with (root / "stages.jsonl").open("a") as log:
        log.write(json.dumps({"tool": tool, "stage": stage}) + "\n")
    if stage == "prepare":
        if windows:
            # prepare writes the swap script beside the agent from stdin and names both paths.
            (root / "swap.ps1").write_bytes(sys.stdin.buffer.read())
            if "partPath" in scenario:
                # Raw reply, for the cases that assert the transport refuses a path it did not derive.
                part = scenario["partPath"]
            else:
                # Mirrors the launcher: Join-Path $env:LOCALAPPDATA 'ai-account-center\bin' then
                # Join-Path $d 'aac-agent-<hash>.part', with backslashes.
                part = (
                    scenario["localAppData"]
                    + "\\ai-account-center\\bin\\aac-agent-"
                    + scenario["hash"]
                    + ".part"
                )
            print(
                json.dumps(
                    {
                        "partPath": part,
                        "scriptPath": scenario.get(
                            "scriptPath", "C:/redirected-cache/ai-account-center/bin/aac-agent-swap.ps1"
                        ),
                    }
                )
            )
        sys.exit(0)
    if stage == "commit":
        part = root / "upload.part"
        if hashlib.sha256(part.read_bytes()).hexdigest() != scenario["hash"]:
            sys.exit(87)
        shutil.move(str(part), str(root / "installed"))
    if not (root / "installed").exists():
        sys.exit(87)
    if hashlib.sha256((root / "installed").read_bytes()).hexdigest() != scenario["hash"]:
        sys.exit(87)
    if stage == "run":
        line = sys.stdin.buffer.readline()
        if scenario.get("recordStdin"):
            (root / "stdin.bin").write_bytes(line)
        request = json.loads(line)
        if scenario.get("wrongEventId"):
            request["id"] = "wrong"
        event = {"type": "result", "protocol": 1, "id": request["id"], "value": scenario.get("value", {"status": "ok"})}
        print(json.dumps(event))
        if scenario.get("duplicateTerminal"):
            print(json.dumps(event))
        sys.exit(0)
    identity = scenario["handshake"].copy()
    if scenario.get("wrongHandshake"):
        identity[scenario["wrongHandshake"]] = "wrong"
    print(json.dumps(identity))
    sys.exit(0)
else:
    sys.stdout.buffer.write(sys.stdin.buffer.read())
with (root / "trace.jsonl").open("a") as log:
    log.write(json.dumps({"at": time.monotonic(), "pid": os.getpid(), "event": "end"}) + "\n")
