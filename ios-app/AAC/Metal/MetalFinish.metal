#include <metal_stdlib>
using namespace metal;

constant bool bindDepth [[function_constant(3)]];
constant bool foldedGlow [[function_constant(0)]];
constant bool fixedRestore [[function_constant(2)]];
constant bool gradeMetered [[function_constant(1)]];
constant bool bindHaze [[function_constant(4)]];
constant bool directSample [[function_constant(5)]];
constant bool bindSource [[function_constant(6)]];
constant bool restoreSample [[function_constant(7)]];
constant bool applyCavity [[function_constant(8)]];
constant bool paneShadows [[function_constant(9)]];
constant bool shadowed = is_function_constant_defined(paneShadows) && paneShadows;
constant bool wearsLook [[function_constant(10)]];

static void gradeRecord(device float4 *curve, device half4 *output, uint2 pixel,
                        uint width, uint paneHeight, float4 source, float3 light,
                        float3 mapped, float ceiling, half4 result) {
    uint4 grid = uint4(curve[0]);
    if (grid.w) output[pixel.y * width + pixel.x] = result;
    uint pane = pixel.y / paneHeight;
    uint2 p = uint2(pixel.x, pixel.y % paneHeight);
    if (any(p % grid.x != grid.x / 2u)) return;
    uint2 cell = p / grid.x;
    uint i = (pane * grid.z + cell.y) * grid.y + cell.x;
    curve[1 + 3 * i] = source;
    curve[2 + 3 * i] = float4(light, result.a);
    curve[3 + 3 * i] = float4(mapped, ceiling);
    if (!grid.w) output[i] = result;
}

vertex float4 gradeTriangle(uint id [[vertex_id]]) {
    return float4(id == 1 ? 3.0f : -1.0f, id == 2 ? 3.0f : -1.0f, 0, 1);
}

fragment half4 gradePatch(constant float4 &color [[buffer(0)]]) {
    return half4(color);
}

fragment half4 gradeReference(float4 position [[position]], texture2d<half> image [[texture(0)]],
                              constant float4 &policy [[buffer(0)]],
                              device float4 *curve [[buffer(1), function_constant(gradeMetered)]],
                              device half4 *output [[buffer(2), function_constant(gradeMetered)]]) {
    uint2 p = uint2(position.xy);
    half4 source = image.read(p);
    half4 result = half4(min(source.rgb, half(policy.x)), 1.0h);
    if (gradeMetered) {
        gradeRecord(curve, output, p, image.get_width(), image.get_height() / 2u,
                    float4(source), float3(source.rgb), float3(source.rgb), policy.x, result);
    }
    return result;
}

struct FinishParameters {
    float4 background;
    float2 inputSize;
    float inputY;
    uint cavity;
    float2 outputSize;
    float outputY;
    uint enhanced;
    float2 jitter;
    float ceiling;
    float cinematic;
    float intensity;
    uint volume;
    float4 bend;
    float4 viewer;
    float4 dissolve;
    float defocus;
    uint captured;
    float2 rows;
    float2 across;
    float seamSide;
    float2 pastRows;
    float2 levels;
};

struct FinishPane {
    float4x4 frame;
    float3x3 facing;
    float3 eye, look;
    float ground, recede, front, focal, stride;
};

constexpr sampler finishPixels(coord::pixel, address::clamp_to_edge, filter::linear);
constexpr sampler finishUV(coord::normalized, address::clamp_to_edge, filter::linear);

static half4 finishAcross(texture2d<half> image, float2 p, float4 seam) {
    float x = p.x * seam.z + seam.w;
    float top = floor(p.y - 0.5f) + 0.5f;
    float t = p.y - top;
    bool first = top < seam.x || top > seam.y;
    bool second = top + 1.0f < seam.x || top + 1.0f > seam.y;
    if (!(first || (second && t > 0.0f))) return image.sample(finishPixels, p);
    half4 a = image.sample(finishPixels, float2(first ? x : p.x, top));
    half4 b = image.sample(finishPixels, float2(second ? x : p.x, top + 1.0f));
    return mix(a, b, half(t));
}

template <bool across>
static half4 finishFetch(texture2d<half> image, float2 p, float4 seam) {
    return across ? finishAcross(image, p, seam) : image.sample(finishPixels, p);
}

struct FinishShadow {
    float4x4 receiver;
    float4 depths;
    float4 contact;
};

constexpr sampler finishShadowTest(coord::normalized, address::clamp_to_edge, filter::linear, compare_func::less_equal);
constant float2 finishContactTaps[4] = { float2(0.5f, 1.0f), float2(-1.0f, 0.5f), float2(-0.5f, -1.0f), float2(1.0f, -0.5f) };

static float2 finishDepthPlace(float2 uv, constant FinishParameters &params) {
    return clamp(uv * params.inputSize + params.jitter, 0.5f, params.inputSize - 0.5f) + float2(0, params.inputY);
}

static int2 finishDepthPixel(float2 uv, constant FinishParameters &params) {
    return int2(finishDepthPlace(uv, params));
}

static float3 finishShadowPoint(constant FinishShadow &shade, float2 pixel, float z) {
    float4 lit = shade.receiver * float4(pixel + 0.5f, z, 1.0f);
    return lit.xyz / lit.w;
}

static float finishOccluded(depth2d<float> map, float3 texel, float2 slope, float radius, float reach) {
    float open = 0.0f;
    for (int i = 0; i < 4; i++) {
        float2 offset = finishContactTaps[i] * radius;
        open += map.sample_compare(finishShadowTest, texel.xy + offset, texel.z - reach + dot(slope, offset));
    }
    return 1.0f - 0.25f * open;
}

static float finishContact(depth2d<float> map, constant FinishShadow &shade, float2 pixel, float3 depths,
                           float2 delta, float fall) {
    float3 p = finishShadowPoint(shade, pixel, depths.x);
    if (any(p.xy <= 0.0f) || any(p.xy >= 1.0f) || p.z >= 1.0f) return 0.0f;
    float3 a = (finishShadowPoint(shade, pixel + float2(delta.x, 0.0f), depths.y) - p) * delta.x;
    float3 b = (finishShadowPoint(shade, pixel + float2(0.0f, delta.y), depths.z) - p) * delta.y;
    float3 n = cross(a, b);
    float3 toward = finishShadowPoint(shade, pixel, depths.x * 0.5f) - p;
    float facing = -n.z * rsqrt(max(dot(n, n), 1e-30f)) * (dot(n, toward) < 0.0f ? -1.0f : 1.0f);
    float lit = smoothstep(0.05f, 0.35f, facing);
    if (lit <= 0.0f) return 0.0f;
    float det = a.x * b.y - a.y * b.x;
    float2 slope = abs(det) > 1e-12f
        ? clamp(float2(a.z * b.y - b.z * a.y, b.z * a.x - a.z * b.x) / det, -4.0f, 4.0f) : float2(0.0f);
    float3 texel = float3(p.xy, p.z + shade.depths.w);
    float hold = min(shade.contact.x, fall);
    float touching = finishOccluded(map, texel, slope, shade.contact.z, 0.0f);
    float casting = fall > hold ? finishOccluded(map, texel, slope, shade.contact.w, hold) : 0.0f;
    if (touching + casting <= 0.0f) return 0.0f;
    float near = touching > 0.0f ? touching - finishOccluded(map, texel, slope, shade.contact.z, hold) : 0.0f;
    float far = casting > 0.0f ? casting - finishOccluded(map, texel, slope, shade.contact.w, fall) : 0.0f;
    return lit * saturate(near + 0.5f * far);
}

