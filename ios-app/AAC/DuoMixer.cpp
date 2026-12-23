#include "DuoMixer.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <new>

namespace {
constexpr int rate = 44100;
constexpr int width = 16;
constexpr int quantum = 256;
constexpr int queueSize = 512;
constexpr int markerCount = 256;
constexpr int reelCount = 17;
constexpr int busCount = 12;
constexpr int voiceCount = 32;
constexpr int tapCount = 11026;
constexpr double pi = 3.14159265358979323846;
enum Operation { begin = 1, fade, play, move, cancel, room, sweep, removeBus, mute };
enum Channel { effects = 0, field, music };
static_assert(std::atomic<uint64_t>::is_always_lock_free);
static_assert(std::atomic<uint32_t>::is_always_lock_free);

uint64_t frame(double time) { return static_cast<uint64_t>(time * rate + .5); }
float coefficient(double seconds) { return seconds <= 0 ? 1 : static_cast<float>(-std::expm1(-1 / (seconds * rate))); }
int panIndex(float x) { return std::clamp(static_cast<int>((x + 1) * 1024 + .5f), 0, 2048); }

struct Ramp {
    float value = 0, target = 0, factor = 1;

    void set(float next, double seconds) {
        target = next;
        factor = coefficient(seconds);
        if (seconds <= 0) value = next;
    }

    void setFactor(float next, float k) {
        target = next;
        factor = k;
    }

    void skip(uint32_t count) {
        if (target == value) return;
        value = target + (value - target) * std::pow(1.f - factor, static_cast<float>(count));
        if (std::abs(value - target) < 1e-7f) value = target;
    }

    bool settled() const {
        if (value == target) return true;
        Ramp probe = *this;
        return probe.step() == value;
    }

    float step() {
        value += (target - value) * factor;
        if (std::abs(value - target) < 1e-7f) value = target;
        return value;
    }

    bool farFromTarget() const {
        return factor <= .005f && std::abs(value - target) >= 1e-5f;
    }

    void fill(float * __restrict__ out, uint32_t count) {
        float v = value;
        const float t = target, k = factor;
        if (farFromTarget()) {
            for (uint32_t i = 0; i < count; ++i) {
                v += (t - v) * k;
                out[i] = v;
            }
        } else {
            for (uint32_t i = 0; i < count; ++i) {
                v += (t - v) * k;
                if (std::abs(v - t) < 1e-7f) v = t;
                out[i] = v;
            }
        }
        value = v;
    }

    static void fillPair(Ramp &a, Ramp &b, float * __restrict__ outA, float * __restrict__ outB, uint32_t count) {
        if (a.farFromTarget() && b.farFromTarget()) {
            float va = a.value, vb = b.value;
            const float ta = a.target, tb = b.target;
            const float ka = a.factor, kb = b.factor;
            for (uint32_t i = 0; i < count; ++i) {
                va += (ta - va) * ka;
                vb += (tb - vb) * kb;
                outA[i] = va;
                outB[i] = vb;
            }
            a.value = va;
            b.value = vb;
        } else {
            float va = a.value, vb = b.value;
            const float ta = a.target, tb = b.target;
            const float ka = a.factor, kb = b.factor;
            for (uint32_t i = 0; i < count; ++i) {
                va += (ta - va) * ka;
                if (std::abs(va - ta) < 1e-7f) va = ta;
                vb += (tb - vb) * kb;
                if (std::abs(vb - tb) < 1e-7f) vb = tb;
                outA[i] = va;
                outB[i] = vb;
            }
            a.value = va;
            b.value = vb;
        }
    }

    void advance(uint32_t count) {
        float v = value;
        const float t = target, k = factor;
        if (farFromTarget()) {
            for (uint32_t i = 0; i < count; ++i) v += (t - v) * k;
        } else {
            for (uint32_t i = 0; i < count; ++i) {
                v += (t - v) * k;
                if (std::abs(v - t) < 1e-7f) v = t;
            }
        }
        value = v;
    }
};

struct Filter {
    float a0 = 0, a1 = 0, a2 = 0, b1 = 0, b2 = 0, x = 0, y = 0;

    void configure(double hz, double q, bool high) {
        const double w = 2 * pi * hz / rate;
        const double c = std::cos(w), alpha = std::sin(w) / (2 * std::pow(10., q / 20));
        const double d = 1 / (1 + alpha);
        a0 = a2 = static_cast<float>((1 + (high ? c : -c)) * .5 * d);
        a1 = (high ? -2 : 2) * a0;
        b1 = static_cast<float>(-2 * c * d);
        b2 = static_cast<float>((1 - alpha) * d);
        x = y = 0;
    }

    float step(float sample) {
        const float output = sample * a0 + x;
        x = sample * a1 - output * b1 + y;
        y = sample * a2 - output * b2;
        return output;
    }

    void process(const float * __restrict__ in, float * __restrict__ out, uint32_t count) {
        const float c0 = a0, c1 = a1, d1 = b1, d2 = b2;
        float sx = x, sy = y;
        for (uint32_t i = 0; i < count; ++i) {
            const float s = in[i];
            const float o = s * c0 + sx;
            sx = s * c1 - o * d1 + sy;
            sy = s * c0 - o * d2;
            out[i] = o;
        }
        x = sx;
        y = sy;
    }
};

struct Reflection {
    Filter low;
    int delay = 0;
    float left = 0, right = 0;

    void configure(double metres, double reach, double cutoff, double amount, double pan) {
        delay = static_cast<int>(frame(metres / 343));
        low.configure(cutoff * (1 - .36 * metres / reach), -1.4, false);
        const double gain = amount * (1 - .44 * metres / reach);
        left = static_cast<float>(gain * std::cos((1 + pan) * pi / 4));
        right = static_cast<float>(gain * std::sin((1 + pan) * pi / 4));
    }
};

struct Reel {
    const float *left = nullptr, *right = nullptr;
    int length = 0;
    std::atomic<uint32_t> references{0};
};

struct Command {
    double p[width]{};
    double submitted = 0, presented = 0;
};

struct Voice {
    int id = 0, group = 0, reel = 0, first = 0, length = 0;
    uint64_t start = 0, stop = UINT64_MAX;
    double position = 0, speed = 1;
    bool loop = false, wet = false, initial = true;
    double triggered = 0, submitted = 0, presented = 0;
    Ramp gain, pan;
    int points = 0;
    float path[8]{};
};

struct Bus {
    int id = 0, kind = 0;
    uint32_t activeVoices = 0;
    Ramp gain, wet, pressure;
    uint64_t activation = 0, change = UINT64_MAX, stop = UINT64_MAX;
    double nextGain = 0, timeConstant = 0;
    Filter high;
    Reflection walls[2];
    int filled = 0, head = 0;
    std::array<Voice, voiceCount> voices{};

