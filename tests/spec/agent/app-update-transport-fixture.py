#!/usr/bin/python3
import base64
import json
import os
from pathlib import Path
import re
import shlex
import sys
import time

ROOT = Path(__file__).resolve().parent
COMPUTERS = json.loads((ROOT / "fixture-computers.json").read_text(encoding="utf-8"))
MAC = COMPUTERS["mac"]["sshAlias"]
WINDOWS = COMPUTERS["windows"]["sshAlias"]
HOSTS = {
    "ubuntu": ("ubuntu", "x86_64-unknown-linux-gnu"),
    MAC: ("mac", "aarch64-apple-darwin"),
    WINDOWS: ("windows", "x86_64-pc-windows-msvc"),
    "nas1-agent": ("ubuntu", "x86_64-unknown-linux-gnu"),
    "alexis-windows": ("windows", "x86_64-pc-windows-msvc"),
    "odroid": ("ubuntu", "x86_64-unknown-linux-gnu"),
    "1070ti": ("ubuntu", "x86_64-unknown-linux-gnu"),
}
APPS = (
    "antigravity-cli", "muse-code", "omp", "codex-cli", "codex-desktop", "claude-code",
    "claude-desktop", "zcode", "t3-acp-adapters", "t3-code", "cursor-cli", "grok-build",
    "antigravity-acp",
)
RELEASE_76_APPS = tuple(app for app in APPS if app != "grok-build")


def record(host, args):
    with (ROOT / f"requests-{host}.jsonl").open("a", encoding="ascii") as out:
        out.write(json.dumps(args, separators=(",", ":")) + "\n")


def trace(host, stage, warm=False):
    entry = {"host": host, "stage": stage, "warm": warm, "at": time.monotonic_ns()}
    with (ROOT / f"trace-{host}.jsonl").open("a", encoding="ascii") as out:
        out.write(json.dumps(entry, separators=(",", ":")) + "\n")


def messages(host, request):
    os_name = HOSTS[host][0]
    token = request["args"]["jobId"]
    marker = ROOT / f"{host}-{token}.active"
    flag = ROOT / f"{host}-{token}.cancel"

    def emit(kind, **fields):
        record = {"type": kind, "protocol": 1, "id": request["id"], **fields}
        print(json.dumps(record, separators=(",", ":")), flush=True)

    action = request["args"]["action"]
    if action == "cancel":
        active = marker.exists()
        if active:
            flag.touch()
        emit("result", value={"cancelled": active})
        return

    if action == "acp-follow-up":
        assert os_name == "ubuntu" and (ROOT / "defer-acp").exists()
        saved = json.loads((ROOT / "app-updates/dashboard-job-expanded.json").read_text())["job"]
        machine = next(key for key, value in COMPUTERS.items()
                       if ("ubuntu" if key == "ubuntu" else value.get("sshAlias")) == host)
        assert saved["hosts"][machine]["state"] == "done" and saved["state"] == "running"
        marker.touch()
        if (ROOT / "hold-acp").exists():
            until = time.monotonic() + 8
            while not flag.exists() and time.monotonic() < until:
                time.sleep(0.01)
        status, code = ("skipped", "skipped_cancelled") if flag.exists() else ("updated", "antigravity_acp_updated")
        row = {"appId": "antigravity-acp", "platform": os_name, "status": status,
               "messageCode": code, "previousVersion": "1.5.12", "version": "1.5.13",
               "manager": "official-download", "updateAttempted": not flag.exists()}
        if (ROOT / "invalid-acp").exists() and host == "ubuntu":
            emit("result", value={"results": [row, row]})
        elif (ROOT / "invalid-acp").exists() and host == "nas1-agent":
            emit("failure", failure={"cause":"timeout","reason":None,
                                     "detail":"PRIVATE_SENTINEL","retry":{"kind":"never"},"at":None})
        elif (ROOT / "invalid-acp").exists() and host == "odroid":
            sys.exit(1)
        else:
            emit("result", value={"results": [row]})
        marker.unlink(missing_ok=True)
        return

    marker.touch()
    requested = request["args"].get("apps")
    selected = [app for app in APPS if requested is None or app in requested]
    failed = set()
    fail_file = ROOT / "fail-apps"
    if fail_file.exists():
        failed = {line.strip() for line in fail_file.read_text(encoding="utf-8").splitlines() if line.strip()}
    if "codex-desktop" in selected:
        emit("progress", data={"event": "app", "appId": "codex-desktop", "phase": "downloading"})
        if (ROOT / "hold").exists():
            until = time.monotonic() + 8
            while not flag.exists() and time.monotonic() < until:
                time.sleep(0.01)

    rows = []
    for app in selected:
        if app == "cursor-cli":
            trace(host, "cursor-dispatch", True)
        status, code, extra = "not_installed", "not_installed", {}
        if host == "ubuntu" and app in failed:
            status, code = "failed", "update_failed"
        elif app == "codex-desktop":
            status, code = "updated", "updated"
            manager = {"ubuntu": "apt", "mac": "official-download", "windows": "msix"}[os_name]
            extra = {"version":"3.4.5", "manager":manager, "updateAttempted":True}
        elif app == "antigravity-cli":
            status, code = "held", "held_for_review"
            extra = {"heldVersion":"1.5.9", "version":"1.5.8"}
        elif app == "t3-acp-adapters":
            status, code = "action_required", "in_use"
            extra = {"parts":[{"name":"muse-acp","version":"0.21.0","inUse":True}]}
        elif (ROOT / "defer-acp").exists() and os_name == "ubuntu" and app == "antigravity-acp":
            status, code = "action_required", "t3_restart_pending"
        elif flag.exists() and app == "t3-code":
            status, code = "skipped", "skipped_cancelled"
        row = {"appId":app,"platform":os_name,"status":status,"messageCode":code,**extra}
        rows.append(row)
        emit("progress", data={"event":"result","result":row})
    emit("result", value={"results": rows})
    marker.unlink(missing_ok=True)


