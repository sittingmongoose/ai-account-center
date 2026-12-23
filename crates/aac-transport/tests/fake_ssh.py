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
import signal
import subprocess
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
ready = b"AAC-REMOTE/1\n"
failure_tag = bytes(16)
supervised = tool == "ssh" and argv[-1].startswith("exec /usr/bin/python3 -I -c ")
if mode == "unreachable":
    sys.exit(255)
if mode == "host-key":
    sys.stderr.write("Host key verification failed")
    sys.exit(255)
if supervised and mode not in ("execute", "lost-ack", "group-denied", "stderr-relay", "signal-supervisor", "missing-python", "missing-children", "startup-exit"):
    os.write(1, ready + failure_tag)
    budget = bytearray()
    while len(budget) < 8:
        part = os.read(0, 8 - len(budget))
        if not part:
            sys.exit(124)
        budget.extend(part)
if mode == "sleep":
    time.sleep(scenario.get("seconds", 5))
elif mode == "gate":
    release = root / "gate-release"
    while not release.exists():
        time.sleep(0.002)
elif mode == "flood":
    sys.stdout.write("x" * 65536)
    sys.stdout.flush()
    sys.stderr.write("x" * 65536)
elif mode == "lost-ack":
    time.sleep(scenario.get("launchDelay", 0))
    remote = subprocess.Popen(
        ["/bin/sh", "-c", argv[-1]],
        stdout=subprocess.PIPE if supervised else subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    if supervised:
        os.write(1, remote.stdout.read(len(ready) + len(failure_tag)))
    remote.wait()
    time.sleep(5)
elif mode == "group-denied":
    remote = subprocess.Popen(
        [sys.executable, "-c", scenario["relay"], argv[-1], str(root), scenario.get("denied", "setpgid")],
        start_new_session=True,
    )
    sys.exit(remote.wait())
elif mode == "stderr-relay":
    remote = subprocess.Popen(
        ["/bin/sh", "-c", argv[-1]],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    )
    header = remote.stdout.read(len(ready) + len(failure_tag))
    time.sleep(scenario.get("readyDelay", 0))
    if header:
        os.write(1, header)
    drain_pause = scenario.get("drainPause", 0)
    chunk_size = scenario.get("chunkSize", 65536)
    chunk_delay = scenario.get("chunkDelay", 0)
    if drain_pause:
        time.sleep(drain_pause)
    stderr_fd = remote.stderr.fileno()
    while True:
        chunk = os.read(stderr_fd, chunk_size)
        if not chunk:
            break
        view = memoryview(chunk)
        while view:
            view = view[os.write(2, view):]
        if chunk_delay:
            time.sleep(chunk_delay)
    rest = remote.stdout.read()
    if rest:
        view = memoryview(rest)
        while view:
            view = view[os.write(1, view):]
    sys.exit(remote.wait())
elif mode == "signal-supervisor":
    fd_read, fd_write = os.pipe()
    remote = subprocess.Popen(
        ["/bin/sh", "-c", argv[-1]],
        stderr=fd_write,
        start_new_session=True,
    )
    wait_for = scenario.get("waitFor")
    if wait_for:
        until = time.monotonic() + 2
        while not (root / wait_for).exists() and time.monotonic() < until:
            time.sleep(0.01)
    os.kill(remote.pid, signal.SIGTERM)
    code = remote.wait()
    blocking_after = os.get_blocking(fd_write)
    os.close(fd_write)
    err = bytearray()
    while True:
        part = os.read(fd_read, 65536)
        if not part:
            break
        err.extend(part)
    os.close(fd_read)
    (root / "stderr-blocking-after").write_text("1" if blocking_after else "0")
    if err:
        os.write(2, err)
    sys.exit(code)
elif mode == "execute":
    remote = subprocess.Popen(["/bin/sh", "-c", argv[-1]], start_new_session=True)
    os.closerange(0, 3)
    sys.exit(remote.wait())
elif mode == "missing-python":
    shell = scenario.get("shell", "/bin/sh")
    rewritten = argv[-1].replace("/usr/bin/python3", str(root / "missing-python3"), 1)
    os.execv(shell, [shell, "-c", rewritten])
elif mode == "missing-children":
    rewritten = argv[-1].replace("'/proc/thread-self/children'", repr(str(root / "missing-children")), 1)
    os.execv("/bin/sh", ["/bin/sh", "-c", rewritten])
elif mode == "startup-exit":
    err = scenario.get("stderr", "")
    if err:
        sys.stderr.write(err)
        sys.stderr.flush()
    sys.exit(int(scenario.get("code", 125)))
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
        outer = base64.b64decode(command[-1]).decode("utf-16-le")
        encoded = re.findall(r"'([^']*)'", outer)[-1]
        script = base64.b64decode(encoded).decode("utf-16-le")
        match = re.search(r"\$mode='(probe|prepare|commit|run)'", script)
    else:
        script = command[-1]
        match = re.search(r"case '(probe|prepare|commit|run)'", script)
    if not match:
        raise RuntimeError("unexpected launcher command")
    stage = match[1]
    if stage == "prepare":
        if windows:
            if "[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)" not in script:
                raise RuntimeError("the Windows prepare reply is not explicitly UTF-8")
            if "partPath" in scenario:
                reply = scenario["partPath"]
            else:
                reply = (
                    scenario["localAppData"]
                    + "\\ai-account-center\\bin\\aac-agent-"
                    + scenario["hash"]
                    + ".part"
                )
            print(json.dumps({"partPath": reply}, ensure_ascii=False))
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