kernel void finishPaneShadows(depth2d<float> depth [[texture(0)]],
                              texture2d<half, access::read_write> fine [[texture(1)]],
                              depth2d<float> shadowMap [[texture(2)]],
                              constant FinishShadow &shade [[buffer(0)]],
                              constant FinishParameters &params [[buffer(1)]],
                              uint2 gid [[thread_position_in_grid]]) {
    int2 pos = finishDepthPixel((float2(gid) + 0.5f) / float2(fine.get_width(), fine.get_height()), params);
    int2 low = int2(0, int(params.inputY));
    int2 high = int2(int(depth.get_width()) - 1, int(params.inputY + params.inputSize.y) - 1);
    float z = depth.read(uint2(pos));
    float left = depth.read(uint2(clamp(pos - int2(1, 0), low, high)));
    float right = depth.read(uint2(clamp(pos + int2(1, 0), low, high)));
    float up = depth.read(uint2(clamp(pos - int2(0, 1), low, high)));
    float down = depth.read(uint2(clamp(pos + int2(0, 1), low, high)));
    bool ahead = abs(right - z) <= abs(z - left), below = abs(down - z) <= abs(z - up);
    float2 delta = float2(ahead ? 1.0f : -1.0f, below ? 1.0f : -1.0f);
    float shadow = finishContact(shadowMap, shade, float2(pos), float3(z, ahead ? right : left, below ? down : up),
                                 delta, shade.contact.y);
    if (z > shade.depths.y) {
        shadow = max(shadow, finishContact(shadowMap, shade, float2(pos), float3(shade.depths.y), delta, shade.depths.x));
    }
    if (shadow <= 0.0f) return;
    half4 value = fine.read(gid);
    value.a *= half(1.0f - shade.depths.z * shadow);
    fine.write(value, gid);
}

constant float finishRestoreReach = 1.5f;
constant float finishBilinearReach = 0.5f;

static bool finishBorders(float y, float4 seam, float side, float reach) {
    return side > 0.0f ? y >= seam.y - reach : side < 0.0f && y < seam.x + reach;
}

static bool finishCrossing(float2 p, float4 seam, float side, float reach) {
    return (seam.z != 1.0f || seam.w != 0.0f) && finishBorders(p.y, seam, side, reach);
}

static float finishSeamRows(float rows, float y, float side) {
    return side > 0.0f ? y * rows - (rows - 0.5f) : 0.5f - y * rows;
}

static bool finishBand(float y, constant FinishParameters &params) {
    float side = params.seamSide;
    float4 rim = float4(params.inputY, params.inputY + params.inputSize.y, params.across);
    return finishBorders(y * params.inputSize.y + params.inputY, rim, side, finishRestoreReach) ||
           (params.levels.x > 0.0f && finishSeamRows(params.levels.x, y, side) > 0.0f) ||
           (params.levels.y > 0.0f && finishSeamRows(params.levels.y, y, side) > 0.0f);
}

template <bool across = false>
static half3 finishTap(texture2d<half> image, float2 p, float2 rows, float4 seam = 0.0f) {
    p.y = clamp(p.y, rows.x, rows.y);
    return finishFetch<across>(image, p, seam).rgb;
}

static float3 finishColor(texture2d<half> image, float2 p, float2 rows) {
    return float3(finishTap(image, p, rows));
}

static float finishPeak(float3 rgb) {
    return max(rgb.r, max(rgb.g, rgb.b));
}

static float finishCavity(depth2d<float> depth, int2 p, int2 offset, int2 low, int2 high,
                          float center, float denom) {
    float a = depth.read(uint2(clamp(p + offset, low, high)));
    float b = depth.read(uint2(clamp(p - offset, low, high)));
    float2 slope = (center - float2(a, b)) / denom;
    float2 nearby = 1.0f - smoothstep(0.06f, 0.22f, abs(slope));
    float2 bend = clamp(slope * 78.0f, -1.0f, 1.0f) * nearby;
    return max(0.0f, bend.x + bend.y - 0.09f);
}

kernel void finishGather(texture2d<half> source [[texture(0)]],
                         depth2d<float> depth [[texture(1), function_constant(bindDepth)]],
                         texture2d<half, access::write> fine [[texture(2)]],
                         texture2d<half> scene [[texture(3), function_constant(bindDepth)]],
                         constant FinishParameters &params [[buffer(0)]],
                         uint2 gid [[thread_position_in_grid]]) {
    float2 grid = float2(fine.get_width(), fine.get_height());
    float2 uv = (float2(gid) + 0.5f) / grid;
    float2 size = params.enhanced ? params.outputSize : params.inputSize;
    float top = params.enhanced ? 0 : params.inputY;
    float2 spacing = size / grid;
    float2 p = uv * size + float2(0, top);
    float2 rows = top + float2(0.5f, size.y - 0.5f);
    float2 a = spacing * 0.25f;
    float2 b = float2(-a.x, a.y);
    float3 rgb = max(0.0f, (finishColor(source, p + a, rows) + finishColor(source, p - a, rows)
                        + finishColor(source, p + b, rows) + finishColor(source, p - b, rows)) * 0.25f);
    float3 luma = float3(0.24f, 0.68f, 0.08f);
    float energy = dot(rgb, luma);
    float gain = 1.0f;
    if (bindDepth && params.cavity != 0) {
        int2 pos = finishDepthPixel(uv, params);
        float z = depth.read(uint2(pos));
        if (z < 1.0f) {
            float4 center = float4(0);
            float coverage;
            if (params.enhanced) {
                coverage = float(scene.read(uint2(pos)).a);
                if (coverage > 0.75f) center = float4(source.sample(finishPixels, p));
            } else {
                center = float4(source.sample(finishPixels, p));
                coverage = center.a;
            }
            if (coverage > 0.75f) {
                float transmission = params.volume ? 1.0f - smoothstep(1.0f, 1.94f, coverage) : 1.0f;
                float shade = 0.0f;
                if (transmission > 0.0f) {
                    constexpr float projectionScale = 3000.0f / (3000.0f - 5.0f);
                    float denom = projectionScale - z;
                    int2 low = int2(0, int(params.inputY));
                    int2 high = int2(int(depth.get_width()) - 1, int(params.inputY + params.inputSize.y - 1));
                    if (params.cavity >= 3) {
                        shade = finishCavity(depth, pos, int2(5, 2), low, high, z, denom)
                              + finishCavity(depth, pos, int2(-4, 9), low, high, z, denom)
                              + finishCavity(depth, pos, int2(14, -7), low, high, z, denom);
                    } else {
                        shade = finishCavity(depth, pos, int2(5, 2), low, high, z, denom);
                        if (params.cavity == 2) shade += finishCavity(depth, pos, int2(-4, 9), low, high, z, denom);
                        shade *= 3.0f / float(params.cavity);
                    }
                }
                float detail = (dot(center.rgb, luma) - energy) / (energy + 0.07f);
                gain += clamp(detail * 0.095f, -0.07f, 0.08f) - transmission * min(0.56f, shade * 0.17f);
            }
        }
    }
    float mask = smoothstep(0.45f, 1.7f, finishPeak(rgb)) * (0.4f + 0.6f * smoothstep(0.17f, 0.89f, energy));
    fine.write(half4(half3(min(rgb, 8.0f) * mask), half(gain)), gid);
}

static half4 finishOver(texture2d<half> image, float2 p, float4 seam, float side) {
    return finishCrossing(p, seam, side, finishBilinearReach) ? finishAcross(image, p, seam) : image.sample(finishPixels, p);
}