def main():
    if Path(sys.argv[0]).name == "ssh":
        if "-G" in sys.argv[1:]:
            return
        assert "--" in sys.argv
        host, command = sys.argv[-2:]
        assert host in HOSTS and host != "ubuntu", host
        control = next((arg for arg in sys.argv if arg.startswith("ControlPath=")), None)
        assert "ControlMaster=auto" in sys.argv and control, sys.argv
        marker = ROOT / f"master-{host}"
        warm = marker.exists()
        if not warm:
            marker.write_text(control, encoding="ascii")
        else:
            assert marker.read_text(encoding="ascii") == control
        if command.startswith("powershell.exe"):
            command = base64.b64decode(command.rsplit(" ", 1)[-1]).decode("utf-16-le")
            wrapped = re.search(r"'-EncodedCommand' '([A-Za-z0-9+/=]+)'", command)
            assert wrapped, "missing Windows fixture launcher"
            command = base64.b64decode(wrapped[1]).decode("utf-16-le")
            stage = re.search(r"\$mode='(probe|run)'", command)
        else:
            argv = shlex.split(command)
            if argv[:4] == ['exec', '/usr/bin/python3', '-I', '-c'] and argv[5:6] == ['aac-deadline']:
                os.write(1, b'AAC-REMOTE/1\n' + bytes(16))
                if len(sys.stdin.buffer.read(8)) != 8:
                    sys.exit(124)
                argv = argv[7:]
            stage = re.search(r"case '(probe|run)'", argv[-1])
        assert stage, command
        stage = stage.group(1)
        trace(host, stage, warm)
    else:
        host = "ubuntu"
        stage = "probe" if sys.argv[1:] == ["--version"] else "run"
        trace(host, stage)
    if stage == "probe":
        if host == WINDOWS and (ROOT / "missing-windows-agent").exists():
            sys.exit(87)
        print(json.dumps({"name":"aac-agent","version":"0.1.0","protocol":1,"target":HOSTS[host][1]}))
    else:
        if host == WINDOWS and (ROOT / "hold-windows-connection").exists():
            trace(host, "connecting", True)
            until = time.monotonic() + 5
            while not (ROOT / "release-windows-connection").exists() and time.monotonic() < until:
                time.sleep(0.01)
        request = json.loads(sys.stdin.buffer.readline())
        assert request["verb"] == "apps" and request["args"]["platform"] == HOSTS[host][0]
        if host == "ubuntu":
            assert Path(os.environ["AAC_APP_UPDATE_STATE_DIR"]) == ROOT / "app-updates"
        else:
            assert "AAC_APP_UPDATE_STATE_DIR" not in os.environ
        start = request["args"]["action"]
        if start in ("prepare-update", "prepare-acp-follow-up"):
            if host == WINDOWS and (ROOT / "old-windows-agent").exists():
                trace(host, "legacy-refusal", True)
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid apps action","retry":{"kind":"never"},"at":None}}))
                sys.exit(1)
            print(json.dumps({"type":"progress","protocol":1,"id":request["id"],
                              "data":{"event":"admission"}}), flush=True)
            grant = sys.stdin.buffer.readline()
            if not grant:
                return
            assert json.loads(grant) == {"admit": True}, grant
            record(host, request["args"])
            requested = request["args"].get("apps")
            if (ROOT / f"release-76-agent-{host}").exists() and (
                    requested is not None and any(app not in RELEASE_76_APPS for app in requested)):
                trace(host, "release-76-refusal", True)
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid app update request","retry":{"kind":"never"},"at":None}}), flush=True)
                sys.exit(1)
            if (ROOT / f"old-agent-after-admission-{host}").exists():
                trace(host, "old-agent-after-admission", True)
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid app update request","retry":{"kind":"never"},"at":None}}), flush=True)
                sys.exit(1)
            retained_fails = ROOT / f"release-76-retained-{host}"
            if (ROOT / f"release-76-agent-{host}").exists() and retained_fails.exists():
                cause = retained_fails.read_text(encoding="ascii").strip()
                trace(host, f"release-76-retained-{cause}", True)
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":cause,"reason":None,
                                             "detail":"fixture retained failure","retry":{"kind":"never"},"at":None}}), flush=True)
                sys.exit(1)
            start = request["args"]["action"] = start.removeprefix("prepare-")
        trace(host, start, True)
        messages(host, request)
        trace(host, start + "-end", True)


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, ValueError) as error:
        with (ROOT / "fixture-errors").open("a",encoding="utf-8") as out:
            out.write(repr(error) + "\n")
        raise