    void open(const double *p) {
        id = static_cast<int>(p[1]);
        kind = static_cast<int>(p[2]);
        activeVoices = 0;
        gain = wet = {};
        pressure.set(1, 0);
        activation = frame(p[3]);
        gain.set(static_cast<float>(p[4]), p[5]);
        change = UINT64_MAX;
        stop = UINT64_MAX;
        if (kind != field) return;
        head = filled = 0;
        high.configure(124, -.8, true);
        const double reach = std::max(p[6], p[7]);
        walls[0].configure(p[6], reach, p[8], p[9], -.86);
        walls[1].configure(p[7], reach, p[8], p[9], .81);
    }

    void target(uint64_t at, double level, double seconds, bool retiring) {
        change = at;
        nextGain = level;
        timeConstant = seconds;
        stop = retiring ? at + frame(9 * seconds) : UINT64_MAX;
    }

    void reflect(float *taps, float sample, float &left, float &right) {
        taps[head] = high.step(sample);
        const float amount = wet.step();
        for (auto &wall : walls) {
            int index = head - wall.delay;
            if (index < 0) index += tapCount;
            const float echo = amount * wall.low.step(filled >= wall.delay ? taps[index] : 0);
            left += wall.left * echo;
            right += wall.right * echo;
        }
        if (++head == tapCount) head = 0;
        if (filled < tapCount) ++filled;
    }

    void reflectRangeFast(float *taps, const float * __restrict__ wetIn,
                          const float * __restrict__ busL, const float * __restrict__ busR,
                          float * __restrict__ outL, float * __restrict__ outR, uint32_t count) {
        const bool wetFixed = wet.settled();
        const bool stable = gain.settled() && pressure.settled();
        float wets[quantum], gains[quantum];
        const float wetConst = wet.value;
        if (!wetFixed) wet.fill(wets, count);
        const float gainConst = gain.value * pressure.value;
        if (!stable) {
            float gBuf[quantum], pBuf[quantum];
            const bool gSet = gain.settled(), pSet = pressure.settled();
            if (!gSet && !pSet) Ramp::fillPair(gain, pressure, gBuf, pBuf, count);
            else if (!gSet) gain.fill(gBuf, count);
            else if (!pSet) pressure.fill(pBuf, count);
            const float gv = gain.value, pv = pressure.value;
            for (uint32_t i = 0; i < count; ++i)
                gains[i] = (gSet ? gv : gBuf[i]) * (pSet ? pv : pBuf[i]);
        }

        {
            const uint32_t seg1 = std::min<uint32_t>(count, static_cast<uint32_t>(tapCount - head));
            high.process(wetIn, taps + head, seg1);
            if (seg1 < count) high.process(wetIn + seg1, taps, count - seg1);
        }

        float o0Buf[quantum], o1Buf[quantum];
        {
            int i0 = head - walls[0].delay;
            if (i0 < 0) i0 += tapCount;
            int i1 = head - walls[1].delay;
            if (i1 < 0) i1 += tapCount;

            const float w0a0 = walls[0].low.a0, w0a1 = walls[0].low.a1, w0b1 = walls[0].low.b1, w0b2 = walls[0].low.b2;
            float w0x = walls[0].low.x, w0y = walls[0].low.y;
            const float w1a0 = walls[1].low.a0, w1a1 = walls[1].low.a1, w1b1 = walls[1].low.b1, w1b2 = walls[1].low.b2;
            float w1x = walls[1].low.x, w1y = walls[1].low.y;

            uint32_t pos = 0;
            while (pos < count) {
                const uint32_t seg = std::min<uint32_t>(
                    count - pos,
                    static_cast<uint32_t>(std::min(tapCount - i0, tapCount - i1)));
                const float * __restrict__ tap0 = taps + i0;
                const float * __restrict__ tap1 = taps + i1;
                float * __restrict__ o0Dst = o0Buf + pos;
                float * __restrict__ o1Dst = o1Buf + pos;
                for (uint32_t k = 0; k < seg; ++k) {
                    const float t0 = tap0[k];
                    const float t1 = tap1[k];
                    const float o0 = t0 * w0a0 + w0x;
                    const float o1 = t1 * w1a0 + w1x;
                    w0x = t0 * w0a1 - o0 * w0b1 + w0y;
                    w1x = t1 * w1a1 - o1 * w1b1 + w1y;
                    w0y = t0 * w0a0 - o0 * w0b2;
                    w1y = t1 * w1a0 - o1 * w1b2;
                    o0Dst[k] = o0;
                    o1Dst[k] = o1;
                }
                pos += seg;
                i0 += static_cast<int>(seg);
                if (i0 == tapCount) i0 = 0;
                i1 += static_cast<int>(seg);
                if (i1 == tapCount) i1 = 0;
            }
            walls[0].low.x = w0x; walls[0].low.y = w0y;
            walls[1].low.x = w1x; walls[1].low.y = w1y;
        }

        head += static_cast<int>(count);
        if (head >= tapCount) head -= tapCount;
        filled = std::min(tapCount, filled + static_cast<int>(count));

        const float w0L = walls[0].left, w0R = walls[0].right;
        const float w1L = walls[1].left, w1R = walls[1].right;
        if (wetFixed && stable) {
            for (uint32_t k = 0; k < count; ++k) {
                const float e0 = wetConst * o0Buf[k];
                const float e1 = wetConst * o1Buf[k];
                float li = busL[k];
                float ri = busR[k];
                li += w0L * e0;
                ri += w0R * e0;
                li += w1L * e1;
                ri += w1R * e1;
                outL[k] += li * gainConst;
                outR[k] += ri * gainConst;
            }
        } else {
            for (uint32_t k = 0; k < count; ++k) {
                const float amount = wetFixed ? wetConst : wets[k];
                const float e0 = amount * o0Buf[k];
                const float e1 = amount * o1Buf[k];
                float li = busL[k];
                float ri = busR[k];
                li += w0L * e0;
                ri += w0R * e0;
                li += w1L * e1;
                ri += w1R * e1;
                const float g = stable ? gainConst : gains[k];
                outL[k] += li * g;
                outR[k] += ri * g;
            }
        }
    }
};

struct Compressor {
    static constexpr int lookahead = 265;
    float left[lookahead]{}, right[lookahead]{};
    float curve[4097]{};
    int index = 0, drain = 0;
    float gain = 1;
    float previousLeft = 0, previousRight = 0;
    float flatLimit = 0;
    const double threshold = std::pow(10., -5.5 / 20);
    static constexpr double attackBandHz = 5000;
    const float treble = static_cast<float>(1 / (1 - std::cos(2 * pi * attackBandHz / rate)));
    const float attack = coefficient(.003), release = coefficient(.25);