kernel void finishDefocus(texture2d<half> image [[texture(0)]],
                          texture2d<half, access::write> target [[texture(2)]],
                          texture2d<half> outgoing [[texture(5)]],
                          constant FinishParameters &params [[buffer(0)]],
                          uint2 gid [[thread_position_in_grid]]) {
    float2 grid = float2(target.get_width(), target.get_height());
    float2 uv = (float2(gid) + 0.5f) / grid;
    float amount = 1.0f;
    if (params.dissolve.x > 0.0f) {
        float y = (params.outputY + params.outputSize.y * uv.y) / params.dissolve.w;
        float start = 0.225f * y + 0.085f * abs(uv.x - 0.5f);
        amount = smoothstep(start, start + 0.53f, 1.0f - params.dissolve.x);
    }
    if (params.captured && amount <= 0.0f) {
        float4 field = float4(outgoing.sample(finishUV, uv));
        target.write(half4(min(max(field, 0.0f), float4(4, 4, 4, 1))), gid);
        return;
    }
    float2 old = float2(outgoing.get_width(), params.dissolve.z);
    float4 rim = float4(params.inputY, params.inputY + params.inputSize.y, params.across);
    float4 pastRim = float4(params.dissolve.y, params.dissolve.y + params.dissolve.z,
                            params.across.x, params.across.y / params.inputSize.x * old.x);
    float4 field = (amount < 1.0f && params.captured) ? float4(outgoing.sample(finishUV, uv)) : float4(0);
    float4 sum = 0;
    for (uint i = 0; i < 16; ++i) {
        float2 offset = (float2(i & 3, i >> 2) - 1.5f) * 0.25f;
        float2 v = uv + float2(offset.x - 0.31f * offset.y, offset.y + 0.31f * offset.x) / grid;
        float4 pixel = 0;
        if (amount > 0.0f) {
            float2 p = clamp(v * params.inputSize, float2(0.5f, params.rows.x - params.inputY),
                             float2(params.inputSize.x - 0.5f, params.rows.y - params.inputY));
            pixel += float4(finishOver(image, p + float2(0, params.inputY), rim, params.seamSide)) * amount;
        }
        if (amount < 1.0f) {
            float2 p = clamp(v * old, float2(0.5f, params.pastRows.x), float2(old.x - 0.5f, params.pastRows.y));
            pixel += (params.captured ? field : float4(finishOver(outgoing, p + float2(0, params.dissolve.y), pastRim, params.seamSide))) * (1.0f - amount);
        }
        sum += min(max(pixel, 0.0f), float4(4, 4, 4, 1));
    }
    target.write(half4(sum * 0.0625f), gid);
}

static inline __attribute__((always_inline)) bool finishBeyond(texture2d<half> own, float y, float side) {
    return side > 0.0f ? y > float(own.get_height()) - 0.5f : side < 0.0f && y < 0.5f;
}

static inline __attribute__((always_inline)) half4 finishShared(texture2d<half> own, texture2d<half> other, float2 p, float side, float2 map) {
    if (!finishBeyond(own, p.y, side)) return own.sample(finishPixels, p);
    float rows = own.get_height(), others = other.get_height();
    float edge = side > 0.0f ? rows - 0.5f : 0.5f;
    float depth = side * (p.y - edge);
    float x = p.x * map.x + map.y;
    if (depth >= 1.0f) return other.sample(finishPixels, float2(x, side > 0.0f ? p.y - rows : p.y + others));
    half4 near = own.sample(finishPixels, float2(p.x, edge));
    half4 next = other.sample(finishPixels, float2(x, side > 0.0f ? 0.5f : others - 0.5f));
    return mix(near, next, half(depth));
}

static float2 finishMap(float2 across, float width, texture2d<half> own, texture2d<half> other) {
    float others = other.get_width();
    return float2(across.x * others / float(own.get_width()), across.y / width * others);
}

template <bool joined>
static half4 finishTexel(texture2d<half> image, texture2d<half> other, float side, float2 map, float2 p) {
    return joined ? finishShared(image, other, p, side, map) : image.sample(finishPixels, p);
}

#pragma METAL fp math_mode(safe)

constant int finishTent = 1;
constant int finishCubic = 2;

template <int reach>
static float2 finishBell(float2 d) {
    d = abs(d);
    float2 skirt = max(float(reach) - d, 0.0f);
    if (reach == finishTent) return skirt;
    return select(skirt * skirt * skirt / 6.0f, 2.0f / 3.0f - d * d * (1.0f - 0.5f * d), d < 1.0f);
}

struct FinishPair {
    float2 at;
    float2 share;
};

template <int reach>
static FinishPair finishPair(float2 p, float2 breadth, int k) {
    float2 first = floor(p - float(reach) * breadth - 0.5f) + 1.5f + 2.0f * float(k);
    float2 a = finishBell<reach>((first - p) / breadth), b = finishBell<reach>((first + 1.0f - p) / breadth);
    return { first + b / max(a + b, 1e-6f), (a + b) / breadth };
}

template <bool joined, int reach>
static half4 finishBlend(texture2d<half> image, texture2d<half> other, float side, float2 map, float2 breadth, float2 p) {
    FinishPair taps[4];
    int2 pairs = reach * int2(breadth);
    for (int k = 0; k < max(pairs.x, pairs.y); k++) taps[k] = finishPair<reach>(p, breadth, k);
    float4 glow = 0.0f;
    for (int j = 0; j < pairs.y; j++) {
        for (int i = 0; i < pairs.x; i++) {
            float2 at = float2(taps[i].at.x, taps[j].at.y);
            glow += float4(finishTexel<joined>(image, other, side, map, at)) * (taps[i].share.x * taps[j].share.y);
        }
    }
    return half4(glow);
}

constant float finishScatterStep = 1.43f;

template <bool joined>
static half4 finishScatter(texture2d<half> image, texture2d<half> other, float side, float2 map, float2 p) {
    float2 a = float2(finishScatterStep, finishScatterStep);
    float2 b = float2(finishScatterStep, -finishScatterStep);
    half4 glow = finishTexel<joined>(image, other, side, map, p) * 4.0h;
    glow += finishTexel<joined>(image, other, side, map, p + a) + finishTexel<joined>(image, other, side, map, p - a);
    glow += finishTexel<joined>(image, other, side, map, p + b) + finishTexel<joined>(image, other, side, map, p - b);
    return glow * 0.125h;
}

template <bool joined>
static half4 finishCarry(texture2d<half> image, texture2d<half> other, float side, float2 map, float2 scale, float2 p) {
    if (scale.x <= 1.0f) return finishScatter<joined>(image, other, side, map, p);
    return scale.x > 2.0f ? finishBlend<joined, finishTent>(image, other, side, map, ceil(scale), p)
                          : finishBlend<joined, finishCubic>(image, other, side, map, ceil(scale), p);
}

static bool finishReaches(texture2d<half> image, float side, float2 scale, uint2 gid) {
    float reach = scale.x <= 1.0f ? finishScatterStep : (scale.x > 2.0f ? finishTent : finishCubic) * ceil(scale.y);
    return finishBeyond(image, (float(gid.y) + 0.5f) * scale.y + side * reach, side);
}

kernel void finishSpread(texture2d<half> image [[texture(0)]],
                         texture2d<half, access::write> target [[texture(2)]],
                         uint2 gid [[thread_position_in_grid]]) {
    float2 scale = float2(image.get_width(), image.get_height()) / float2(target.get_width(), target.get_height());
    target.write(finishCarry<false>(image, image, 0.0f, float2(1.0f, 0.0f), scale, (float2(gid) + 0.5f) * scale), gid);
}

kernel void finishSpreadJoined(texture2d<half> image [[texture(0)]],
                               texture2d<half, access::write> target [[texture(2)]],
                               texture2d<half> other [[texture(6)]],
                               constant FinishParameters &params [[buffer(0)]],
                               uint2 gid [[thread_position_in_grid]]) {
    float2 scale = float2(image.get_width(), image.get_height()) / float2(target.get_width(), target.get_height());
    float2 p = (float2(gid) + 0.5f) * scale;
    float2 map = finishMap(params.across, params.inputSize.x, image, other);
    half4 glow = finishCarry<false>(image, other, 0.0f, map, scale, p);
    if (finishReaches(image, params.seamSide, scale, gid)) glow = finishCarry<true>(image, other, params.seamSide, map, scale, p);
    target.write(glow, gid);
}

