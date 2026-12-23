import copy
import json
import math
from pathlib import Path
import tempfile
from take_metrics import analyze, compare, SCALES
from test_pace import capture

cadence = dict(hz=30, spanMs=89000 / 30, intervals=89)
summary = dict(measurementOnly=True, duration=3, elapsed=3.004, sourceStart=10000,
               decoded=90, paced=90, delivered=90, skipped=0, sourceCadence=cadence, pacedCadence=cadence,
               faceRequests=30, facesFound=29, poses=86, faceErrors=0, handErrors=0, inferences=52, hands=15,
               gestures=4, nativeAudioFrames=132300, sampledFrames=174, litFrames=170, audioFrames=171,
               processing95=4.5, face95Ms=13, hand95Ms=19, poseAge95Ms=6, decode95Ms=1.9, late95Ms=1.1)
base = dict(trackingSource="macReplay", window=True, policy="native", takeStarted=True, arm="both")
samples = [dict(base, frames=58, litFrames=56 + (i != 0), audioFrames=57, fps=58, gpu=10, displayHz=60,
                faults=0, handPolicy=True, ratio=1, run=1 + (i != 0), now=10001+i,
                h34=dict(backend="native", preset="full", native=dict(running=True, sourceFrames=44100*(i+1))))
           for i in range(3)]
rows = [dict(base, takeStart=True, expectedSeconds=3, now=9999.9), *samples,
        dict(base, complete="first", samples=3, take=summary, now=10003.12)]
trace = capture([(n+1)/60 for n in range(181)])
result = analyze(rows, copy.deepcopy(trace), 3)
assert result["paced"] == 90 and result["gestures"] == 4 and result["shown"] == 179
errors = 0


def reject(candidate, pace):
    global errors
    try:
        analyze(candidate, copy.deepcopy(pace), 3)
    except (KeyError, ValueError):
        errors += 1
        return
    raise AssertionError("Invalid replay evidence passed")


reject(rows[:-1], trace)
reject(rows, trace[:-1])
reject(rows + [rows[-1]], trace)
for change in [dict(elapsed=2.85), dict(duration=2), dict(skipped=1), dict(delivered=89), dict(facesFound=0),
               dict(poses=0), dict(hands=0), dict(inferences=0), dict(faceErrors=1), dict(handErrors=1),
               dict(litFrames=0), dict(audioFrames=0), dict(hand95Ms=float("nan")), dict(gestures=-1)]:
    reject(rows[:-1] + [dict(rows[-1], take=dict(summary, **change))], trace)
for change in [dict(arm="off"), dict(displayHz=30), dict(trackingSource="mac"), dict(synthetic=[]),
               dict(ratio=0.75), dict(handPolicy=False), dict(faults=1), dict(nativeFailure={}),
               dict(h34=dict(backend="web"))]:
    reject(rows[:1] + [dict(samples[0], **change)] + rows[2:], trace)
print(json.dumps({"valid": result, "invalidRejected": errors}))


def replay(policy, ratios):
    logs = copy.deepcopy(rows)
    for row in logs:
        row.update(policy=policy, pixels=[2560, 1664])
    launch = dict(model="Test", cpu="Test", os="Test", processors=8, memory=1, nativePixels=[2560, 1664],
                  maximumFramesPerSecond=60, mode={"refresh": 60})
    logs[0].update(takePolicy=policy, macLaunch=launch,
                   environment=dict(LANDSCAPE_POLICY=policy, LANDSCAPE_LIST="first"))
    logs[-1]["take"].update(takePolicy=policy, size=[640, 480], nominalHz=30)
    events = copy.deepcopy(trace)
    for i, tick in enumerate(events[:181]):
        ratio = ratios[i % len(ratios)]
        tick["draw"].update(ratio=ratio, cpuMs=2)
        tick["reportEnd"] = tick["draw"]["returned"] + .001
        tick["takeRaster"] = dict(policy=policy, displayHz=60, clock=i/60, outputWidth=2560, outputHeight=1664,
                                 width=math.floor(2560*ratio+.5), height=math.floor(1664*ratio+.5))
    events[-1].update(captureEnd=10003.04, drainEnd=10003.1, gpuAtEnd=181, deliveriesAtEnd=181,
                      submittedAtEnd=181, submitted=181, completed=181, drawables=181, pendingReports=0,
                      invalidPresentations=0, timedOut=False, complete=True)
    for i, sample in enumerate(logs[1:-1]):
        tick = events[(i+1)*60-1]
        sample.update(takeFrame=tick["draw"]["frame"], clock=tick["takeRaster"]["clock"], ratio=tick["draw"]["ratio"])
    return logs, events