    Compressor() {
        const double end = threshold * std::pow(10., 7. / 20);
        constexpr double slope = 1. / 9;
        auto knee = [this](double input, double k) {
            return threshold - std::expm1(-k * (input - threshold)) / k;
        };
        double lo = 0, hi = 1;
        auto derivative = [&](double k) {
            return end * std::exp(-k * (end - threshold)) / knee(end, k);
        };
        while (derivative(hi) > slope) hi *= 2;
        for (int i = 0; i < 32; ++i) {
            const double k = (lo + hi) * .5;
            if (derivative(k) > slope) lo = k;
            else hi = k;
        }
        const double ceiling = knee(end, hi);
        auto output = [&](double input) {
            if (input <= threshold) return input;
            if (input < end) return knee(input, hi);
            return ceiling * std::pow(input / end, slope);
        };
        const double makeup = std::pow(output(1), -.6);
        curve[0] = static_cast<float>(makeup);
        for (int i = 1; i <= 4096; ++i) {
            const double input = i / 1024.;
            curve[i] = static_cast<float>(makeup * output(input) / input);
        }
        int flat = 0;
        while (flat < 4096 && curve[flat + 1] == curve[0]) ++flat;
        flatLimit = static_cast<float>(flat + 1) / 1024.f;
        gain = curve[0];
    }

    bool silent(bool input, uint32_t count) {
        if (input) {
            drain = lookahead;
            return false;
        }
        if (drain > 0) {
            drain = std::max(0, drain - static_cast<int>(count));
            return false;
        }
        previousLeft = previousRight = 0;
        if (gain != curve[0]) {
            gain = curve[0] + (gain - curve[0]) * std::pow(1.f - release, static_cast<float>(count));
            if (std::abs(curve[0] - gain) < .00001f) gain = curve[0];
        }
        return true;
    }