template <bool joined>
kernel void finishBlooming(texture2d<half> local [[texture(0)]],
                           texture2d<half, access::write> bloom [[texture(2)]],
                           texture2d<half> air [[texture(4)]],
                           texture2d<half> other [[texture(6)]],
                           constant FinishParameters &params [[buffer(0)]],
                           uint2 gid [[thread_position_in_grid]]) {
    float2 grid = float2(bloom.get_width(), bloom.get_height());
    float2 p = (float2(gid) + 0.5f) * float2(air.get_width(), air.get_height()) / grid;
    float side = params.seamSide;
    half4 middle = local.read(gid);
    half4 broad = joined && finishBeyond(air, p.y + side * float(finishCubic), side)
        ? finishBlend<true, finishCubic>(air, other, side, finishMap(params.across, params.inputSize.x, air, other), 1.0f, p)
        : finishBlend<false, finishCubic>(air, air, 0.0f, float2(1.0f, 0.0f), 1.0f, p);
    bloom.write(half4(middle.rgb * 0.36h + broad.rgb * 0.71h, middle.a), gid);
}

template [[host_name("finishBloom")]] kernel void finishBlooming<false>(
    texture2d<half>, texture2d<half, access::write>, texture2d<half>, texture2d<half>, constant FinishParameters &, uint2);
template [[host_name("finishBloomJoined")]] kernel void finishBlooming<true>(
    texture2d<half>, texture2d<half, access::write>, texture2d<half>, texture2d<half>, constant FinishParameters &, uint2);

#pragma METAL fp math_mode(fast)

struct FilmVertex {
    float4 position [[position]];
    float2 uv;
};

static inline __attribute__((always_inline)) FilmVertex finishPoint(float along, float x, constant FinishParameters &params) {
    float4 arc = params.bend;
    float4 viewer = params.viewer;
    float a = max(0.0f, arc.y - along) / arc.x;
    float height = arc.x * (1.0f - cos(a));
    float tangent = along + arc.x * (a - sin(a));
    float shift = height / (viewer.z - height);
    float projected = tangent + shift * (tangent - viewer.y);
    float sag = arc.x * (1.0f - cos(arc.y / arc.x));
    float span = 1.0f + (1.0f + abs(viewer.x)) * sag / (viewer.z - sag);
    float u = (x + (x - viewer.x) * shift) / span;
    float v = (projected - arc.w) / (arc.z - arc.w);
    float y = viewer.w * (2.0f * along / arc.z - 1.0f);
    return {float4(x, y, 0, 1), float2(0.5f + 0.5f * u, 0.5f + viewer.w * (0.5f - v))};
}

static inline __attribute__((always_inline)) FilmVertex finishFilmCorner(uint section, float x, constant FinishParameters &params) {
    float4 arc = params.bend;
    return finishPoint(section >= 9 ? arc.z : arc.y * float(section) * 0.125f, x, params);
}

vertex FilmVertex finishTriangle(uint vertexID [[vertex_id]], constant FinishParameters &params [[buffer(0)]]) {
    float4 arc = params.bend;
    if (arc.x == 0) {
        return {float4(vertexID == 1 ? 3.0f : -1.0f, vertexID == 2 ? 3.0f : -1.0f, 0, 1), float2(0)};
    }
    return finishFilmCorner(vertexID >> 1, (vertexID & 1) ? 1.0f : -1.0f, params);
}

constant uint finishBandSections = 19;

static FilmVertex finishBandCorner(uint section, float x, constant FinishParameters &params) {
    if (params.bend.x != 0) return finishFilmCorner(section, x, params);
    float reach = section < 9 ? 0.0f : ldexp(1.0f, int(section) - int(finishBandSections - 1));
    float y = params.seamSide > 0.0f ? 1.0f - reach : reach;
    return {float4(x, 1.0f - 2.0f * y, 0, 1), float2(0.5f + 0.5f * x, y)};
}

vertex FilmVertex finishTriangleBand(uint vertexID [[vertex_id]], constant FinishParameters &params [[buffer(0)]]) {
    float x = (vertexID & 1) ? 1.0f : -1.0f;
    uint last = 0;
    for (uint section = 0; section < finishBandSections; ++section) {
        if (finishBand(finishBandCorner(section, x, params).uv.y, params)) last = min(section + 1, finishBandSections - 1);
    }
    return finishBandCorner(min(vertexID >> 1, last), x, params);
}

template <bool across>
static float4 finishRestore(texture2d<half> image, float2 p, float2 rows, float4 seam) {
    float2 base = floor(p - 0.5f) + 0.5f;
    float2 f = p - base;
    float2 lobe = -0.5f * f * (1.0f - f);
    float2 right = lobe * f;
    float2 left = lobe - right;
    float2 q = base + f * (0.5f + f * (2.0f - 1.5f * f)) / (1.0f - lobe);
    q.y = clamp(q.y, rows.x, rows.y);
    half4 core = finishFetch<across>(image, q, seam);
    half3 west = finishFetch<across>(image, float2(base.x - 1.0f, q.y), seam).rgb;
    half3 east = finishFetch<across>(image, float2(base.x + 2.0f, q.y), seam).rgb;
    half3 north = finishTap<across>(image, float2(q.x, base.y - 1.0f), rows, seam);
    half3 south = finishTap<across>(image, float2(q.x, base.y + 2.0f), rows, seam);
    half3 detail = half(left.x) * (west - core.rgb) + half(right.x) * (east - core.rgb)
                 + half(left.y) * (north - core.rgb) + half(right.y) * (south - core.rgb);
    half3 room = max(core.rgb, 0.0h);
    return float4(float3(core.rgb) + float3(clamp(detail, -0.48h * room, 0.44h * room)) * 0.92f, core.a);
}

static inline __attribute__((always_inline)) float3 finishExpose(float3 light, float3 directRgb, float limit, bool isCinematic, float cinematicWeight) {
    float3 ink = light - min(light, 0.031f) * 0.31f;
    float peak = finishPeak(ink);
    if (peak <= 0.0f) return float3(0.0f);
    half3 hue = half3(ink / max(0.0001f, peak));
    if (isCinematic) {
        float s = peak;
        peak *= 0.72f + 0.425f * smoothstep(0.015f, 0.49f, s);
        if (s >= 0.0001f && isfinite(s)) {
            bool rMax = ink.r == s;
            bool gMax = !rMax && ink.g == s;
            half2 pair = rMax ? hue.gb : (gMax ? hue.rb : hue.rg);
            pair = powr(pair, half2(1.219h));
            hue = rMax ? half3(1.0h, pair.x, pair.y)
                       : (gMax ? half3(pair.x, 1.0h, pair.y)
                               : half3(pair.x, pair.y, 1.0h));
        } else {
            hue = powr(hue, half3(1.219h));
        }
    }
    if (peak <= 0.72f) return float3(hue) * peak;
    float roll = peak - 0.72f;
    float bright = 0.72f + roll / (1.0f + roll * 3.58f);
    float room = limit - 1.0f;
    float shoulder = bright;
    if (room > 0.0f) {
        float h = max(0.0f, finishPeak(directRgb) - 1.06f);
        if (h > 0.0f) {
            float extra = room * h * h / (h * h + (1.4f + room) * (1.0f + h));
            shoulder = min(peak, bright + extra);
        }
    }
    float white = roll / (roll + 4.2f + cinematicWeight * 14.8f + room * 2.5f);
    return float3(mix(hue, half3(1.0h), half(white))) * shoulder;
}

