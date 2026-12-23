import json
import math
import unittest

from pace import join, summarize, variants


def capture(times, states=None, order=None):
    ticks, gpu, display = [], [], []
    for n, presented in enumerate(times):
        requested = 10000 + n / 60
        target = requested + 1 / 60
        started = requested + 0.001
        state = (states or {}).get(n, "submitted")
        tick = dict(tick=n, run=1, name="first", version=1, hz=60, latency=1, requested=requested,
                    afterInput=requested, target=target, deadline=requested + 0.01, activating=False, state=state)
        ticks.append(tick)
        if state in ("drawing", "scene", "plan", "surface", "drawable"):
            continue
        tick["dispatched"] = requested + 0.0005
        if state != "submitted":
            continue
        tick["draw"] = dict(frame=n + 1, ratio=1, dispatchMs=(started - requested) * 1000,
                            committed=started + 0.002, returned=started + 0.003, eyeMs=requested * 1000 - 70)
        gpu.append(dict(began=started, gpuStart=started + 0.003, gpuMs=6))
        if presented is not None:
            display.append(dict(began=started, presented=10000 + presented if presented else 0))
    if order:
        display = [display[i] for i in order]
    gpu.reverse()
    for i, event in enumerate(gpu):
        event["completion"] = i + 1
    for i, event in enumerate(display):
        event["delivery"] = i + 1
    return ticks + gpu + display + [dict(ticks=len(ticks), gpu=len(gpu), deliveries=len(display), dropped=0, faults=0)]


def drained_capture():
    rows = capture([0.017, 0.034, 0.051, 0, 0.085], order=[1, 0, 4, 3, 2])
    for tick in rows[:5]:
        tick["reportEnd"] = tick["draw"]["returned"] + 0.001
    rows[-1].update(captureEnd=10000.068, drainEnd=10000.1, gpuAtEnd=0, deliveriesAtEnd=2,
                    submittedAtEnd=4, submitted=5, completed=5, drawables=5, pendingReports=0,
                    invalidPresentations=0, timedOut=False, complete=True)
    return rows


