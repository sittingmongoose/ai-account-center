#pragma once
#include <stdbool.h>
#include <math.h>

typedef struct {
    double duration, tick, origin, lastNow, lastEnd, current, next;
    long decoded, paced, skipped;
    bool started, eof, finished, failed;
} MacTakeClock;

typedef struct {
    double due, delay;
    bool read, pace, skip, finish;
} MacTakeAction;

typedef struct {
    long delivered, faces, faceErrors, poses, inferences, errors, hands, gestures;
    long samples, frames, litFrames, audioFrames;
} MacTakeLoad;

static inline bool MacTakeBegin(MacTakeClock *clock, double duration, double expected, double tick) {
    *clock = (MacTakeClock){0};
    clock->failed = !isfinite(duration) || !isfinite(expected) || expected < 3 ||
        round(duration) != expected || !isfinite(tick) || tick <= 0 || tick >= duration;
    clock->duration = duration;
    clock->tick = tick;
    return !clock->failed;
}

static inline long MacTakeBuffered(const MacTakeClock *clock) {
    return clock->decoded - clock->paced - clock->skipped;
}

static inline bool MacTakeAppend(MacTakeClock *clock, double pts, double length) {
    long buffered = MacTakeBuffered(clock);
    double end = pts + length;
    if (clock->failed || clock->eof || buffered >= 2 ||
        !isfinite(pts) || pts < 0 || pts >= clock->duration ||
        !isfinite(end) || end <= pts || end > clock->duration + clock->tick ||
        (clock->decoded == 0 ? pts > clock->tick : pts <= clock->current)) {
        clock->failed = true;
        return false;
    }
    if (buffered == 0) clock->current = pts;
    else clock->next = pts;
    clock->decoded++;
    clock->lastEnd = end;
    return true;
}

static inline bool MacTakeEnd(MacTakeClock *clock, bool completed) {
    if (clock->failed || !completed || clock->eof || clock->decoded < 2 ||
        fabs(clock->duration - clock->lastEnd) > clock->tick) {
        clock->failed = true;
        return false;
    }
    clock->eof = true;
    return true;
}

static inline MacTakeAction MacTakeAdvance(MacTakeClock *clock, double now) {
    MacTakeAction action = {0};
    long buffered = MacTakeBuffered(clock);
    if (clock->failed || clock->finished || !isfinite(now) || now < clock->lastNow) {
        clock->failed = true;
        return action;
    }
    clock->lastNow = now;
    if (!clock->eof && buffered < 2) {
        action.read = true;
        return action;
    }
    if (!clock->started) {
        clock->started = true;
        clock->origin = now - clock->current;
    }
    action.due = clock->origin + (buffered ? clock->current : clock->duration);
    if (now < action.due) {
        action.delay = action.due - now;
    } else if (buffered == 0) {
        clock->finished = true;
        action.finish = true;
    } else {
        double expires = clock->origin + (buffered == 2 ? clock->next : clock->duration);
        if (now >= expires) {
            action.skip = true;
            clock->skipped++;
        } else {
            action.pace = true;
            clock->paced++;
        }
        clock->current = clock->next;
    }
    return action;
}

static inline bool MacTakeMeasured(MacTakeClock clock, MacTakeLoad load) {
    return !clock.failed && clock.started && clock.eof && clock.finished &&
        MacTakeBuffered(&clock) == 0 && clock.paced >= 2 && load.delivered == clock.paced &&
        load.faces > 0 && load.faceErrors == 0 && load.poses > 0 &&
        load.inferences > 0 && load.errors == 0 && load.hands > 0 &&
        load.samples > 0 && load.frames > 0 && load.litFrames > 0 && load.audioFrames > 0;
}
