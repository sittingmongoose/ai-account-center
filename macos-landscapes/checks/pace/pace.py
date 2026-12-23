import argparse
import json
import math
import sys
from bisect import bisect_right
from collections import Counter


def require(valid, reason):
    if not valid:
        raise ValueError(reason)


def variants(settings):
    arms = [arm for arm in settings.get("LANDSCAPE_ARMS", "").split(",") if arm]
    visits = [name for name in settings.get("LANDSCAPE_LIST", "").split(",") if name]
    require(visits and arms and all(arm == "both" for arm in arms),
            "Use the same benchmark list with camera and hands enabled for every leg")
    return {key: {"LANDSCAPE_PACE": "1", "LANDSCAPE_LEADS": ",".join([lead] * len(visits))}
            for key, lead in (("control", "1"), ("variant", "2"))}


def milestone(tick):
    if "completion" not in tick:
        return "noGPUFeedback"
    if not (tick["draw"]["committed"] <= tick["gpuStart"] <= tick["gpuEnd"]) or (
            tick.get("presented") and tick["gpuEnd"] > tick["presented"]):
        return "checkClocks"
    for key in ("requested", "afterInput", "dispatched", "began", "committed", "gpuStart", "gpuEnd"):
        stamp = tick["draw"]["committed"] if key == "committed" else tick[key]
        if stamp > tick["target"]:
            return key
    return "throughGPUByTarget"


def join(records):
    ticks, requested, submitted = [], [], []
    counts = Counter()
    offscreen = 0
    footer = None
    previous = None
    for row in records:
        require(footer is None, "Unexpected data after the footer")
        if "tick" in row:
            require(row["tick"] == len(ticks) and not counts, "Missing or misplaced update")
            require(not ticks or row["requested"] >= ticks[-1]["requested"], "Callback order changed")
            ticks.append(row)
            if row["state"] == "drawing":
                require(previous is not None, "No blocking draw")
                row["blockedBy"] = previous
            if "dispatched" in row:
                previous = row["tick"]
            if row["state"] == "submitted":
                require(not requested or row["requested"] > requested[-1], "Ambiguous draw key")
                requested.append(row["requested"])
                submitted.append(row)
            continue
        if "ticks" in row:
            footer = row
            continue
        kind = "completion" if "completion" in row else "delivery"
        counts[kind] += 1
        require(row[kind] == counts[kind], "Lost or repeated " + kind)
        start = row["began"]
        if kind == "completion" and row.get("offscreen") is True:
            require(0 < start <= row["gpuStart"] and math.isfinite(row["gpuStart"]) and
                    0 <= row["gpuMs"] < math.inf, "Invalid offscreen feedback")
            offscreen += 1
            continue
        index = bisect_right(requested, start) - 1
        require(index >= 0, "Unmatched " + kind)
        tick = submitted[index]
        draw = tick["draw"]
        require(tick["dispatched"] <= start <= draw["committed"] and
                (start - tick["requested"]) * 1000 == draw["dispatchMs"] and
                tick.get("began", start) == start, "Wrong draw for " + kind)
        require(kind not in tick, "Duplicate " + kind)
        tick.update(row)
    require(footer and footer["ticks"] == len(ticks) and footer["gpu"] == counts["completion"]
            and footer["deliveries"] == counts["delivery"] and not footer["faults"]
            and not footer["dropped"], "Incomplete capture or Metal faults")
    require(submitted and counts["delivery"] and counts["completion"], "No frame evidence")
    if "captureEnd" in footer or "complete" in footer or offscreen:
        require(footer["complete"] is True and footer["timedOut"] is False and
                footer["pendingReports"] == footer["invalidPresentations"] == 0 and
                footer["submitted"] == footer["completed"] == footer["gpu"] and
                footer["gpu"] - offscreen == len(submitted) == footer["drawables"] == footer["deliveries"],
                "Incomplete presentation drain")
        require(0 < footer["captureEnd"] <= footer["drainEnd"] < math.inf and
                0 <= footer["gpuAtEnd"] <= footer["submittedAtEnd"] <= footer["submitted"] and
                0 <= footer["deliveriesAtEnd"] <= min(footer["deliveries"], footer["submittedAtEnd"]),
                "Invalid capture boundary")
        require(all(t["state"] != "pending" and ("dispatched" not in t or "reportEnd" in t) for t in ticks),
                "Missing draw report")
        require(all(0 < t["gpuStart"] < math.inf and 0 <= t["gpuMs"] < math.inf and
                    0 <= t["presented"] < math.inf for t in submitted), "Invalid callback timing")
    last_ratio = None
    for tick in submitted:
        draw = tick["draw"]
        ratio = draw["ratio"]
        if last_ratio is not None and ratio != last_ratio:
            tick["ratioFrom"] = last_ratio
        last_ratio = ratio
        if "completion" in tick:
            tick["gpuEnd"] = tick["gpuStart"] + tick["gpuMs"] / 1000
        if "delivery" in tick:
            tick["state"] = "shown" if tick["presented"] > 0 else "skipped"
        else:
            tick["state"] = "unresolved"
        tick["firstAfterTarget"] = milestone(tick)
    return ticks, footer