    void process(float * __restrict__ outL, float * __restrict__ outR, uint32_t count) {
        float inPeak = 0.f;
        for (uint32_t i = 0; i < count; ++i)
            inPeak = std::max(inPeak, std::max(std::abs(outL[i]), std::abs(outR[i])));

        const float c0 = curve[0];
        float gains[quantum];
        bool gainFixed = false;
        if (inPeak < flatLimit) {
            if (gain == c0) {
                gainFixed = true;
            } else {
                float g = gain;
                const float coef = c0 < g ? attack : release;
                for (uint32_t i = 0; i < count; ++i) {
                    g += (c0 - g) * coef;
                    gains[i] = g;
                }
                gain = g;
            }
        } else {
            float g = gain;
            for (uint32_t i = 0; i < count; ++i) {
                const float peak = std::max(std::abs(outL[i]), std::abs(outR[i]));
                const float target = curve[static_cast<int>(std::min(4.f, peak) * 1024)];
                g += (target - g) * (target < g ? attack : release);
                gains[i] = g;
            }
            gain = g;
        }

        float dL[quantum + 2], dR[quantum + 2];
        dL[0] = previousLeft;
        dR[0] = previousRight;
        const uint32_t readNeed = count + 1;
        const uint32_t firstRead = std::min<uint32_t>(readNeed, static_cast<uint32_t>(lookahead - index));
        std::copy_n(left + index, firstRead, dL + 1);
        std::copy_n(right + index, firstRead, dR + 1);
        if (firstRead < readNeed) {
            const uint32_t rem = readNeed - firstRead;
            std::copy_n(left, rem, dL + 1 + firstRead);
            std::copy_n(right, rem, dR + 1 + firstRead);
        }

        const uint32_t firstWrite = std::min<uint32_t>(count, static_cast<uint32_t>(lookahead - index));
        std::copy_n(outL, firstWrite, left + index);
        std::copy_n(outR, firstWrite, right + index);
        if (firstWrite < count) {
            const uint32_t rem = count - firstWrite;
            std::copy_n(outL + firstWrite, rem, left);
            std::copy_n(outR + firstWrite, rem, right);
        }
        index += static_cast<int>(count);
        if (index >= lookahead) index -= lookahead;
        previousLeft = dL[count];
        previousRight = dR[count];

        float maxHigh = 0.f;
        if (gainFixed) {
            for (uint32_t i = 0; i < count; ++i) {
                const float sL = dL[i + 1], sR = dR[i + 1];
                const float hL = sL - .5f * (dL[i] + dL[i + 2]);
                const float hR = sR - .5f * (dR[i] + dR[i + 2]);
                maxHigh = std::max(maxHigh, std::max(std::abs(hL), std::abs(hR)));
                outL[i] = std::clamp(sL * c0, -1.f, 1.f);
                outR[i] = std::clamp(sR * c0, -1.f, 1.f);
            }
        } else {
            for (uint32_t i = 0; i < count; ++i) {
                const float sL = dL[i + 1], sR = dR[i + 1];
                const float hL = sL - .5f * (dL[i] + dL[i + 2]);
                const float hR = sR - .5f * (dR[i] + dR[i + 2]);
                maxHigh = std::max(maxHigh, std::max(std::abs(hL), std::abs(hR)));
                const float g = gains[i];
                outL[i] = std::clamp(sL * g, -1.f, 1.f);
                outR[i] = std::clamp(sR * g, -1.f, 1.f);
            }
        }

        if (!(static_cast<double>(treble * maxHigh) <= threshold)) {
            for (uint32_t i = 0; i < count; ++i) {
                float sL = dL[i + 1], sR = dR[i + 1];
                const float hL = sL - .5f * (dL[i] + dL[i + 2]);
                const float hR = sR - .5f * (dR[i] + dR[i + 2]);
                const float transient = treble * std::max(std::abs(hL), std::abs(hR));
                if (transient > threshold) {
                    const float trim = 1 - curve[static_cast<int>(std::min(4.f, transient) * 1024)] / c0;
                    if (sL != 0) sL -= hL * trim;
                    if (sR != 0) sR -= hR * trim;
                }
                const float g = gainFixed ? c0 : gains[i];
                outL[i] = std::clamp(sL * g, -1.f, 1.f);
                outR[i] = std::clamp(sR * g, -1.f, 1.f);
            }
        }
    }
};

template<bool ZeroFrac, bool FixedGain>
void mixStereoExact(const float * __restrict__ srcL, const float * __restrict__ srcR,
                    float * __restrict__ outL, float * __restrict__ outR,
                    uint32_t frames, float frac, float level, const float * __restrict__ gains) {
    for (uint32_t i = 0; i < frames; ++i) {
        const float g = FixedGain ? level : gains[i];
        const float sL = ZeroFrac ? srcL[i] : (srcL[i] + frac * (srcL[i + 1] - srcL[i]));
        const float sR = ZeroFrac ? srcR[i] : (srcR[i] + frac * (srcR[i + 1] - srcR[i]));
        outL[i] += g * sL;
        outR[i] += g * sR;
    }
}

template<bool Wet, bool ZeroFrac, bool FixedGain>
void mixMonoConstPan(const float * __restrict__ src, float * __restrict__ outL,
                     float * __restrict__ outR, float * __restrict__ outWet,
                     uint32_t frames, float frac, float level, const float * __restrict__ gains,
                     float panL, float panR) {
    for (uint32_t i = 0; i < frames; ++i) {
        const float raw = ZeroFrac ? src[i] : (src[i] + frac * (src[i + 1] - src[i]));
        const float sample = (FixedGain ? level : gains[i]) * raw;
        outL[i] += sample * panL;
        outR[i] += sample * panR;
        if constexpr (Wet) outWet[i] += sample;
    }
}

void mixMonoConstPanDispatch(bool wetFlag, bool zeroFrac, bool fixedGain,
                             const float * __restrict__ src, float * __restrict__ outL,
                             float * __restrict__ outR, float * __restrict__ outWet,
                             uint32_t frames, float frac, float level, const float * __restrict__ gains,
                             float panL, float panR) {
    if (wetFlag) {
        if (zeroFrac) {
            if (fixedGain) mixMonoConstPan<true, true, true>(src, outL, outR, outWet, frames, 0.f, level, gains, panL, panR);
            else mixMonoConstPan<true, true, false>(src, outL, outR, outWet, frames, 0.f, level, gains, panL, panR);
        } else {
            if (fixedGain) mixMonoConstPan<true, false, true>(src, outL, outR, outWet, frames, frac, level, gains, panL, panR);
            else mixMonoConstPan<true, false, false>(src, outL, outR, outWet, frames, frac, level, gains, panL, panR);
        }
    } else {
        if (zeroFrac) {
            if (fixedGain) mixMonoConstPan<false, true, true>(src, outL, outR, outWet, frames, 0.f, level, gains, panL, panR);
            else mixMonoConstPan<false, true, false>(src, outL, outR, outWet, frames, 0.f, level, gains, panL, panR);
        } else {
            if (fixedGain) mixMonoConstPan<false, false, true>(src, outL, outR, outWet, frames, frac, level, gains, panL, panR);
            else mixMonoConstPan<false, false, false>(src, outL, outR, outWet, frames, frac, level, gains, panL, panR);
        }
    }
}

void mixMonoVaryPan(bool wetFlag, bool zeroFrac, bool fixedGain,
                    const float * __restrict__ src, float * __restrict__ outL,
                    float * __restrict__ outR, float * __restrict__ outWet,
                    uint32_t frames, float frac, float level, const float * __restrict__ gains,
                    const float * __restrict__ pans, const float * __restrict__ panTable) {
    for (uint32_t i = 0; i < frames; ++i) {
        const float raw = zeroFrac ? src[i] : (src[i] + frac * (src[i + 1] - src[i]));
        const float sample = (fixedGain ? level : gains[i]) * raw;
        const int idx = panIndex(pans[i]);
        outL[i] += sample * panTable[2048 - idx];
        outR[i] += sample * panTable[idx];
        if (wetFlag) outWet[i] += sample;
    }
}

void mixMonoPanRuns(bool wetFlag, bool zeroFrac, bool fixedGain, bool fixedPan,
                    const float * __restrict__ src, float * __restrict__ outL,
                    float * __restrict__ outR, float * __restrict__ outWet,
                    uint32_t frames, float frac, float level, const float * __restrict__ gains,
                    float fixedPanVal, const float * __restrict__ pans, const float * __restrict__ panTable) {
    if (fixedPan) {
        const int idx = panIndex(fixedPanVal);
        mixMonoConstPanDispatch(wetFlag, zeroFrac, fixedGain, src, outL, outR, outWet,
                                frames, frac, level, gains, panTable[2048 - idx], panTable[idx]);
        return;
    }
    const int iFirst = panIndex(pans[0]);
    const int iLast = panIndex(pans[frames - 1]);
    if (std::abs(iLast - iFirst) <= 4) {
        uint32_t pos = 0;
        int curIdx = iFirst;
        while (pos < frames) {
            uint32_t end = frames;
            if (curIdx != iLast) {
                uint32_t lo = pos + 1, hi = frames;
                while (lo < hi) {
                    const uint32_t mid = (lo + hi) >> 1;
                    if (panIndex(pans[mid]) == curIdx) lo = mid + 1;
                    else hi = mid;
                }
                end = lo;
            }
            const uint32_t run = end - pos;
            mixMonoConstPanDispatch(wetFlag, zeroFrac, fixedGain, src + pos, outL + pos, outR + pos, outWet + pos,
                                    run, frac, level, gains + pos, panTable[2048 - curIdx], panTable[curIdx]);
            pos = end;
            if (pos < frames) curIdx = panIndex(pans[pos]);
        }
        return;
    }
    mixMonoVaryPan(wetFlag, zeroFrac, fixedGain, src, outL, outR, outWet,
                   frames, frac, level, gains, pans, panTable);
}

bool integer(double v, int low, int high) {
    return v >= low && v <= high && v == static_cast<int>(v);
}
}

struct DuoMixer {
    static constexpr uint32_t timingCapacity = 1024;
    std::array<DuoCost, timingCapacity> timings{};
    std::atomic<uint32_t> timingAt{0}, timed{0};
    uint64_t serial = 0;

