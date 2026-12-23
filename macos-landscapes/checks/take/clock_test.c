#include "MacTakeClock.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static MacTakeLoad work(long count) {
    return (MacTakeLoad){.delivered=count, .faces=1, .poses=count, .inferences=1, .hands=1,
                         .samples=1, .frames=1, .litFrames=1, .audioFrames=1};
}

static MacTakeClock begin(double duration, double expected) {
    MacTakeClock c;
    assert(MacTakeBegin(&c, duration, expected, 0.5 / 60000));
    return c;
}

static MacTakeClock play(int count, double period, double service, int stallAt, double extra) {
    double duration = count * period;
    MacTakeClock c = begin(duration, round(duration));
    double now = 73421.25;
    double start = now;
    int next = 0;
    int consumed = 0;
    int events = 0;
    long paced = 0;
    while (!c.finished) {
        assert(++events <= count * 4 + 3);
        assert(!MacTakeMeasured(c, work(paced)));
        MacTakeAction a = MacTakeAdvance(&c, now);
        assert(!c.failed);
        assert(a.read + a.pace + a.skip + (a.delay > 0) + a.finish == 1);
        if (a.read) {
            if (next < count) {
                assert(MacTakeAppend(&c, next * period, period));
                next++;
            } else {
                assert(MacTakeEnd(&c, true));
                assert(!MacTakeMeasured(c, work(paced)));
            }
        } else if (a.delay > 0) {
            assert(fabs(a.due - now - a.delay) < 1e-9);
            now = a.due;
        } else if (a.pace || a.skip) {
            double due = start + consumed * period;
            double expires = start + (consumed + 1) * period;
            assert(fabs(a.due - due) < 1e-9);
            assert(now >= due);
            assert(a.pace == (now < expires));
            if (a.pace) {
                paced++;
                now += service;
                if (consumed == stallAt) now += extra;
            }
            consumed++;
        } else {
            assert(c.eof && consumed == count && now >= start + duration);
        }
        assert(MacTakeBuffered(&c) == next - consumed);
        assert(MacTakeBuffered(&c) >= 0 && MacTakeBuffered(&c) <= 2);
    }
    assert(c.decoded == count && c.paced == paced && c.skipped == count - paced);
    assert(MacTakeMeasured(c, work(paced)) == (paced >= 2));
    return c;
}

static void invalid(void) {
    MacTakeClock c;
    assert(!MacTakeBegin(&c, NAN, 44, 1e-6));
    assert(!MacTakeBegin(&c, 44, INFINITY, 1e-6));
    assert(!MacTakeBegin(&c, 44, 44, 0));
    assert(!MacTakeBegin(&c, 44, 44, NAN));
    assert(!MacTakeBegin(&c, 43.49, 44, 1e-6));
    assert(!MacTakeBegin(&c, 44.50, 44, 1e-6));
    assert(!MacTakeBegin(&c, 2, 2, 1e-6));
    c = begin(43.5, 44);
    assert(!MacTakeEnd(&c, true));
    c = begin(44.49, 44);
    assert(MacTakeAppend(&c, 0, 44.49));
    assert(!MacTakeEnd(&c, true));
    c = begin(44,44);
    assert(!MacTakeAppend(&c, 1, 0.03));
    c = begin(44,44);
    assert(!MacTakeAppend(&c, -1, 0.03));
    c = begin(44,44);
    assert(!MacTakeAppend(&c, NAN, 0.03));
    c = begin(44,44);
    assert(!MacTakeAppend(&c, 0, 0));
    c = begin(44,44);
    assert(!MacTakeAppend(&c, 0, INFINITY));
    c = begin(44,44);
    assert(MacTakeAppend(&c, 0, 0.03));
    assert(!MacTakeAppend(&c, 0, 0.03));
    c = begin(44,44);
    assert(MacTakeAppend(&c, 0, 0.03));
    assert(MacTakeAppend(&c, 0.03, 0.03));
    assert(!MacTakeEnd(&c, true));
    assert(!MacTakeAdvance(&c, 5).finish);
    c = begin(44,44);
    assert(MacTakeAppend(&c, 0, 0.03));
    assert(MacTakeAppend(&c, 0.03, 0.03));
    assert(MacTakeAdvance(&c, 10).pace);
    assert(!MacTakeAppend(&c, 0.02, 0.03));
    c = begin(3,3);
    assert(MacTakeAppend(&c, 0, 1));
    assert(MacTakeAppend(&c, 1, 2));
    assert(!MacTakeEnd(&c, false));
    assert(!MacTakeEnd(&c, true));
    c = begin(3,3);
    assert(MacTakeAppend(&c, 0, 1));
    assert(!MacTakeAppend(&c, 1, 2.1));
    c = begin(3,3);
    assert(MacTakeAppend(&c, 0, 1));
    assert(MacTakeAppend(&c, 1, 2));
    assert(!MacTakeAppend(&c, 2, 1));
    c = begin(3,3);
    assert(MacTakeAdvance(&c, 1).read);
    assert(!MacTakeAdvance(&c, 0.8).read && c.failed);
    c = begin(3,3);
    assert(!MacTakeAdvance(&c, INFINITY).read && c.failed);
}

