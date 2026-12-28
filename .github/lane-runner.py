import os
import shutil
import signal
import subprocess
import sys

ticket, minutes = sys.argv[1], float(sys.argv[2])
own_group = {} if os.name == "nt" else {"start_new_session": True}
bash_on_path = shutil.which("bash")
lane = subprocess.Popen([bash_on_path, ".github/lane.sh"], stdin=subprocess.DEVNULL, **own_group)
try:
    code = str(lane.wait(minutes * 60))
except subprocess.TimeoutExpired:
    if os.name == "nt":
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(lane.pid)])
    else:
        os.killpg(lane.pid, signal.SIGKILL)
    lane.wait()
    code = "timeout"
word = "PASSED" if code == "0" else f"DID NOT PASS (exit {code})"
print(f"\nlane-result-{ticket}: {code}", flush=True)
with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
    summary.write(f"## The experiment {word}\n\nThis run is green when the experiment was carried out and reported.\n")