class PaceTests(unittest.TestCase):
    def test_last_three_callbacks_preserve_actual_display_time_and_skip(self):
        ticks, footer = join(drained_capture())
        report = summarize(ticks, footer)
        self.assertEqual(report["counts"], {"shown": 4, "skipped": 1})
        self.assertEqual(report["missing"], {"completion": [], "delivery": []})
        self.assertEqual(report["afterCapture"], dict(committed=[4], gpuEnd=[4], presented=[4],
                                                       completionCallback=[0, 1, 2, 3, 4], deliveryCallback=[2, 3, 4]))

    def test_drained_footer_cannot_hide_missing_or_invalid_evidence(self):
        join(drained_capture())
        for loss in ("gpu", "delivery", "threeDeliveries", "report", "pending", "timeout", "invalidTime",
                     "unsuccessful", "excessCallbacks", "invalidBoundary", "outstandingGPU"):
            rows = drained_capture()
            footer = rows[-1]
            if loss == "gpu":
                rows.pop(9)
                footer.update(gpu=4, completed=4, submitted=4)
            elif loss in ("delivery", "threeDeliveries"):
                count = 1 if loss == "delivery" else 3
                del rows[-1-count:-1]
                footer["deliveries"] -= count
            elif loss == "report":
                del rows[4]["reportEnd"]
            elif loss == "pending":
                footer["pendingReports"] = 1
            elif loss == "timeout":
                footer["timedOut"] = True
            elif loss == "invalidTime":
                footer["invalidPresentations"] = 1
            elif loss == "unsuccessful":
                footer["complete"] = False
            elif loss == "excessCallbacks":
                footer["deliveriesAtEnd"] = 6
            elif loss == "invalidBoundary":
                footer["drainEnd"] = footer["captureEnd"] - 1
            else:
                footer["submitted"] += 1
            with self.subTest(loss=loss), self.assertRaises(ValueError):
                join(rows)

    def test_offscreen_gpu_work_needs_no_presentation(self):
        rows = drained_capture()
        rows.insert(10, dict(completion=6, began=10000.073, gpuStart=10000.074, gpuMs=5, offscreen=True))
        rows[-1].update(submitted=6, completed=6, gpu=6)
        report = summarize(*join(rows))
        self.assertEqual(report["capture"]["gpu"], 6)
        self.assertEqual(report["counts"], {"shown": 4, "skipped": 1})
        rows = drained_capture()
        rows[5]["offscreen"] = True
        with self.assertRaises(ValueError):
            join(rows)

    def test_refusals_and_busy_reports_do_not_require_callbacks(self):
        rows = capture([0.017, None, None, None, 0.085], {1: "drawing", 2: "busy", 3: "scene"})
        for tick in rows[:5]:
            if "dispatched" in tick:
                tick["reportEnd"] = tick["dispatched"] + 0.005
        rows[-1].update(captureEnd=10000.09, drainEnd=10000.091, gpuAtEnd=2, deliveriesAtEnd=2,
                        submittedAtEnd=2, submitted=2, completed=2, drawables=2, pendingReports=0,
                        invalidPresentations=0, timedOut=False, complete=True)
        report = summarize(*join(rows))
        self.assertEqual(report["counts"], {"shown": 2, "drawing": 1, "busy": 1, "scene": 1})
        self.assertFalse(any(report["afterCapture"].values()))

    def test_equal_interval_and_skip_totals_do_not_identify_the_skipped_frame(self):
        outcomes = []
        for times in ([0.017, 0, 0.052, 0.069], [0.017, 0.052, 0, 0.069]):
            rows = capture(times, order=[3, 1, 0, 2])
            ticks, footer = join(map(json.loads, map(json.dumps, rows)))
            report = summarize(ticks, footer)
            outcomes.append(([t["tick"] for t in ticks if t["state"] == "skipped"], report))
            self.assertEqual(ticks[0]["completion"], 4)
            self.assertEqual(ticks[0]["delivery"], 3)
            self.assertEqual(report["lateOver25ms"], 1)
            self.assertEqual(report["firstAfterTarget"]["skipped"], {"throughGPUByTarget": 1})
        (skip_a, a), (skip_b, b) = outcomes
        self.assertEqual(a["counts"], b["counts"])
        self.assertEqual(a["gaps"][0]["intervalMs"], b["gaps"][0]["intervalMs"])
        self.assertEqual((skip_a, skip_b), ([1], [2]))
        self.assertEqual([x["tick"] for x in a["gaps"][0]["between"]], [1])
        self.assertEqual(b["gaps"][0]["between"], [])

    def test_only_exact_began_matches(self):
        rows = capture([0.017, 0.034])
        join(json.loads(json.dumps(rows)))
        rows[2]["began"] = math.nextafter(rows[2]["began"], math.inf)
        with self.assertRaisesRegex(ValueError, "Wrong draw"):
            join(rows)

    def test_missed_callbacks_busy_and_tail_are_not_skips(self):
        rows = capture([0.017, None, None, None, 0.085, None, None],
                       {1: "drawing", 2: "busy", 3: "scene", 6: "pending"})
        rows[0]["draw"]["returned"] = rows[0]["requested"] + 0.025
        ticks, footer = join(rows)
        report = summarize(ticks, footer)
        gap = report["gaps"][0]
        self.assertEqual([t["state"] for t in gap["between"]], ["drawing", "busy", "scene"])
        self.assertEqual(gap["between"][0]["blockedBy"], 0)
        self.assertEqual(report["missing"]["delivery"], [5])
        self.assertEqual(report["counts"]["skipped"], 0)
        self.assertEqual(report["counts"]["pending"], 1)

    def test_change_on_actual_draw_and_refresh_within_visit(self):
        rows = capture([0.017, 0, 0.051, 0.068])
        rows[1]["draw"]["ratio"] = 0.92
        rows[1]["version"] = 2
        rows[2]["version"] = 2
        rows[6]["gpuMs"] = 17
        ticks, footer = join(rows)
        report = summarize(ticks, footer)
        self.assertEqual(report["firstAfterTarget"]["skipped"], {"gpuEnd": 1})
        gap = report["gaps"][0]
        self.assertFalse(gap["crossRun"])
        self.assertEqual(gap["between"][0]["ratioFrom"], 1)
        self.assertEqual(gap["current"]["ratioFrom"], 0.92)
        self.assertNotIn("ratioFrom", ticks[3])
        self.assertEqual(report["runs"][1]["shownRatios"], {1: 3})

    def test_strict_threshold_and_cross_run(self):
        rows = capture([0.017, 0.042, 0.068])
        rows[7]["presented"] = rows[6]["presented"] + 0.025
        rows[2].update(run=2, name="second")
        report = summarize(*join(rows))
        self.assertEqual(report["lateOver25ms"], 1)
        self.assertTrue(report["gaps"][0]["crossRun"])
        self.assertEqual(report["runs"][2]["earlyLate"], 1)

    def test_tied_stamps_and_reversed_display_order_do_not_claim_an_intervening_draw(self):
        report = summarize(*join(capture([0.05, 0.05, 0.084])))
        self.assertEqual(report["intervals"], 1)
        self.assertEqual(report["tiedTicks"], [0, 1])
        self.assertIsNone(report["gaps"][0]["between"])
        report = summarize(*join(capture([0.1, 0.06])))
        self.assertEqual(report["gaps"][0]["previous"]["tick"], 1)
        self.assertIsNone(report["gaps"][0]["between"])

    def test_gpu_clock_order_and_missing_feedback_are_explicit(self):
        rows = capture([0.017, 0, 0.051])
        rows[5]["gpuStart"] = rows[0]["requested"]
        rows.pop(3)
        for i in range(2):
            rows[3 + i]["completion"] = i + 1
        rows[-1]["gpu"] = 2
        report = summarize(*join(rows))
        self.assertEqual(report["missing"]["completion"], [2])
        self.assertEqual(report["firstAfterTarget"]["shown"], {"noGPUFeedback": 1, "checkClocks": 1})

    def test_duplicate_loss_fault_and_truncation_are_rejected(self):
        for error in ("duplicate", "lost", "dropped", "faults", "truncated"):
            rows = capture([0.017, 0.034])
            if error == "duplicate":
                rows[5] = dict(rows[4], delivery=2)
            elif error == "lost":
                rows[2]["completion"] = 3
            elif error == "truncated":
                rows.pop()
            else:
                rows[-1][error] = 1
            with self.subTest(error=error), self.assertRaises(ValueError):
                join(rows)

    def test_variants_only_override_capture_and_per_visit_lead(self):
        settings = dict(LANDSCAPE_LIST="first,second,first", LANDSCAPE_ARMS="both", LANDSCAPE_POLICY="auto")
        pair = variants(settings)
        for name, leads in (("control", "1,1,1"), ("variant", "2,2,2")):
            self.assertEqual(pair[name], {"LANDSCAPE_PACE": "1", "LANDSCAPE_LEADS": leads})
        with self.assertRaises(ValueError):
            variants(dict(settings, LANDSCAPE_ARMS=""))


if __name__ == "__main__":
    unittest.main()