    std::array<Reel, reelCount> reels;
    std::array<Command, queueSize> queue;
    std::array<DuoMarker, markerCount> markers{};
    std::array<Bus, busCount> buses;
    uint16_t activeBuses = 0;
    Compressor master;
    float panTable[2049]{};
    const float coeffMoveGain = coefficient(.022);
    const float coeffMovePan = coefficient(.034);
    const float coeffWetUp = coefficient(.049);
    const float coeffWetDown = coefficient(.006);
    const float coeffPressUp = coefficient(.009);
    const float coeffPressDown = coefficient(.028);
    std::atomic<uint32_t> written{0}, consumed{0}, marked{0}, read{0};
    std::atomic<uint64_t> frames{0}, blocks{0}, idleBlocks{0}, starts{0}, discontinuities{0}, failures{0}, lost{0};
    std::atomic<uint32_t> highWater{0}, lastBlock{0}, voices{0};
    double expected = -1;
    uint64_t cursor = 0;
    float busTaps[busCount][tapCount]{};

    DuoMixer() {
        for (int i = 0; i <= 2048; ++i) panTable[i] = static_cast<float>(std::sin(i * pi / 4096));
    }

    bool valid(const double *p) const {
        for (int i = 0; i < width; ++i) if (!std::isfinite(p[i]) || std::abs(p[i]) > 1e9) return false;
        if (!integer(p[0], begin, mute) || !integer(p[1], 0, 1000000000)) return false;
        if (p[0] != mute && p[1] == 0) return false;
        switch (static_cast<int>(p[0])) {
        case begin:
            return integer(p[2], effects, music) && p[3] >= 0 && p[4] >= 0 && p[4] <= 2 && p[5] >= 0 &&
                   (p[2] != field || (p[6] > 0 && p[6] < 85 && p[7] > 0 && p[7] < 85 &&
                    p[8] > 0 && p[8] < 20000 && p[9] >= 0 && p[9] <= 1));
        case fade:
            return p[2] >= 0 && p[3] >= 0 && p[3] <= 2 && p[4] >= 0;
        case play: {
            if (!integer(p[2], 1, 1000000000) || !integer(p[3], 0, reelCount - 1)) return false;
            const auto &reel = reels[static_cast<int>(p[3])];
            return reel.left && integer(p[4], 0, reel.length) && integer(p[5], 1, reel.length) &&
                   p[4] + p[5] <= reel.length && p[7] >= 0 && p[8] >= 0 && p[8] * rate < p[5] &&
                   p[9] >= .25 && p[9] <= 2 && std::abs(p[10]) <= 2 && std::abs(p[11]) <= 1 && p[14] >= 0;
        }
        case move: return std::abs(p[3]) <= 2 && std::abs(p[4]) <= 1;
        case cancel: return p[3] >= 0 && p[4] >= 0;
        case room: return p[2] >= 0 && p[2] <= 1 && p[3] >= 0 && p[3] <= 2;
        case sweep:
            if (!integer(p[3], 2, 8)) return false;
            for (int i = 0; i < p[3]; ++i) if (std::abs(p[4 + i]) > 1) return false;
            return true;
        case removeBus: return true;
        case mute: return integer(p[1], effects, music);
        default: return false;
        }
    }

    void release(Bus &bus, uint32_t slot) {
        auto &voice = bus.voices[slot];
        if (voice.id) {
            reels[voice.reel].references.fetch_sub(1, std::memory_order_release);
            voice.id = 0;
            bus.activeVoices &= ~(1u << slot);
        }
    }

