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
STARTED_BY = os.getppid()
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
    "mistral-vibe",
)
RELEASE_76_APPS = tuple(app for app in APPS if app not in ("grok-build", "mistral-vibe"))
RELEASE_77_APPS = tuple(app for app in APPS if app != "mistral-vibe")


def record(host, args):
    with (ROOT / f"requests-{host}.jsonl").open("a", encoding="ascii") as out:
        out.write(json.dumps(args, separators=(",", ":")) + "\n")


def trace(host, stage, warm=False):
    entry = {"host": host, "stage": stage, "warm": warm, "at": time.monotonic_ns()}
    with (ROOT / f"trace-{host}.jsonl").open("a", encoding="ascii") as out:
        out.write(json.dumps(entry, separators=(",", ":")) + "\n")


def hold_until(released):
    deadline = time.monotonic() + 20
    while not released():
        if not ROOT.exists() or os.getppid() != STARTED_BY:
            sys.exit(0)
        assert time.monotonic() < deadline, "fixture helper was not released"
        time.sleep(0.01)


def messages(host, request):
    os_name = HOSTS[host][0]
    token = request["args"]["jobId"]
    marker = ROOT / f"{host}-{token}.active"
    flag = ROOT / f"{host}-{token}.cancel"

    def emit(kind, **fields):
        record = {"type": kind, "protocol": 1, "id": request["id"], **fields}
        print(json.dumps(record, separators=(",", ":")), flush=True)

    action = request["args"]["action"]
    assert action in ("update", "cancel"), "unexpected fixture action"
    if action == "cancel":
        active = marker.exists()
        if active:
            flag.touch()
        emit("result", value={"cancelled": active})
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
            hold_until(flag.exists)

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
        elif flag.exists() and app == "t3-code":
            status, code = "skipped", "skipped_cancelled"
        row = {"appId":app,"platform":os_name,"status":status,"messageCode":code,**extra}
        rows.append(row)
        emit("progress", data={"event":"result","result":row})
    if (ROOT / "legacy-acp-result").exists():
        row = {"appId":"antigravity-acp","platform":os_name}
        if host == MAC:
            row.update(status="updated", messageCode="antigravity_acp_updated",
                       version="1.5.13", manager="official-download", updateAttempted=True)
            emit("progress", data={"event":"result","result":row})
        elif host == WINDOWS:
            row.update(status="failed", messageCode="t3_install_failed:installer")
        else:
            row.update(status="action_required", messageCode="t3_restart_pending",
                       diagnostics={"cause":"t3_restart_pending"})
        rows.append(row)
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
            hold_until((ROOT / "release-windows-connection").exists)
        request = json.loads(sys.stdin.buffer.readline())
        assert request["verb"] == "apps" and request["args"]["platform"] == HOSTS[host][0]
        if host == "ubuntu":
            assert Path(os.environ["AAC_APP_UPDATE_STATE_DIR"]) == ROOT / "app-updates"
        else:
            assert "AAC_APP_UPDATE_STATE_DIR" not in os.environ
        start = request["args"]["action"]
        legacy_guard = ROOT / f"legacy-guard-{host}"
        release = int(legacy_guard.read_text(encoding="ascii")) if legacy_guard.exists() else None
        if start == "capabilities":
            trace(host, "capabilities")
            probe = ROOT / f"capabilities-{host}"
            if probe.exists():
                mode = probe.read_text(encoding="ascii").strip()
                if mode.endswith("-once"):
                    probe.unlink()
                    mode = mode.removesuffix("-once")
                if mode in ("flagless", "explicit-false"):
                    value = ({"supportsGrokBuild":True} if mode == "flagless"
                             else {"antigravityCliManagedPathGuard":False})
                    print(json.dumps({"type":"result","protocol":1,"id":request["id"],
                                      "value":value}), flush=True)
                    return
                if mode == "timeout":
                    late = time.monotonic() + request["deadlineMs"] / 1000 + 0.5
                    hold_until(lambda: time.monotonic() >= late)
                    return
                assert mode == "busy", "unexpected capability fixture mode"
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"busy","reason":None,
                                             "detail":"fixture capability probe busy","retry":{"kind":"never"},"at":None}}), flush=True)
                return
            guarded = release is None and not (ROOT / f"release-76-agent-{host}").exists()
            if (ROOT / f"old-agent-after-admission-{host}").exists() or (
                    host == WINDOWS and (ROOT / "old-windows-agent").exists()):
                guarded = False
            if guarded:
                print(json.dumps({"type":"result","protocol":1,"id":request["id"],
                                  "value":{"antigravityCliManagedPathGuard":True}}), flush=True)
            else:
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid apps action","retry":{"kind":"never"},"at":None}}), flush=True)
            return
        if start in ("prepare-update", "prepare-guarded-update"):
            if start == "prepare-guarded-update" and release is not None:
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid apps action","retry":{"kind":"never"},"at":None}}))
                sys.exit(1)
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
            if (ROOT / f"release-77-agent-{host}").exists() and (
                    requested is not None and any(app not in RELEASE_77_APPS for app in requested)):
                trace(host, "release-77-refusal", True)
                print(json.dumps({"type":"failure","protocol":1,"id":request["id"],
                                  "failure":{"cause":"refused","reason":None,
                                             "detail":"invalid app update request","retry":{"kind":"never"},"at":None}}), flush=True)
                sys.exit(1)
            if (release == 76 or (ROOT / f"release-76-agent-{host}").exists()) and (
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
            start = request["args"]["action"] = "update"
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