static void variable(void) {
    MacTakeClock c = begin(3, 3);
    assert(MacTakeAppend(&c, 0, 0.021));
    assert(MacTakeAppend(&c, 0.021, 0.046));
    assert(MacTakeAdvance(&c, 700).pace);
    assert(MacTakeAppend(&c, 0.067, 0.040));
    assert(MacTakeAdvance(&c, 700.010).delay > 0);
    assert(MacTakeAdvance(&c, 700.067).skip);
    assert(MacTakeAppend(&c, 0.107, 2.893));
    assert(MacTakeAdvance(&c, 700.067).pace);
    assert(MacTakeEnd(&c, true));
    assert(!MacTakeMeasured(c, work(2)));
    assert(MacTakeAdvance(&c, 700.107).pace);
    assert(!MacTakeMeasured(c, work(3)));
    assert(MacTakeAdvance(&c, 702.999).delay > 0);
    assert(MacTakeAdvance(&c, 703).finish);
    assert(MacTakeMeasured(c, work(3)));
    assert(!MacTakeAdvance(&c, 703).finish);
    assert(!MacTakeMeasured(c, work(3)));
}

static void evidence(MacTakeClock c) {
    MacTakeLoad ok = work(c.paced);
    assert(MacTakeMeasured(c, ok));
    MacTakeLoad missing = ok;
    missing.delivered--;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.delivered++;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.faces = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.faceErrors++;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.poses = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.errors++;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.hands = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.inferences = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.samples = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.frames = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.litFrames = 0;
    assert(!MacTakeMeasured(c, missing));
    missing = ok;
    missing.audioFrames = 0;
    assert(!MacTakeMeasured(c, missing));
    assert(!MacTakeMeasured(c, (MacTakeLoad){.samples=50, .frames=2640}));
    ok.gestures = 7;
    assert(MacTakeMeasured(c, ok));
}

int main(void) {
    invalid();
    variable();
    MacTakeClock regular = play(1320, 1.0/30, 0.005, -1, 0);
    assert(regular.skipped == 0);
    evidence(regular);
    MacTakeClock fractional = play(1320, 1001.0/30000, 0.010, -1, 0);
    assert(fractional.skipped == 0);
    MacTakeClock stalled = play(1320, 1.0/30, 0.002, 17, 0.150);
    assert(stalled.skipped == 3);
    MacTakeClock slow = play(1320, 1.0/30, 0.050, -1, 0);
    assert(slow.skipped > 0 && slow.paced < regular.paced);
    MacTakeClock early = play(1320, 1.0/30, 0, 0, 45);
    assert(!MacTakeMeasured(early, work(early.paced)));
    long total = 0;
    clock_t start = clock();
    for (int i = 0; i < 3000; ++i) {
        MacTakeClock run = play(1320, 1.0/30, (i % 91) * 0.001, 37, 0.081);
        total += run.paced;
    }
    double seconds = (double)(clock() - start) / CLOCKS_PER_SEC;
    printf("{\"normalPaced\":%ld,\"fractionalPaced\":%ld,\"stallSkipped\":%ld,\"slowPaced\":%ld,\"slowSkipped\":%ld,\"stressDecoded\":3960000,\"stressPaced\":%ld,\"stressCpuSeconds\":%.8f,\"clockBytes\":%zu,\"maxLookahead\":2}\n",
        regular.paced, fractional.paced, stalled.skipped, slow.paced, slow.skipped, total, seconds, sizeof(MacTakeClock));
}