static inline __attribute__((always_inline)) float finishSeamDepth(texture2d<half> level, float y, float side) {
    return finishSeamRows(level.get_height(), y, side);
}

static inline __attribute__((always_inline)) half4 finishShine(texture2d<half> own, texture2d<half> other, float2 uv, float side, float2 map) {
    half4 plain = own.sample(finishUV, uv);
    float depth = finishSeamDepth(own, uv.y, side);
    if (depth <= 0.0f) return plain;
    float edge = (max(depth, 1.0f) - 0.5f) / float(other.get_height());
    half4 next = other.sample(finishUV, float2(uv.x * map.x + map.y, side > 0.0f ? edge : 1.0f - edge));
    return depth >= 1.0f ? next : mix(plain, next, half(depth));
}

template <bool seam>
static half4 finishLevel(texture2d<half> own, texture2d<half> other, float2 uv, float side, float2 map) {
    return seam ? finishShine(own, other, uv, side, map) : own.sample(finishUV, uv);
}

static float nearness(constant FinishPane &pane, float depth);

struct Depths {
    threadgroup const float *tile;
    int2 low;
};

static float nearAt(Depths depths, constant FinishPane &, int2 pixel) {
    int2 at = pixel - depths.low;
    return depths.tile[(at.y << 6) + at.x];
}

static float nearAt(depth2d<float> scene, constant FinishPane &pane, int2 pixel) {
    return nearness(pane, scene.read(uint2(pixel)));
}

static float4 blended(texture2d<half> carved, float2 uv) { return float4(carved.sample(finishUV, uv)); }

static float4 single(texture2d<half> carved, int2 pixel) { return float4(carved.read(uint2(pixel))); }

static int2 sizeOf(texture2d<half> carved) { return int2(carved.get_width(), carved.get_height()); }

static int4 finishRim(constant FinishParameters &params) {
    return int4(0, int(params.inputY), int(params.inputSize.x) - 1, int(params.inputY + params.inputSize.y) - 1);
}

static float greatest(float3 v) { return max(v.x, max(v.y, v.z)); }
static float3 alloy(float3 hue, float brass) {
    float warm = brass * smoothstep(0.35f, 2.2f, hue.x - hue.z), green = smoothstep(0.1f, 0.5f, hue.y - 0.5f * (hue.x + hue.z));
    float3 metal = mix(float3(0.82f, 1.0f, 1.2f), float3(1.66f, 0.92f, 0.3f), warm);
    return mix(metal, float3(0.62f, 1.12f, 0.92f), 0.85f * green * (1.0f - warm));
}
static float3 dressGlow(float3 look, float3 light) {
    float glow = greatest(light);
    float3 shine = light / max(glow, 1e-5f);
    return (1.0f - look.x - look.y - look.z) * light + glow * (look.x * 0.4f * mix(float3(1.07f, 1.0f, 0.88f), shine, 0.25f)
        + look.y * 0.7f * alloy(shine * 2.0f, 1.0f) + look.z * mix(float3(0.16f, 0.85f, 1.1f), shine, 0.1f));
}