def must_fail(operation, reason):
    global errors
    try:
        operation()
    except (KeyError, ValueError) as error:
        assert reason in str(error), str(error)
        errors += 1
        return
    raise AssertionError("Invalid experimental control passed")


def save(folder, pair):
    folder.mkdir(exist_ok=True)
    for stem, entries in zip(("metrics", "pace"), pair):
        with (folder / (stem + ".jsonl")).open("w") as output:
            for row in entries:
                print(json.dumps(row, allow_nan=False), file=output)


source = Path(__file__).resolve().parents[3] / "ios-app/AAC/Metal/DisplayPlan.swift"
schedule = source.read_text().split("private static let ratios = ", 1)[1].splitlines()[0]
assert sorted(json.loads(schedule)) == list(SCALES["auto"])
assert analyze(*replay("native", [1]), 3)["verifiedRaster"]
assert analyze(*replay("auto", [1]), 3, "auto")["meanRasterFraction"] == 1
auto = analyze(*replay("auto", SCALES["auto"]), 3, "auto")
assert min(auto["submittedRatios"]) == .6 and max(auto["submittedRatios"]) == 1
assert auto["outputPixels"] == [2560, 1664] and .36 < auto["meanRasterFraction"] < 1
assert auto["cpu95Ms"] == 2 and auto["gpu95Ms"] == 6 and auto["clockLast"] > auto["clockFirst"]
must_fail(lambda: analyze(*replay("auto", [1]), 3), "Not a complete")
must_fail(lambda: analyze(*replay("native", [1]), 3, "auto"), "Not a complete")
must_fail(lambda: analyze(*replay("native", [.96]), 3), "Interrupted graphics")
for ratio in (.59, .62, .75, 1.01, True):
    must_fail(lambda: analyze(*replay("auto", [ratio]), 3, "auto"), "Interrupted graphics")
for change, reason in [
    (lambda m, p: m[0]["environment"].update(LANDSCAPE_FIXED="1"), "Conflicting launch"),
    (lambda m, p: m[-1]["take"].update(takePolicy="native"), "Missing policy"),
    (lambda m, p: p[7].pop("takeRaster"), "takeRaster"),
    (lambda m, p: p[7]["takeRaster"].update(policy="native"), "Wrong draw policy"),
    (lambda m, p: p[7]["takeRaster"].update(displayHz=30), "Wrong draw policy"),
    (lambda m, p: p[7]["takeRaster"].update(clock=float("nan")), "Wrong draw policy"),
    (lambda m, p: p[7]["draw"].update(ratio=.63), "Incompatible Metal pace"),
    (lambda m, p: p[7]["takeRaster"].update(width=1), "Wrong render dimensions"),
    (lambda m, p: p[7].update(hz=30), "Incompatible Metal pace"),
    (lambda m, p: p[7]["draw"].update(frame=1), "Duplicate or invalid frame"),
    (lambda m, p: m[1].update(clock=100), "Interval and draw disagree"),
    (lambda m, p: m[1].update(ratio=.68), "Interval and draw disagree"),
    (lambda m, p: m[2].update(takeFrame=m[1]["takeFrame"]), "Duplicate"),
    (lambda m, p: m[1].update(pixels=[1280, 832]), "Interval and draw disagree"),
    (lambda m, p: m[1].update(handPolicy=False), "Interrupted graphics"),
    (lambda m, p: m[1]["h34"].update(preset="light"), "Interrupted graphics"),
    (lambda m, p: m[-1]["take"].update(hands=0), "Missing joint workload")
]:
    metrics, events = replay("auto", [1])
    change(metrics, events)
    must_fail(lambda: analyze(metrics, events, 3, "auto"), reason)
metrics, events = replay("auto", [1])
for tick in events[:181]:
    tick["takeRaster"]["clock"] = 0
for sample in metrics[1:-1]:
    sample["clock"] = 0
must_fail(lambda: analyze(metrics, events, 3, "auto"), "Frozen animation clock")
with tempfile.TemporaryDirectory() as tmp:
    fixed, trial = Path(tmp)/"fixed", Path(tmp)/"trial"
    save(fixed, replay("native", [1]))
    save(trial, replay("auto", [.6, 1]))
    pair = compare(trial, 3, "auto", fixed)
    assert pair["autoMinusNative"]["shownPerSourceSecond"] == 0
    assert pair["auto"]["meanRasterFraction"] < pair["native"]["meanRasterFraction"]
    for key, value in (("model", "Different"), ("nativePixels", [1280, 832])):
        control = replay("native", [1])
        control[0][0]["macLaunch"][key] = value
        save(fixed, control)
        must_fail(lambda: compare(trial, 3, "auto", fixed), "Unmatched launch")
print(json.dumps({"adaptive": auto, "totalInvalidRejected": errors}))