    void clear(uint32_t busIndex) {
        auto &bus = buses[busIndex];
        uint32_t mask = bus.activeVoices;
        while (mask) {
            const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(mask));
            mask &= mask - 1;
            release(bus, slot);
        }
        bus.id = 0;
        activeBuses &= static_cast<uint16_t>(~(1u << busIndex));
    }

    void apply(const Command &command) {
        const auto *p = command.p;
        const int op = static_cast<int>(p[0]), tag = static_cast<int>(p[1]);
        if (op == mute) {
            uint32_t bm = activeBuses;
            while (bm) {
                const uint32_t bi = static_cast<uint32_t>(__builtin_ctz(bm));
                bm &= bm - 1;
                auto &bus = buses[bi];
                if (bus.kind == tag) bus.target(cursor, 0, .008, true);
            }
            return;
        }
        if (op == begin) {
            Bus *old = nullptr;
            uint32_t bm = activeBuses;
            while (bm) {
                const uint32_t bi = static_cast<uint32_t>(__builtin_ctz(bm));
                bm &= bm - 1;
                auto &bus = buses[bi];
                if (bus.kind == p[2] && (!old || bus.id > old->id)) old = &bus;
            }
            bm = activeBuses;
            while (bm) {
                const uint32_t bi = static_cast<uint32_t>(__builtin_ctz(bm));
                bm &= bm - 1;
                auto &bus = buses[bi];
                if (bus.kind == p[2] && &bus != old && bus.stop > cursor + frame(.126))
                    bus.target(cursor, 0, .014, true);
            }
            const uint32_t freeMask = static_cast<uint32_t>(~activeBuses) & ((1u << busCount) - 1u);
            if (freeMask) {
                const uint32_t freeIndex = static_cast<uint32_t>(31 - __builtin_clz(freeMask));
                buses[freeIndex].open(p);
                activeBuses |= static_cast<uint16_t>(1u << freeIndex);
            } else ++failures;
            return;
        }
        uint32_t bm = activeBuses;
        while (bm) {
            const uint32_t bi = static_cast<uint32_t>(__builtin_ctz(bm));
            bm &= bm - 1;
            auto &bus = buses[bi];
            if (bus.id != tag) continue;
            if (op == fade) bus.target(frame(p[2]), p[3], p[4], p[5] != 0);
            else if (op == removeBus) clear(bi);
            else if (op == room) {
                const float nextWet = static_cast<float>(p[2]);
                if (bus.wet.target != p[2]) bus.wet.setFactor(nextWet, p[2] ? coeffWetUp : coeffWetDown);
                const float nextPress = static_cast<float>(p[3]);
                if (bus.pressure.target != nextPress)
                    bus.pressure.setFactor(nextPress, p[3] > bus.pressure.target ? coeffPressUp : coeffPressDown);
            } else if (op == play) {
                const uint32_t freeVoices = ~bus.activeVoices;
                if (freeVoices) {
                    const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(freeVoices));
                    auto &v = bus.voices[slot];
                    v = {};
                    v.id = static_cast<int>(p[2]);
                    v.reel = static_cast<int>(p[3]);
                    v.first = static_cast<int>(p[4]);
                    v.length = static_cast<int>(p[5]);
                    v.loop = p[6] != 0;
                    v.start = frame(p[7]);
                    v.position = p[8] * rate;
                    v.speed = p[9];
                    v.gain.set(static_cast<float>(p[10]), p[14]);
                    v.pan.set(static_cast<float>(p[11]), 0);
                    v.wet = p[12] != 0;
                    v.group = static_cast<int>(p[13]);
                    v.triggered = p[15];
                    v.submitted = command.submitted;
                    v.presented = command.presented;
                    bus.activeVoices |= (1u << slot);
                    return;
                }
                break;
            } else if (op == move) {
                const int vid = static_cast<int>(p[2]);
                uint32_t vm = bus.activeVoices;
                while (vm) {
                    const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(vm));
                    vm &= vm - 1;
                    auto &v = bus.voices[slot];
                    if (v.id == vid) {
                        if (v.stop == UINT64_MAX) {
                            const float g = static_cast<float>(p[3]);
                            const float pn = static_cast<float>(p[4]);
                            if (v.gain.target != g) v.gain.setFactor(g, coeffMoveGain);
                            if (v.pan.target != pn) v.pan.setFactor(pn, coeffMovePan);
                        }
                        break;
                    }
                }
            } else if (op == sweep) {
                const int vid = static_cast<int>(p[2]);
                uint32_t vm = bus.activeVoices;
                while (vm) {
                    const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(vm));
                    vm &= vm - 1;
                    auto &v = bus.voices[slot];
                    if (v.id == vid) {
                        v.points = static_cast<int>(p[3]);
                        for (int i = 0; i < v.points; ++i) v.path[i] = static_cast<float>(p[4 + i]);
                        break;
                    }
                }
            } else if (op == cancel) {
                uint32_t vm = bus.activeVoices;
                while (vm) {
                    const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(vm));
                    vm &= vm - 1;
                    auto &v = bus.voices[slot];
                    if (!v.loop && (p[2] == 3 || v.group == p[2])) {
                        v.gain.set(0, p[3]);
                        v.stop = std::min(v.stop, cursor + frame(p[4]));
                        if (v.start >= cursor) release(bus, slot);
                    }
                }
            }
            return;
        }
        if (op == play) {
            reels[static_cast<int>(p[3])].references.fetch_sub(1, std::memory_order_release);
            ++failures;
        }
    }

    void mark(Voice &v, uint64_t host, uint32_t offset, uint64_t time) {
        ++starts;
        v.initial = false;
        const auto end = marked.load(std::memory_order_relaxed);
        if (end - read.load(std::memory_order_acquire) >= markerCount) { ++lost; return; }
        markers[end % markerCount] = {host, offset + Compressor::lookahead, static_cast<uint32_t>(time - v.start),
                                      v.reel, v.first, v.id, v.triggered, v.submitted, v.presented};
        marked.store(end + 1, std::memory_order_release);
    }

    void mix(Bus &bus, uint32_t slot, float *l, float *r, float *wet, uint32_t count, uint64_t host, uint32_t offset) {
        auto &v = bus.voices[slot];
        if (cursor >= v.stop) { release(bus, slot); return; }
        if (v.start >= cursor + count) return;
        const uint32_t first = v.start > cursor ? static_cast<uint32_t>(v.start - cursor) : 0;
        const auto &reel = reels[v.reel];
        const float *left = reel.left + v.first;
        const float *right = reel.right ? reel.right + v.first : nullptr;
        if (v.initial) mark(v, host, offset + first, cursor + first);
        const auto stop = static_cast<uint32_t>(std::min<uint64_t>(count, v.stop - cursor));
        if (first >= stop) { release(bus, slot); return; }
        const uint32_t frames = stop - first;
        Ramp gain = v.gain, pan = v.pan;
        const bool fixedGain = gain.settled();
        const bool fixedPan = !right && pan.settled();
        const bool silent = fixedGain && gain.value == 0;
        const double next = v.position + frames;
        const bool exactStride = v.speed == 1 && next < v.length && next - frames == v.position;

        if (silent) {
            if (exactStride) {
                if (!right && !fixedPan) pan.advance(frames);
                v.position = next;
            } else {
                double position = v.position;
                if (v.length >= 2 && position + static_cast<double>(frames) * v.speed < static_cast<double>(v.length - 1)) {
                    const double speed = v.speed;
                    for (uint32_t i = 0; i < frames; ++i) position += speed;
                    if (!right && !fixedPan) pan.advance(frames);
                } else {
                    for (uint32_t i = first; i < stop; ++i) {
                        if (position >= v.length) {
                            if (!v.loop) { release(bus, slot); return; }
                            while (position >= v.length) position -= v.length;
                        }
                        if (!right && !fixedPan) pan.step();
                        position += v.speed;
                    }
                }
                v.position = position;
            }
            v.gain = gain;
            v.pan = pan;
            if (stop < count) release(bus, slot);
            return;
        }

        if (exactStride && !v.points) {
            const int base = static_cast<int>(v.position);
            const float fraction = static_cast<float>(v.position - base);
            const bool zeroFrac = fraction == 0.f;
            float gains[quantum], pans[quantum];
            if (right) {
                if (!fixedGain) gain.fill(gains, frames);
                const float level = gain.value;
                const float *srcL = left + base, *srcR = right + base;
                if (zeroFrac) {
                    if (fixedGain) mixStereoExact<true, true>(srcL, srcR, l + first, r + first, frames, 0.f, level, gains);
                    else mixStereoExact<true, false>(srcL, srcR, l + first, r + first, frames, 0.f, level, gains);
                } else {
                    if (fixedGain) mixStereoExact<false, true>(srcL, srcR, l + first, r + first, frames, fraction, level, gains);
                    else mixStereoExact<false, false>(srcL, srcR, l + first, r + first, frames, fraction, level, gains);
                }
            } else {
                if (!fixedGain && !fixedPan) Ramp::fillPair(gain, pan, gains, pans, frames);
                else if (!fixedGain) gain.fill(gains, frames);
                else if (!fixedPan) pan.fill(pans, frames);
                mixMonoPanRuns(v.wet, zeroFrac, fixedGain, fixedPan, left + base, l + first, r + first, wet + first,
                               frames, fraction, gain.value, gains, pan.value, pans, panTable);
            }
            v.position = next;
            v.gain = gain;
            v.pan = pan;
            if (stop < count) release(bus, slot);
            return;
        }

        const bool interior = !right && !v.points && v.length >= 2 &&
                              v.position + static_cast<double>(frames) * v.speed < static_cast<double>(v.length - 2);
        if (interior) {
            float raw[quantum], gains[quantum], pans[quantum];
            double position = v.position;
            const double speed = v.speed;
            for (uint32_t i = 0; i < frames; ++i) {
                const int j = static_cast<int>(position);
                const float frac = static_cast<float>(position - j);
                raw[i] = left[j] + frac * (left[j + 1] - left[j]);
                position += speed;
            }
            v.position = position;
            if (!fixedGain && !fixedPan) Ramp::fillPair(gain, pan, gains, pans, frames);
            else if (!fixedGain) gain.fill(gains, frames);
            else if (!fixedPan) pan.fill(pans, frames);
            mixMonoPanRuns(v.wet, true, fixedGain, fixedPan, raw, l + first, r + first, wet + first,
                           frames, 0.f, gain.value, gains, pan.value, pans, panTable);
            v.gain = gain;
            v.pan = pan;
            if (stop < count) release(bus, slot);
            return;
        }

        const int fixedIndex = panIndex(pan.value);
        auto accumulate = [&](uint32_t i, int j, int k, float fraction, double position) {
            const float level = fixedGain ? gain.value : gain.step();
            const float sample = level * (left[j] + fraction * (left[k] - left[j]));
            if (right) {
                l[i] += sample;
                r[i] += level * (right[j] + fraction * (right[k] - right[j]));
            } else {
                int index = fixedIndex;
                if (!fixedPan || v.points) {
                    float x = pan.step();
                    if (v.points) {
                        const double phase = position * (v.points - 1) / v.length;
                        const int n = std::min(v.points - 2, static_cast<int>(phase));
                        x = v.path[n] + static_cast<float>(phase - n) * (v.path[n + 1] - v.path[n]);
                    }
                    index = panIndex(x);
                }
                l[i] += sample * panTable[2048 - index];
                r[i] += sample * panTable[index];
                if (v.wet) wet[i] += sample;
            }
        };
        if (exactStride) {
            const int base = static_cast<int>(v.position);
            const float fraction = static_cast<float>(v.position - base);
            for (uint32_t i = 0; i < frames; ++i) {
                const int j = base + static_cast<int>(i);
                accumulate(i + first, j, j + 1, fraction, v.position + i);
            }
            v.position = next;
        } else {
            double position = v.position;
            for (uint32_t i = first; i < stop; ++i) {
                if (position >= v.length) {
                    if (!v.loop) { release(bus, slot); return; }
                    while (position >= v.length) position -= v.length;
                }
                const int j = static_cast<int>(position);
                const int k = j + 1 == v.length ? (v.loop ? 0 : j) : j + 1;
                accumulate(i, j, k, static_cast<float>(position - j), position);
                position += v.speed;
            }
            v.position = position;
        }
        v.gain = gain;
        v.pan = pan;
        if (stop < count) release(bus, slot);
    }

    void sumBusRange(Bus &bus, float *taps, const float * __restrict__ l, const float * __restrict__ r,
                     const float * __restrict__ wet, float * __restrict__ left, float * __restrict__ right,
                     uint32_t lo, uint32_t hi) {
        if (lo >= hi) return;
        const uint32_t len = hi - lo;
        const bool stable = bus.gain.settled() && bus.pressure.settled();
        if (bus.kind != field) {
            if (stable) {
                const float level = bus.gain.value * bus.pressure.value;
                for (uint32_t i = lo; i < hi; ++i) {
                    left[i] += l[i] * level;
                    right[i] += r[i] * level;
                }
            } else {
                for (uint32_t i = lo; i < hi; ++i) {
                    const float gain = bus.gain.step() * bus.pressure.step();
                    left[i] += l[i] * gain;
                    right[i] += r[i] * gain;
                }
            }
            return;
        }
        const int maxDelay = std::max(bus.walls[0].delay, bus.walls[1].delay);
        if (bus.filled >= maxDelay && maxDelay + static_cast<int>(len) <= tapCount) {
            bus.reflectRangeFast(taps, wet + lo, l + lo, r + lo, left + lo, right + lo, len);
            return;
        }
        const float level = bus.gain.value * bus.pressure.value;
        for (uint32_t i = lo; i < hi; ++i) {
            float li = l[i], ri = r[i];
            bus.reflect(taps, wet[i], li, ri);
            const float gain = stable ? level : bus.gain.step() * bus.pressure.step();
            left[i] += li * gain;
            right[i] += ri * gain;
        }
    }

    bool render(float *left, float *right, uint32_t count, uint64_t host, uint32_t offset) {
        uint32_t live = 0;
        bool input = false;
        std::fill_n(left, count, 0.f);
        std::fill_n(right, count, 0.f);
        uint32_t bm = activeBuses;
        while (bm) {
            const uint32_t bi = static_cast<uint32_t>(__builtin_ctz(bm));
            bm &= bm - 1;
            auto &bus = buses[bi];
            if (cursor >= bus.stop) { clear(bi); continue; }
            if (bus.kind == effects && bus.activation <= cursor && bus.change == UINT64_MAX &&
                bus.stop == UINT64_MAX && !bus.activeVoices) {
                bus.gain.skip(count);
                continue;
            }
            input = true;
            const auto span = static_cast<uint32_t>(std::min<uint64_t>(count, bus.stop - cursor));
            float l[quantum], r[quantum], wet[quantum];
            std::fill_n(l, span, 0.f);
            std::fill_n(r, span, 0.f);
            if (bus.kind == field) std::fill_n(wet, span, 0.f);
            uint32_t vm = bus.activeVoices;
            while (vm) {
                const uint32_t slot = static_cast<uint32_t>(__builtin_ctz(vm));
                vm &= vm - 1;
                ++live;
                mix(bus, slot, l, r, wet, span, host, offset);
            }
            const uint32_t start = static_cast<uint32_t>(std::max(cursor, bus.activation) - cursor);
            if (start < span) {
                if (bus.change < cursor + span) {
                    const uint32_t split = bus.change <= cursor + start
                        ? start
                        : static_cast<uint32_t>(bus.change - cursor);
                    sumBusRange(bus, busTaps[bi], l, r, wet, left, right, start, split);
                    bus.gain.set(static_cast<float>(bus.nextGain), bus.timeConstant);
                    bus.change = UINT64_MAX;
                    sumBusRange(bus, busTaps[bi], l, r, wet, left, right, split, span);
                } else {
                    sumBusRange(bus, busTaps[bi], l, r, wet, left, right, start, span);
                }
            }
            if (cursor + count >= bus.stop) clear(bi);
        }
        const bool silent = master.silent(input, count);
        if (!silent) master.process(left, right, count);
        voices.store(live, std::memory_order_relaxed);
        cursor += count;
        return silent;
    }
};

