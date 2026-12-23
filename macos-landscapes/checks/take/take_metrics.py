import argparse
from collections import Counter
import json
import math
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "pace"))
from pace import join, require


SCALES = {"native": (1,), "auto": tuple(value / 100 for value in range(60, 101, 4))}


def scale(value, policy):
    return type(value) in (int, float) and value in SCALES[policy]


def measured(value):
    return type(value) in (int, float) and math.isfinite(value) and value >= 0


def quality(ticks, during, samples, policy, modern):
    drawn = [tick for tick in during if "draw" in tick]
    submitted = [tick for tick in drawn if "frame" in tick["draw"]]
    require(submitted and all(t["hz"] == 60 for t in during) and
            all(scale(t["draw"]["ratio"], policy) for t in drawn), "Incompatible Metal pace")
    result = {"policy": policy, "displayHz": 60, "verifiedRaster": modern,
              "submittedRatios": Counter(t["draw"]["ratio"] for t in submitted),
              "shownRatiosByRequest": Counter(t["draw"]["ratio"] for t in submitted if t["state"] == "shown"),
              "skippedDraws": sum(t["state"] == "skipped" for t in submitted)}
    for name, values in (("gpu95Ms", [t["gpuMs"] for t in submitted if "gpuMs" in t]),
                         ("cpu95Ms", [t["draw"]["cpuMs"] for t in submitted if "cpuMs" in t["draw"]])):
        if modern or values:
            require(len(values) == len(submitted) and all(map(measured, values)), "Missing frame cost")
            result[name] = sorted(values)[math.ceil(len(values)*.95)-1]
    if not modern:
        return result
    ids = [s["takeFrame"] for s in samples]
    require(all(type(i) is int for i in ids) and ids == sorted(set(ids)), "Duplicate or reordered interval evidence")
    frames = {}
    for tick in ticks:
        if "frame" in tick.get("draw", {}):
            frame = tick["draw"]["frame"]
            require(type(frame) is int and frame not in frames, "Duplicate or invalid frame number")
            frames[frame] = tick
    sizes = set()
    for tick in drawn + [frames[i] for i in ids]:
        raster = tick["takeRaster"]
        ratio = tick["draw"]["ratio"]
        require(raster["policy"] == policy and tick["hz"] == raster["displayHz"] == 60 and
                measured(raster["clock"]) and scale(ratio, policy), "Wrong draw policy or clock")
        for key in ("Width", "Height"):
            output = raster["output"+key]
            require(type(output) is int and 1 <= output <= 8192 and
                    raster[key.lower()] == math.floor(output * ratio + .5), "Wrong render dimensions")
        sizes.add((raster["outputWidth"], raster["outputHeight"]))
    require(len(sizes) == 1, "Changed output dimensions")
    pixels = list(sizes.pop())
    for sample in samples:
        tick = frames[sample["takeFrame"]]
        require(sample["pixels"] == pixels and measured(sample["clock"]) and sample["clock"] == tick["takeRaster"]["clock"] and
                sample["ratio"] == tick["draw"]["ratio"], "Interval and draw disagree")
    clocks = [t["takeRaster"]["clock"] for t in submitted]
    advances = [b-a for a, b in zip(clocks, clocks[1:])]
    require(any(step > 0 for step in advances), "Frozen animation clock")
    area = sum(t["takeRaster"]["width"]*t["takeRaster"]["height"] for t in submitted)
    result.update(outputPixels=pixels, meanRasterFraction=area/(len(submitted)*math.prod(pixels)),
                  clockFirst=clocks[0], clockLast=clocks[-1], clockResets=sum(step < 0 for step in advances))
    return result