static float least(float3 v) { return min(v.x, min(v.y, v.z)); }
static float nearness(constant FinishPane &pane, float depth) {
    float seen = min(depth, 0.999999f), held = pane.frame[2].w * (1.0f - (1.0f - seen) / (1.0f - pane.recede)) + pane.frame[3].w;
    return held > pane.front ? pane.frame[2].w * seen + pane.frame[3].w : held;
}
static float4 cluster(Depths depths, constant FinishPane &pane, int2 low, int2 over, int2 along) {
    return float4(nearAt(depths, pane, low), nearAt(depths, pane, low + over), nearAt(depths, pane, low + along), nearAt(depths, pane, low + over + along));
}
static float4 rowAt(Depths depths, constant FinishPane &pane, int2 pixel, int2 over, int2 along, int2 room, float here) {
    float4 row = float4(cluster(depths, pane, pixel - 2 * over, over, along).xy, cluster(depths, pane, pixel + over, over, along).xy);
    if (room.x < 1) row.xy = 2.0f * here - row.wz;
    else if (room.x < 2) row.x = 2.0f * row.y - here;
    if (room.y < 1) row.zw = 2.0f * here - row.yx;
    else if (room.y < 2) row.w = 2.0f * row.z - here;
    return row;
}
static float gentler(float back, float on) { return abs(on) <= abs(back) ? on : back; }
static float3 spotOf(constant FinishPane &pane, float2 at, float here) {
    return (pane.frame * float4(at, (here - pane.frame[3].w) / pane.frame[2].w, 1.0f)).xyz / here;
}
static float3 bearing(constant FinishPane &pane, float2 at, float here, float2 slope, float3 toward) {
    float3 normal = pane.facing * float3(slope, here - dot(slope, at));
    normal *= rsqrt(max(dot(normal, normal), 1e-20f));
    return dot(normal, toward) < 0.0f ? -normal : normal;
}
static float leaning(depth2d<float> scene, constant FinishPane &pane, int2 pixel, int2 over, int2 room, float here) {
    float2 last = float2(here), sum = float2(0.0f), held = float2(1.0f);
    float own = 0.0f;
    for (int reach = 8; reach < 25; reach += 8) {
        float2 next = float2(room.x < reach ? 1e9f : nearAt(scene, pane, pixel - reach * over), room.y < reach ? 1e9f : nearAt(scene, pane, pixel + reach * over));
        float2 slope = float2(last.x - next.x, next.y - last.y) / 8.0f;
        if (reach == 8) own = gentler(slope.x, slope.y);
        held *= 1.0f - smoothstep(float2(0.8f), float2(2.0f), abs(slope - own) * pane.focal / here);
        sum += float2(dot(held, slope), held.x + held.y);
        last = next;
    }
    return sum.x / sum.y;
}
static float4 relief(depth2d<float> scene, constant FinishPane &pane, float2 at, int4 rim) {
    int2 pixel = int2(at), over = int2(int(pane.stride), 0), up = over.yx;
    int4 room = int4(pixel - rim.xy, rim.zw - pixel) / over.x;
    float2 spotted = float2(pixel) + 0.5f;
    float here = nearAt(scene, pane, pixel);
    float2 slope = float2(leaning(scene, pane, pixel, over, room.xz, here), leaning(scene, pane, pixel, up, room.yw, here)) / pane.stride;
    return float4(bearing(pane, spotted, here, slope, normalize(pane.eye - spotOf(pane, spotted, here))), here);
}
static float strayed(constant FinishPane &pane, float4 wide, float here) { return abs(wide.w - here) * pane.focal * pane.stride / (4.0f * here); }
static float4 wideAt(texture2d<half> carved, constant FinishPane &pane, float2 uv, float here) {
    float4 wide = blended(carved, uv);
    if (strayed(pane, wide, here) < 2.0f) return wide;
    int2 last = sizeOf(carved) - 1, low = int2(floor(uv * float2(last + 1) - 0.5f));
    for (int k = 0; k < 4; k++) {
        float4 next = single(carved, clamp(low + int2(k & 1, k >> 1), int2(0), last));
        if (strayed(pane, next, here) < strayed(pane, wide, here)) wide = next;
    }
    return wide;
}
static float3 turnsOf(float4 row, float here) { return float3(row.x + here - 2.0f * row.y, row.y + row.z - 2.0f * here, here + row.w - 2.0f * row.z); }
static float peak(float3 turns) { return max(dot(max(turns, float3(0.0f)), float3(1.0f)), dot(max(-turns, float3(0.0f)), float3(1.0f))); }
static float2 slide(Depths depths, constant FinishPane &pane, int2 pixel, int2 over, int2 along, int2 room, float4 row, float here) {
    float4 steps = float4(row.y - row.x, here - row.y, row.z - here, row.w - row.z), size = abs(steps);
    float most = max(max(size.x, size.y), max(size.z, size.w));
    float3 start = size.y == most ? float3(-1.0f, row.y, steps.y) : size.z == most ? float3(0.0f, here, steps.z)
        : size.x == most ? float3(-2.0f, row.x, steps.x) : float3(1.0f, row.z, steps.w);
    int2 one = pixel + over * int(start.x);
    float2 length = float2(2.5f), lean = float2(0.0f);
    for (int side = 0; side < 2; side++) {
        float4 pair = cluster(depths, pane, one + along * (side == 0 ? -2 : 1), over, along);
        if (side == 0) pair = pair.zwxy;
        float2 kept = (pair.yw - pair.xz) * sign(start.z);
        bool first = kept.x <= 0.5f * abs(start.z), second = kept.y <= 0.5f * abs(start.z);
        int end = first ? 1 : 2;
        if (end > (side == 0 ? room.x : room.y) || !first && !second) continue;
        float2 ends = first ? pair.xy : pair.zw;
        length[side] = float(end) - 0.5f;
        lean[side] = abs(ends.y - start.y - start.z) > abs(ends.x - start.y) ? 0.5f : -0.5f;
    }
    float share = 2.0f * length.x / (length.x + length.y) - 1.0f;
    return float2(lean.y * max(0.0f, share) + lean.x * max(0.0f, -share), length.x + length.y);
}
static float4 stroke(float3 turns, float aside) {
    float3 ridge = max(-turns, float3(0.0f)), groove = max(turns, float3(0.0f)), share = clamp(0.75f - 0.5f * abs(float3(-1.0f, 0.0f, 1.0f) - aside), 0.0f, 0.5f);
    return float4(dot(ridge, float3(1.0f)), dot(ridge, share), dot(groove, float3(1.0f)), dot(groove, share));
}
static float grown(float light, float level, float power, float glow) {
    return max(level * pow(light / 0.18f, power), light * glow);
}
static float chrome(float up) {
    return mix(0.2f + 0.24f * smoothstep(-1.0f, 0.0f, up), mix(1.5f, 0.5f, smoothstep(0.02f, 0.7f, up)), smoothstep(-0.12f, 0.14f, up));
}
struct Shape { float3 spot, normal, smoothed, toward; float2 slope; float here, height, solid, form, ridge, bright, groove, dark; };
static Shape shapeAt(Depths depths, texture2d<half> carved, constant FinishPane &pane, float2 at, float2 uv, int4 rim, float airy, float tidy) {
    Shape shape;
    int2 pixel = int2(at);
    float2 spotted = float2(pixel) + 0.5f;
    float here = nearAt(depths, pane, pixel), reach = 1.0f / here;
    shape.here = here;
    shape.spot = spotOf(pane, spotted, here);
    shape.toward = normalize(pane.eye - shape.spot);
    shape.height = shape.spot.y - pane.ground;
    float away = length(shape.spot.xz), clear = here > nearness(pane, 0.999998f) ? 1.0f - airy : 0.0f;
    shape.solid = clear * (1.0f - smoothstep(120.0f, 330.0f, away));
    shape.form = clear * (1.0f - smoothstep(50.0f, 140.0f, away));
    shape.normal = float3(0.0f, 1.0f, 0.0f);
    shape.smoothed = shape.normal;
    shape.slope = float2(0.0f);
    shape.ridge = 0.0f;
    shape.bright = 0.0f;
    shape.groove = 0.0f;
    shape.dark = 0.0f;
    if (shape.solid <= 0.0f) return shape;
    int2 over = int2(int(pane.stride), 0), up = over.yx;
    int4 room = int4(pixel - rim.xy, rim.zw - pixel) / over.x;
    float4 row = rowAt(depths, pane, pixel, over, up, room.xz, here), column = rowAt(depths, pane, pixel, up, over, room.yw, here);
    shape.slope = float2(gentler(here - row.y, row.z - here), gentler(here - column.y, column.z - here)) / pane.stride;
    shape.normal = bearing(pane, spotted, here, shape.slope, shape.toward);
    float3 across = turnsOf(row, here), along = turnsOf(column, here);
    float pit = max(min(row.y, row.z), min(column.y, column.z)) - here, filled = 1.0f - smoothstep(0.4f, 1.5f, pit * reach * reach);
    float4 near = wideAt(carved, pane, uv, here);
    float3 wide = near.xyz;
    float broad = filled * (1.0f - smoothstep(2.0f, 8.0f, strayed(pane, near, here))) * smoothstep(0.35f, 0.85f, dot(shape.normal, wide));
    shape.smoothed = normalize(mix(0.25f * shape.normal + shape.toward, 0.4f * shape.normal + 1.8f * wide, broad));
    float2 most = float2(peak(across), peak(along));
    float litter = smoothstep(0.55f, 0.8f, wide.y) * (1.0f - smoothstep(1.5f, 3.4f, max(most.x, most.y) * reach * reach));
    float drawn = max(0.0f, 1.1f * shape.solid * mix(0.22f, 1.0f, tidy) * mix(0.4f, 1.0f, broad) * (1.0f - 0.92f * litter) - 0.1f);
    if (drawn <= 0.0f || max(most.x, most.y) * pane.focal < 0.4f * here) return shape;
    float2 aside = (fract(at) - 0.5f) / pane.stride, runs = float2(1.0f), amount = float2(dot(abs(across), float3(1.0f)), dot(abs(along), float3(1.0f)));
    bool lying = amount.y > amount.x;
    float2 slid = slide(depths, pane, pixel, lying ? up : over, lying ? over : up, lying ? room.xz : room.yw, lying ? column : row, here);
    if (lying) {
        aside.y -= slid.x;
        runs.y = slid.y;
    } else {
        aside.x -= slid.x;
        runs.x = slid.y;
    }
    float2 pull = amount * runs * runs;
    float4 drawing = mix(stroke(along, aside.y), stroke(across, aside.x), pull.x / (pull.x + pull.y));
    shape.ridge = drawing.x * pane.focal * reach;
    shape.bright = drawn * min(1.0f, 1.6f * drawing.y / max(drawing.x, 1e-12f));
    shape.groove = drawing.z * pane.focal * reach;
    shape.dark = filled * drawn * min(1.0f, 1.6f * drawing.w / max(drawing.z, 1e-12f));
    return shape;
}
static float3 clothe(constant FinishPane &pane, Shape shape, float3 direct, float sign, float chart, float shade) {
    float light = max(dot(direct, float3(0.24f, 0.68f, 0.08f)), 1e-5f);
    float3 hue = direct / light, shown = float3(0.0f);
    float ripe = 1.0f - least(hue) / max(greatest(hue), 1e-5f);
    if (pane.look.x > 0.0f) {
        float3 clay = float3(1.07f, 1.0f, 0.88f), paint = min(hue, float3(2.4f));
        float3 tint = mix(clay, paint, mix(0.1f, 0.75f, chart * smoothstep(0.2f, 0.65f, ripe)));
        float lit = 0.34f + 0.2f * (0.5f + 0.5f * shape.smoothed.y) + 0.78f * max(0.0f, dot(shape.smoothed, float3(-0.6212f, 0.6613f, 0.4208f)));
        float cut = 1.0f - 0.5f * smoothstep(0.6f, 3.2f, shape.groove) * shape.dark + 0.12f * smoothstep(0.7f, 3.2f, shape.ridge) * shape.bright;
        float3 carved = tint * grown(light, mix(0.48f, 0.42f, chart), mix(0.34f, 0.75f, chart), 0.7f) * mix(0.74f, lit, shape.form) * pow(max(shade, 0.62f), 2.4f) * cut;
        shown += pane.look.x * mix(carved, direct * mix(float3(1.0f), clay, 0.7f), sign);
    }
    if (pane.look.y > 0.0f) {
        float brass = 1.0f - 0.85f * shape.solid * (1.0f - smoothstep(0.4f, 2.4f, shape.height)) * smoothstep(0.6f, 0.95f, shape.smoothed.y);
        float3 metal = mix(alloy(hue, brass), clamp(mix(float3(1.0f), hue, 0.85f), 0.0f, 2.1f), 0.85f * chart * smoothstep(0.3f, 0.75f, ripe));
        float body = grown(light, 0.34f, 0.64f, 0.6f), up = 2.0f * dot(shape.smoothed, shape.toward) * shape.smoothed.y - shape.toward.y;
        float3 machined = metal * (body * mix(0.7f, mix(chrome(up), 0.9f, 0.6f * chart), shape.form) * (1.0f - 0.75f * smoothstep(0.5f, 2.2f, shape.groove) * shape.dark)
            + smoothstep(0.5f, 2.2f, shape.ridge) * shape.bright * (0.16f + 1.05f * body));
        shown += pane.look.y * mix(machined, mix(direct, light * float3(0.9f, 1.0f, 1.12f), 0.3f), sign);
    }
    if (pane.look.z > 0.0f) {
        float3 beam = float3(0.1f, 1.0f, 1.35f), own = min(hue, float3(2.6f)) * float3(0.7f, 1.0f, 1.2f);
        float3 ink = mix(beam, own, mix(0.08f, 0.85f, chart * smoothstep(0.25f, 0.6f, ripe)));
        float body = grown(light, 0.19f, 0.75f, 0.8f), edge = pow(1.0f - clamp(dot(shape.normal, shape.toward), 0.0f, 1.0f), 2.2f);
        float2 climb = abs(float2(pane.frame[0].y, pane.frame[1].y) + shape.slope * (pane.frame[2].y / pane.frame[2].w - shape.spot.y));
        float level = shape.spot.y / 1.1f, rise = max(climb.x, climb.y) / (1.1f * shape.here);
        float scan = (1.0f - smoothstep(0.3f, 1.4f, abs(level - floor(level + 0.5f)) / max(rise, 1e-4f))) * (1.0f - smoothstep(0.18f, 0.42f, rise))
            * smoothstep(0.02f, 0.1f, 1.0f - abs(shape.normal.y));
        float3 lines = beam * shape.solid * (0.11f * scan + 0.012f) + smoothstep(0.4f, 2.0f, shape.ridge) * shape.bright * ink * (0.46f + 0.8f * body);
        float3 beamed = ink * body * mix(0.6f, mix(0.5f, 0.95f, chart) + 1.4f * edge, shape.solid) * (1.0f - 0.5f * smoothstep(0.8f, 2.8f, shape.groove) * shape.dark) + lines;
        shown += pane.look.z * mix(beamed, mix(direct, light * float3(0.4f, 1.0f, 1.2f), 0.35f), sign);
    }
    return (1.0f - pane.look.x - pane.look.y - pane.look.z) * direct + shown;
}
static float3 dress(Depths depths, texture2d<half> carved, constant FinishPane &pane, float2 at, float2 uv, int4 rim, float3 direct, float code, float tidy, float shade) {
    float sign = 1.0f - smoothstep(0.2f, 0.7f, code), chart = 1.0f - smoothstep(0.86f, 0.97f, code), airy = smoothstep(1.0f, 1.94f, code);
    return clothe(pane, shapeAt(depths, carved, pane, at, uv, rim, airy, tidy), direct, sign, chart, shade);
}
static float3 dressVeil(constant FinishPane &pane, float3 veil) {
    Shape shape;
    shape.spot = float3(0.0f, 1e3f, 0.0f);
    shape.normal = float3(0.0f, 1.0f, 0.0f);
    shape.smoothed = shape.normal;
    shape.toward = shape.normal;
    shape.slope = float2(0.0f);
    shape.here = 1.0f;
    shape.height = 1e3f;
    shape.solid = 0.0f;
    shape.form = 0.0f;
    shape.ridge = 0.0f;
    shape.bright = 0.0f;
    shape.groove = 0.0f;
    shape.dark = 0.0f;
    return clothe(pane, shape, veil, 0.0f, 0.0f, 1.0f);
}