DuoMixer *DuoCreate() { return new (std::nothrow) DuoMixer(); }
void DuoDestroy(DuoMixer *m) { delete m; }

int32_t DuoDelay(int32_t actual, int32_t expected) {
    const double extra = (static_cast<double>(actual) - expected) / rate;
    return extra < -.003 || extra > .08 ? -1 : extra > .022 ? 1105 : 0;
}

bool DuoSeam(float *data, int32_t length, int32_t first, int32_t frames, int32_t padding) {
    constexpr int n = 529, bridge = 12;
    if (!data || padding < 0 || first < std::max(padding, n) || frames < n ||
        static_cast<int64_t>(first) + frames + padding > length) return false;
    const int end = first + frames;
    for (int i = 0; i < n; ++i) {
        const double x = static_cast<double>(i) / n;
        const double w = x * x * (3 - 2 * x);
        const int j = end - n + i;
        data[j] += static_cast<float>(w * (data[first - n + i] - data[j]));
    }
    const float correction = (data[first] - data[end - 1]) * .5f;
    for (int i = 0; i < bridge; ++i) {
        const double x = 1 - static_cast<double>(i) / bridge;
        const float step = static_cast<float>(x * x * (3 - 2 * x) * correction);
        data[end - 1 - i] += step;
        data[first + i] -= step;
    }
    std::copy_n(data + first, std::min(padding, bridge), data + end);
    return true;
}