def analyze(rows, pace, expected, policy="native"):
    require(policy in SCALES, "Unknown replay policy")
    require(len(rows) >= 3 and len([row for row in rows if "complete" in row]) == 1 and
            "complete" in rows[-1], "Missing or mixed completion")
    require(all(row.get("trackingSource") == "macReplay" and row.get("window") is True and
                row.get("policy") == policy and not (row.keys() & {
                    "error", "synthetic", "trackingInterrupted", "trackingUnavailable", "incompleteTake",
                    "nativeFailure", "audioUnavailable", "soundProcessEnded", "macCamera", "AAC_MAC_TAKE"
                }) for row in rows), "Not a complete native replay")
    starts = [i for i, row in enumerate(rows) if row.get("takeStart") is True]
    require(len(starts) == 1 and rows[starts[0]]["expectedSeconds"] == expected,
            "Wrong expected take length or duplicate take")
    summary = rows[-1]["take"]
    for row in rows:
        if "environment" in row:
            env = row["environment"]
            require(env.get("LANDSCAPE_POLICY") == policy and "LANDSCAPE_FIXED" not in env,
                    "Conflicting launch controls")
    duration, start = summary["duration"], summary["sourceStart"]
    require(math.floor(duration + 0.5) == expected >= 3 and summary["measurementOnly"] is True and
            rows[starts[0]]["now"] <= start <= rows[-1]["now"] - duration + 1e-6 and
            summary["elapsed"] + 1e-6 >= duration, "Premature completion")
    require(summary["decoded"] == summary["paced"] + summary["skipped"] and
            summary["paced"] == summary["delivered"] >= 2 and summary["skipped"] >= 0,
            "Lost or fabricated camera samples")
    for key, total in (("sourceCadence", "decoded"), ("pacedCadence", "paced")):
        cadence = summary[key]
        require(cadence["intervals"] == summary[total] - 1 and cadence["spanMs"] > 0 and
                math.isclose(cadence["hz"], cadence["intervals"] * 1000 / cadence["spanMs"]),
                "Invalid " + key)
    require(summary["faceRequests"] >= summary["facesFound"] > 0 and
            summary["delivered"] >= summary["poses"] > 0 and
            summary["inferences"] >= summary["hands"] > 0 and summary["gestures"] >= 0 and
            summary["faceErrors"] == summary["handErrors"] == 0 and
            summary["nativeAudioFrames"] > 0, "Missing joint workload")
    for key in ("processing95", "face95Ms", "hand95Ms", "poseAge95Ms", "decode95Ms", "late95Ms"):
        require(math.isfinite(summary[key]) and summary[key] >= 0, "Missing or invalid " + key)
    samples = [row for row in rows[starts[0]:] if "gpu" in row and "fps" in row]
    require(len(samples) == rows[-1]["samples"] > 0, "Missing interval data")
    for key, name in (("frames", "sampledFrames"), ("litFrames", "litFrames"), ("audioFrames", "audioFrames")):
        require(sum(row[key] for row in samples) == summary[name] > 0, "Missing " + key)
    audio = 0
    for row in samples:
        mix = row["h34"]
        require(row["displayHz"] == 60 and scale(row["ratio"], policy) and row["handPolicy"] is True and
                row["arm"] == "both" and row["takeStarted"] is True and row["faults"] == 0 and
                mix["backend"] == "native" and mix["preset"] == "full" and mix["native"]["running"] and
                mix["native"]["sourceFrames"] > audio, "Interrupted graphics, tracking or audio")
        audio = mix["native"]["sourceFrames"]
    ticks, footer = join(pace)
    during = [tick for tick in ticks if start <= tick["requested"] < start + duration]
    modern = policy == "auto" or "takePolicy" in summary or "takePolicy" in rows[starts[0]] or any(
        "takeRaster" in t for t in ticks) or any("takeFrame" in s for s in samples)
    if modern:
        require(footer.get("complete") is True and rows[starts[0]]["takePolicy"] == summary["takePolicy"] == policy
                and sum("environment" in row for row in rows) == 1, "Missing policy or drain evidence")
    report = quality(ticks, during, samples, policy, modern)
    stamps = sorted(row["presented"] for row in ticks
                    if row["state"] == "shown" and start <= row["presented"] < start + duration)
    require(len(stamps) >= 2 and stamps[-1] > stamps[0], "No measured display intervals")
    intervals = sorted((right - left) * 1000 for left, right in zip(stamps, stamps[1:]))
    return {**report, "source": "macReplay", "measurementOnly": True, "seconds": duration,
            "sourceHz": summary["sourceCadence"]["hz"], "pacedHz": summary["pacedCadence"]["hz"],
            "paced": summary["paced"], "skipped": summary["skipped"], "poses": summary["poses"],
            "faceRequests": summary["faceRequests"], "inferences": summary["inferences"],
            "hands": summary["hands"], "gestures": summary["gestures"], "audioFrames": summary["audioFrames"],
            "processing95Ms": summary["processing95"], "face95Ms": summary["face95Ms"],
            "hand95Ms": summary["hand95Ms"], "decode95Ms": summary["decode95Ms"],
            "shown": len(stamps), "shownPerSourceSecond": len(stamps) / duration,
            "displayInterval95Ms": intervals[math.ceil(len(intervals) * 0.95) - 1],
            "gapsOver25Ms": sum(value > 25 for value in intervals),
            "headGapMs": (stamps[0] - start) * 1000, "tailGapMs": (start + duration - stamps[-1]) * 1000,
            "unresolvedSubmissions": sum(tick["state"] == "unresolved" for tick in during)}


def read(directory, expected, policy):
    with (directory / "metrics.jsonl").open() as metrics, (directory / "pace.jsonl").open() as trace:
        rows = [json.loads(line) for line in metrics]
        return analyze(rows, map(json.loads, trace), expected, policy), rows


def controls(rows):
    launch = next(r for r in rows if "macLaunch" in r)
    host = launch["macLaunch"]
    summary = rows[-1]["take"]
    require(all(row["pixels"] == host["nativePixels"] for row in rows if "gpu" in row and "fps" in row),
            "Unmatched launch and sampled panel")
    return ([host[k] for k in ("model", "cpu", "os", "processors", "memory", "nativePixels",
                               "maximumFramesPerSecond")], host.get("mode"),
            {k: v for k, v in launch["environment"].items() if k != "LANDSCAPE_POLICY"},
            [summary[k] for k in ("duration", "decoded", "size", "nominalHz", "sourceCadence")],
            rows[-1]["complete"])


def compare(directory, expected, policy, against):
    result, rows = read(directory, expected, policy)
    if against is None:
        return result
    require(policy == "auto", "Comparison requires an adaptive run")
    baseline, prior = read(against, expected, "native")
    require(controls(prior) == controls(rows), "Unmatched launch, panel, host or source properties")
    keys = ("shownPerSourceSecond", "displayInterval95Ms", "gapsOver25Ms", "skippedDraws",
            "cpu95Ms", "gpu95Ms", "hands", "gestures", "poses", "audioFrames", "skipped")
    return {"native": baseline, "auto": result,
            "autoMinusNative": {key: result[key] - baseline[key] for key in keys}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("seconds", type=int)
    parser.add_argument("--policy", choices=SCALES, default="native")
    parser.add_argument("--against", type=Path)
    args = parser.parse_args()
    try:
        result = compare(args.directory, args.seconds, args.policy, args.against)
        print(json.dumps(result, allow_nan=False))
    except (ValueError, KeyError, TypeError, IndexError, OSError, ZeroDivisionError, OverflowError, StopIteration, AttributeError):
        sys.exit("Invalid, incomplete or mismatched replay evidence")