constant int2 dressTile = int2(32, 16);

kernel void finishDressLight(texture2d<half, access::read_write> fine [[texture(2)]],
                             constant FinishPane &pane [[buffer(3)]],
                             uint2 gid [[thread_position_in_grid]]) {
    half4 light = fine.read(gid);
    fine.write(half4(half3(dressGlow(pane.look, float3(light.rgb))), light.a), gid);
}

kernel void finishRelief(depth2d<float> map [[texture(1)]],
                         texture2d<half, access::write> carved [[texture(2)]],
                         constant FinishParameters &params [[buffer(0)]],
                         constant FinishPane &pane [[buffer(3)]],
                         uint2 gid [[thread_position_in_grid]]) {
    float2 uv = (float2(gid) + 0.5f) / float2(carved.get_width(), carved.get_height());
    carved.write(half4(relief(map, pane, finishDepthPlace(uv, params), finishRim(params))), gid);
}

kernel void finishDress(texture2d<half> image [[texture(0)]],
                        depth2d<float> map [[texture(1)]],
                        texture2d<half, access::write> worn [[texture(2)]],
                        texture2d<half> source [[texture(3)]],
                        texture2d<half> fine [[texture(4)]],
                        texture2d<half> bloom [[texture(5)]],
                        texture2d<half> carved [[texture(6)]],
                        constant FinishParameters &params [[buffer(0)]],
                        constant FinishPane &pane [[buffer(3)]],
                        uint2 gid [[thread_position_in_grid]],
                        uint2 group [[threadgroup_position_in_grid]],
                        uint2 crowd [[threads_per_threadgroup]],
                        uint id [[thread_index_in_threadgroup]]) {
    threadgroup float tile[64 * 26];
    constexpr sampler texels(coord::pixel, address::clamp_to_edge, filter::nearest);
    bool enhanced = params.enhanced > 0;
    float2 size = enhanced ? params.outputSize : params.inputSize, first = float2(group * uint2(dressTile)) + 0.5f;
    int2 border = int2(2 * int(pane.stride)), low = int2(finishDepthPlace(first / size, params)) - border;
    int2 blocks = (int2(finishDepthPlace((first + float2(crowd) - 1.0f) / size, params)) + border + 2 - low) / 2;
    Depths depths = { tile, low };
    for (int k = int(id); k < blocks.x * blocks.y; k += int(crowd.x * crowd.y)) {
        int2 corner = 2 * int2(k % blocks.x, k / blocks.x);
        float4 four = map.gather(texels, float2(low + corner) + 1.0f);
        threadgroup float *row = tile + (corner.y << 6) + corner.x;
        row[0] = nearness(pane, four.w);
        row[1] = nearness(pane, four.z);
        row[64] = nearness(pane, four.x);
        row[65] = nearness(pane, four.y);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    float2 uv = (float2(gid) + 0.5f) / size, at = finishDepthPlace(uv, params);
    uint2 place = enhanced ? gid : gid + uint2(0, uint(params.inputY));
    float4 lit = float4(image.read(place));
    float code = enhanced ? float(source.sample(finishPixels, at).a) : lit.a, shade = 1.0f, tidy = 1.0f;
    if (params.levels.x > 0.0f) {
        float broad = float(bloom.sample(finishUV, uv).a);
        shade = float(fine.sample(finishUV, uv).a) * 0.8f + broad * 0.2f;
        tidy = smoothstep(0.74f, 0.95f, broad);
    }
    float3 direct = dress(depths, carved, pane, at, uv, finishRim(params), max(lit.rgb, 0.0f) * shade, code, tidy, shade);
    worn.write(half4(half3(direct), 1.0h), place);
}

template <bool seam>
fragment half4 finishShaded(FilmVertex fragmentIn [[stage_in]],
                            texture2d<half> image [[texture(0)]],
                            texture2d<half> fine [[texture(1)]],
                            texture2d<half> bloom [[texture(2)]],
                            texture2d<half> source [[texture(4), function_constant(bindSource)]],
                            texture2d<half> haze [[texture(5), function_constant(bindHaze)]],
                            device float4 *curve [[buffer(1), function_constant(gradeMetered)]],
                            device half4 *output [[buffer(2), function_constant(gradeMetered)]],
                            constant FinishParameters &params [[buffer(0)]],
                            constant FinishPane &pane [[buffer(3), function_constant(wearsLook)]],
                            texture2d<half> fineAcross [[texture(6)]],
                            texture2d<half> bloomAcross [[texture(7)]],
                            texture2d<half> hazeAcross [[texture(9)]],
                            texture2d<half> imageAcross [[texture(10)]]) {
    bool curved = foldedGlow || params.bend.x > 0;
    float2 pixel = curved ? float2(0.0f) : fragmentIn.position.xy - float2(0, params.outputY);
    float2 uv = curved ? fragmentIn.uv : pixel / params.outputSize;
    float side = params.seamSide;
    float4 rim = float4(params.inputY, params.inputY + params.inputSize.y, params.across);
    if (seam && !finishBand(uv.y, params)) discard_fragment();
    float2 map = float2(params.across.x, params.across.y / params.inputSize.x);
    float4 src;
    if (directSample) {
        float2 p = uv * params.inputSize + float2(0, params.inputY);
        float2 rows = seam ? params.rows : params.inputY + float2(0.5f, params.inputSize.y - 0.5f);
        p.y = clamp(p.y, rows.x, rows.y);
        src = float4(image.sample(finishPixels, p));
        if (seam && finishCrossing(p, rim, side, finishBilinearReach)) src = float4(finishAcross(image, p, rim));
    } else if (restoreSample || fixedRestore) {
        float2 p = uv * params.inputSize + float2(0, params.inputY);
        float2 rows = seam ? params.rows : params.inputY + float2(0.5f, params.inputSize.y - 0.5f);
        src = finishRestore<false>(image, p, rows, rim);
        if (seam && finishCrossing(p, rim, side, finishRestoreReach)) src = finishRestore<true>(image, p, rows, rim);
    } else if (bindSource && params.enhanced > 0) {
        float2 e = uv * params.outputSize;
        src = curved ? float4(image.sample(finishPixels, e)) : float4(image.read(uint2(pixel)));
        if (seam && curved) src = float4(finishShared(image, imageAcross, e, side, finishMap(params.across, params.inputSize.x, image, imageAcross)));
        float2 p = clamp(uv * params.inputSize + params.jitter, 0.5f, params.inputSize - 0.5f);
        if (seam) p.y = clamp(uv.y * params.inputSize.y + params.jitter.y, params.rows.x - params.inputY, params.rows.y - params.inputY);
        p.y += params.inputY;
        src.a = (seam ? finishOver(source, p, rim, side) : source.sample(finishPixels, p)).a;
    } else if (!curved && all(params.inputSize == params.outputSize)) {
        src = float4(image.read(uint2(pixel.x, pixel.y + params.inputY)));
    } else {
        float2 p = uv * params.inputSize + float2(0, params.inputY);
        float2 rows = seam ? params.rows : params.inputY + float2(0.5f, params.inputSize.y - 0.5f);
        if (any(params.outputSize > params.inputSize)) {
            src = finishRestore<false>(image, p, rows, rim);
            if (seam && finishCrossing(p, rim, side, finishRestoreReach)) src = finishRestore<true>(image, p, rows, rim);
        } else {
            p.y = clamp(p.y, rows.x, rows.y);
            src = float4(image.sample(finishPixels, p));
            if (seam && finishCrossing(p, rim, side, finishBilinearReach)) src = float4(finishAcross(image, p, rim));
        }
    }
    float ceiling = fixedRestore ? 1.0f : params.ceiling;
    bool isCinematic = fixedRestore || params.cinematic > 0.0f;
    float3 direct = max(src.rgb, 0.0f);
    float3 glare = 0.0f;
    if (wearsLook) src.a = 1.0f;
    bool contrast = applyCavity && (params.cavity != 0 || shadowed);
    if (foldedGlow || params.intensity > 0) {
        if (contrast) {
            half4 micro = finishLevel<seam>(fine, fineAcross, uv, side, map);
            half4 broad = finishLevel<seam>(bloom, bloomAcross, uv, side, map);
            if (!wearsLook) direct *= float(micro.a * 0.8h + broad.a * 0.2h);
            glare = float3(micro.rgb * 0.17h + broad.rgb) * params.intensity;
        } else {
            half3 micro = finishLevel<seam>(fine, fineAcross, uv, side, map).rgb;
            half3 broad = finishLevel<seam>(bloom, bloomAcross, uv, side, map).rgb;
            glare = float3(micro * 0.17h + broad) * params.intensity;
        }
    } else if (contrast) {
        half4 micro = finishLevel<seam>(fine, fineAcross, uv, side, map);
        half4 broad = finishLevel<seam>(bloom, bloomAcross, uv, side, map);
        if (!wearsLook) direct *= float(micro.a * 0.8h + broad.a * 0.2h);
    }
    if (bindHaze && !foldedGlow && (params.defocus > 0.0f || params.dissolve.x > 0.0f)) {
        float level = params.defocus;
        if (params.dissolve.x > 0.0f) {
            float y = fragmentIn.position.y / params.dissolve.w;
            level = max(level, 1.0f - smoothstep(0.19f + 0.24f * y, 0.69f + 0.31f * y, 1.0f - params.dissolve.x));
        }
        if (level > 0.0f) {
            float4 veil = float4(finishLevel<seam>(haze, hazeAcross, uv, side, map));
            if (wearsLook) veil = float4(dressVeil(pane, veil.rgb), 1.0f);
            direct = mix(direct, veil.rgb, level);
            glare *= 1.0f - level;
            src.a = mix(saturate(src.a), veil.a, level);
        } else {
            src.a = saturate(src.a);
        }
    }
    float alpha = saturate(src.a + finishPeak(glare) * 1.3f);
    float3 light = direct + glare;
    if (alpha < 1.0f) {
        light /= max(0.0001f, alpha);
    }
    float3 mapped = finishExpose(light, direct, ceiling, isCinematic, params.cinematic);
    float3 outRgb = min(mapped, ceiling);
    if (alpha < 1.0f) {
        outRgb = outRgb * alpha + params.background.rgb * (1.0f - alpha);
    }
    half4 result = half4(half3(outRgb), 1.0h);
    if (gradeMetered) {
        gradeRecord(curve, output, uint2(fragmentIn.position.xy), uint(params.outputSize.x),
                    uint(params.outputSize.y), src, light, mapped, ceiling, result);
    }
    return result;
}

template [[host_name("finishFilm")]] fragment half4 finishShaded<false>(
    FilmVertex, texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>,
    device float4 *, device half4 *, constant FinishParameters &, constant FinishPane &,
    texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>);
template [[host_name("finishFilmSeam")]] fragment half4 finishShaded<true>(
    FilmVertex, texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>,
    device float4 *, device half4 *, constant FinishParameters &, constant FinishPane &,
    texture2d<half>, texture2d<half>, texture2d<half>, texture2d<half>);