bool DuoBind(DuoMixer *m, int32_t id, const float *left, const float *right, int32_t length) {
    if (!left || length < 1 || !DuoRelease(m, id)) return false;
    auto &reel = m->reels[id];
    reel.left = left;
    reel.right = right;
    reel.length = length;
    return true;
}

bool DuoRelease(DuoMixer *m, int32_t id) {
    if (id < 0 || id >= reelCount) return false;
    auto &reel = m->reels[id];
    if (reel.references.load(std::memory_order_acquire)) return false;
    reel.left = reel.right = nullptr;
    reel.length = 0;
    return true;
}

int32_t DuoSubmit(DuoMixer *m, const double *data, int32_t length, double submitted, double presented) {
    if (!data || length < 1 || length > 1 + queueSize * width || (length - 1) % width ||
        !integer(data[0], 0, (1 << reelCount) - 1)) return -1;
    if (length == 1) return static_cast<int32_t>(data[0]);
    const auto beginAt = m->written.load(std::memory_order_relaxed);
    const auto count = static_cast<uint32_t>((length - 1) / width);
    const auto used = beginAt - m->consumed.load(std::memory_order_acquire);
    if (used + count > queueSize) return -1;
    for (int i = 1; i < length; i += width) if (!m->valid(data + i)) return -1;
    for (uint32_t i = 0; i < count; ++i) {
        auto &command = m->queue[(beginAt + i) % queueSize];
        std::copy_n(data + 1 + i * width, width, command.p);
        command.submitted = submitted;
        command.presented = presented;
        if (command.p[0] == play)
            m->reels[static_cast<int>(command.p[3])].references.fetch_add(1, std::memory_order_relaxed);
    }
    m->highWater.store(std::max(used + count, m->highWater.load(std::memory_order_relaxed)), std::memory_order_relaxed);
    m->written.store(beginAt + count, std::memory_order_release);
    return static_cast<int32_t>(data[0]);
}

bool DuoRender(DuoMixer *m, float *left, float *right, uint32_t frames, double sampleTime, uint64_t host) {
    using Clock = std::chrono::steady_clock;
    const auto entered = Clock::now();
    const auto end = m->written.load(std::memory_order_acquire);
    m->frames.store(m->cursor + frames, std::memory_order_release);
    if (sampleTime >= 0 && m->expected >= 0 && std::abs(sampleTime - m->expected) > .5) ++m->discontinuities;
    m->expected = sampleTime < 0 ? -1 : sampleTime + frames;
    const auto start = m->consumed.load(std::memory_order_relaxed);
    if (start != end) {
        for (auto i = start; i != end; ++i) m->apply(m->queue[i % queueSize]);
        m->consumed.store(end, std::memory_order_release);
    }
    const auto index = m->serial++;
    const auto began = Clock::now();
    bool silent = true;
    for (uint32_t i = 0; i < frames; i += quantum)
        silent &= m->render(left + i, right + i, std::min<uint32_t>(quantum, frames - i), host, i);
    const auto ended = Clock::now();
    const auto at = m->timed.load(std::memory_order_relaxed);
    if (at - m->timingAt.load(std::memory_order_acquire) < DuoMixer::timingCapacity) {
        auto &r = m->timings[at % DuoMixer::timingCapacity];
        r.ordinal = index;
        r.whole = std::chrono::duration_cast<std::chrono::nanoseconds>(ended - entered).count();
        r.elapsed = std::chrono::duration_cast<std::chrono::nanoseconds>(ended - began).count();
        r.frames = frames;
        r.voices = m->voices.load(std::memory_order_relaxed);
        r.commands = end - start;
        r.fresh = 1;
        m->timed.store(at + 1, std::memory_order_release);
    }
    if (silent) ++m->idleBlocks;
    m->lastBlock.store(frames, std::memory_order_relaxed);
    ++m->blocks;
    return silent;
}

DuoMetrics DuoRead(const DuoMixer *m) {
    return {m->frames.load(), m->blocks.load(), m->idleBlocks.load(), m->starts.load(), m->discontinuities.load(),
            m->failures.load(), m->lost.load(), m->lastBlock.load(), m->highWater.load(), m->voices.load()};
}

bool DuoNext(DuoMixer *m, DuoMarker *marker) {
    const auto at = m->read.load(std::memory_order_relaxed);
    if (at == m->marked.load(std::memory_order_acquire)) return false;
    *marker = m->markers[at % markerCount];
    m->read.store(at + 1, std::memory_order_release);
    return true;
}

bool DuoTakeCost(DuoMixer *m, DuoCost *value) {
    const auto at = m->timingAt.load(std::memory_order_relaxed);
    if (at == m->timed.load(std::memory_order_acquire)) return false;
    *value = m->timings[at % DuoMixer::timingCapacity];
    m->timingAt.store(at + 1, std::memory_order_release);
    return true;
}