def evidence(tick):
    fields = ("tick", "state", "blockedBy", "activating", "run", "version", "ratioFrom", "latency", "firstAfterTarget")
    result = {k: tick[k] for k in fields if k in tick}
    result["ratio"] = tick.get("draw", {}).get("ratio")
    target = tick["target"]
    times = {**tick, **tick.get("draw", {})}
    if "submittedSlackMs" in times:
        times["renderReturned"] = tick["deadline"] - times["submittedSlackMs"] / 1000
    keys = ("requested", "afterInput", "dispatched", "began", "committed", "renderReturned", "returned",
            "reportEnd", "deadline", "gpuStart", "gpuEnd", "presented")
    result["msFromTarget"] = {k: round(1000 * (times[k] - target), 4) for k in keys if times.get(k)}
    if tick.get("presented") and "eyeMs" in times:
        result["eyeToScreenMs"] = tick["presented"] * 1000 - times["eyeMs"]
    return result


def summarize(ticks, footer):
    shown = sorted((t for t in ticks if t["state"] == "shown"), key=lambda t: t["presented"])
    require(len(shown) >= 2, "Need at least two presentations")
    runs, gaps = {}, []
    stages = {key: Counter() for key in ("shown", "skipped", "unresolved")}
    missing = {k: [] for k in ("completion", "delivery")}
    for tick in ticks:
        if tick["run"] not in runs:
            runs[tick["run"]] = {"name": tick["name"], "counts": Counter(), "shownRatios": Counter(),
                                 "late": 0, "earlyLate": 0, "intervals": 0, "latencies": set(), "hz": set()}
        run = runs[tick["run"]]
        run["counts"][tick["state"]] += 1
        run["latencies"].add(tick["latency"])
        run["hz"].add(tick["hz"])
        if tick["state"] == "shown":
            run["shownRatios"][tick["draw"]["ratio"]] += 1
        if tick.get("draw", {}).get("frame") is not None:
            stages[tick["state"]][tick["firstAfterTarget"]] += 1
            for key in missing:
                if key not in tick:
                    missing[key].append(tick["tick"])
    first, tied = {}, set()
    for left, right in zip(shown, shown[1:]):
        if left["presented"] == right["presented"]:
            tied.update((left["tick"], right["tick"]))
    for tick in shown:
        first.setdefault(tick["run"], tick["presented"])
    for previous, current in zip(shown, shown[1:]):
        if current["presented"] == previous["presented"]:
            continue
        run = runs[current["run"]]
        run["intervals"] += 1
        if current["presented"] <= previous["presented"] + 0.025:
            continue
        run["late"] += 1
        early = current["presented"] - first[current["run"]] < 2
        run["earlyLate"] += int(early)
        a, b = previous["tick"], current["tick"]
        between = ticks[a + 1:b]
        ordered = a < b and a not in tied and b not in tied and all(t["state"] != "shown" for t in between)
        gaps.append({"intervalMs": (current["presented"] - previous["presented"]) * 1000,
                     "callbackDeltaMs": (current["requested"] - previous["requested"]) * 1000,
                     "targetDeltaMs": (current["target"] - previous["target"]) * 1000,
                     "crossRun": previous["run"] != current["run"], "firstTwoSeconds": early,
                     "previous": evidence(previous), "current": evidence(current),
                     "between": [evidence(t) for t in between] if ordered else None})
    for run in runs.values():
        for key in ("latencies", "hz"):
            run[key] = sorted(run[key])
    report = {"capture": footer, "counts": Counter(t["state"] for t in ticks), "missing": missing,
              "firstAfterTarget": stages, "runs": runs, "tiedTicks": sorted(tied),
              "intervals": sum(run["intervals"] for run in runs.values()), "lateOver25ms": len(gaps), "gaps": gaps}
    if "captureEnd" in footer:
        end = footer["captureEnd"]
        report["afterCapture"] = {
            "committed": [t["tick"] for t in ticks if t.get("draw", {}).get("committed", 0) > end],
            "gpuEnd": [t["tick"] for t in ticks if t.get("gpuEnd", 0) > end],
            "presented": [t["tick"] for t in ticks if t.get("presented", 0) > end],
            "completionCallback": [t["tick"] for t in ticks if t.get("completion", 0) > footer["gpuAtEnd"]],
            "deliveryCallback": [t["tick"] for t in ticks if t.get("delivery", 0) > footer["deliveriesAtEnd"]],
        }
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("input")
    parser.add_argument("--joined")
    parser.add_argument("--variants", action="store_true")
    args = parser.parse_args()
    with open(args.input, encoding="utf-8") as source:
        if args.variants:
            print(json.dumps(variants(json.load(source))))
            return
        ticks, footer = join(json.loads(line) for line in source)
    summary = summarize(ticks, footer)
    if args.joined:
        with open(args.joined, "x", encoding="utf-8") as output:
            for tick in ticks:
                print(json.dumps(tick, allow_nan=False), file=output)
    print(json.dumps(summary, allow_nan=False))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, OSError) as error:
        sys.exit(str(error))
