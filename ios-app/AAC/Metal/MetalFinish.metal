#include <metal_stdlib>
using namespace metal;

struct FinishParameters {
    float2 inputSize;
    float inputY;
    float quality;
    float2 outputSize;
    float outputY;
    uint enhanced;
    float2 jitter;
    float ceiling;
    float cinematic;
    float intensity;
};

constexpr sampler finishPixels(coord::pixel, address::clamp_to_edge, filter::linear);
constexpr sampler finishUV(coord::normalized, address::clamp_to_edge, filter::linear);

static float3 finishColor(texture2d<half> image, float2 p, float2 rows) {
    p.y = clamp(p.y, rows.x, rows.y);
    return float3(image.sample(finishPixels, p).rgb);
}

static float finishPeak(float3 rgb) {
    return max(rgb.r, max(rgb.g, rgb.b));
}

static float finishCavity(depth2d<float> depth, int2 p, int2 offset, int2 rows, float center) {
    int2 low = int2(0, rows.x);
    int2 high = int2(depth.get_width() - 1, rows.y);
    float a = depth.read(uint2(clamp(p + offset, low, high)));
    float b = depth.read(uint2(clamp(p - offset, low, high)));
    constexpr float projectionScale = 3000.0f / (3000.0f - 5.0f);
    float2 slope = (center - float2(a, b)) / (projectionScale - center);
    float2 nearby = 1.0f - smoothstep(0.06f, 0.22f, abs(slope));
    float2 bend = clamp(slope * 78.0f, -1.0f, 1.0f) * nearby;
    return max(0.0f, bend.x + bend.y - 0.09f);
}

kernel void finishGather(texture2d<half> source [[texture(0)]],
                         depth2d<float> depth [[texture(1)]],
                         texture2d<half, access::write> fine [[texture(2)]],
                         texture2d<half> scene [[texture(3)]],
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
    if (params.quality >= 0.88f) {
        float4 center = float4(source.sample(finishPixels, p));
        int2 pos = int2(clamp(uv * params.inputSize + params.jitter, 0.5f, params.inputSize - 0.5f));
        pos.y += int(params.inputY);
        float z = depth.read(uint2(pos));
        float coverage = params.enhanced ? float(scene.read(uint2(pos)).a) : center.a;
        if (coverage > 0.75f && z < 1.0f) {
            int2 bounds = int2(params.inputY, params.inputY + params.inputSize.y - 1);
            float shade = finishCavity(depth, pos, int2(5, 2), bounds, z)
                        + finishCavity(depth, pos, int2(-4, 9), bounds, z)
                        + finishCavity(depth, pos, int2(14, -7), bounds, z);
            float detail = (dot(center.rgb, luma) - energy) / (energy + 0.07f);
            gain += clamp(detail * 0.095f, -0.07f, 0.08f) - min(0.56f, shade * 0.17f);
        }
    }
    float mask = smoothstep(0.45f, 1.7f, finishPeak(rgb)) * (0.4f + 0.6f * smoothstep(0.17f, 0.89f, energy));
    fine.write(half4(half3(min(rgb, 8.0f) * mask), half(gain)), gid);
}

kernel void finishSpread(texture2d<half> image [[texture(0)]],
                         texture2d<half, access::write> target [[texture(2)]],
                         uint2 gid [[thread_position_in_grid]]) {
    float2 scale = float2(image.get_width(), image.get_height()) / float2(target.get_width(), target.get_height());
    float2 p = (float2(gid) + 0.5f) * scale;
    float step = scale.x > 2.0f ? 2.35f : 1.43f;
    float2 a = float2(step, step);
    float2 b = float2(step, -step);
    half4 glow = image.sample(finishPixels, p) * 4.0h;
    glow += image.sample(finishPixels, p + a) + image.sample(finishPixels, p - a);
    glow += image.sample(finishPixels, p + b) + image.sample(finishPixels, p - b);
    target.write(glow * 0.125h, gid);
}

vertex float4 finishTriangle(uint vertexID [[vertex_id]]) {
    return float4(vertexID == 1 ? 3.0f : -1.0f, vertexID == 2 ? 3.0f : -1.0f, 0, 1);
}

static float4 finishRestore(texture2d<half> image, float2 p, float2 rows) {
    float2 base = floor(p - 0.5f) + 0.5f;
    float2 f = p - base;
    float2 left = -0.5f * f * (1.0f - f) * (1.0f - f);
    float2 right = 0.5f * f * f * (f - 1.0f);
    float2 q = base + f * (0.5f + f * (2.0f - 1.5f * f)) / (1.0f - left - right);
    q.y = clamp(q.y, rows.x, rows.y);
    float4 core = float4(image.sample(finishPixels, q));
    float3 west = finishColor(image, float2(base.x - 1, q.y), rows) - core.rgb;
    float3 east = finishColor(image, float2(base.x + 2, q.y), rows) - core.rgb;
    float3 north = finishColor(image, float2(q.x, base.y - 1), rows) - core.rgb;
    float3 south = finishColor(image, float2(q.x, base.y + 2), rows) - core.rgb;
    float3 detail = left.x * west + right.x * east + left.y * north + right.y * south;
    float3 room = min(max(core.rgb, 0.0f), abs(west) + abs(east) + abs(north) + abs(south));
    core.rgb += clamp(detail, -0.48f * room, 0.44f * room) * 0.92f;
    return core;
}

static float3 finishExpose(float3 light, float direct, float limit, float cinematic) {
    float3 ink = light - min(light, 0.031f) * 0.31f;
    float peak = finishPeak(ink);
    float3 hue = ink / max(0.0001f, peak);
    if (cinematic > 0) {
        peak *= 0.72f + 0.425f * smoothstep(0.015f, 0.49f, peak);
        hue = powr(hue, float3(1.219f));
    }
    float roll = max(0.0f, peak - 0.72f);
    float bright = 0.72f + roll / (1.0f + roll * 3.58f);
    float room = limit - 1.0f;
    float h = max(0.0f, direct - 1.06f);
    float extra = room * h * h / (h * h + (1.4f + room) * (1.0f + h));
    float shoulder = min(peak, bright + extra);
    float white = roll / (roll + 4.2f + cinematic * 14.8f + room * 2.5f);
    return mix(hue, float3(1.0f), white) * shoulder;
}

fragment half4 finishFilm(float4 position [[position]],
                          texture2d<half> image [[texture(0)]],
                          texture2d<half> fine [[texture(1)]],
                          texture2d<half> local [[texture(2)]],
                          texture2d<half> air [[texture(3)]],
                          texture2d<half> source [[texture(4)]],
                          constant FinishParameters &params [[buffer(0)]]) {
    float2 pixel = position.xy - float2(0, params.outputY);
    float2 uv = pixel / params.outputSize;
    float4 src;
    if (params.enhanced > 0) {
        src = float4(image.read(uint2(pixel)));
        float2 p = clamp(uv * params.inputSize + params.jitter, 0.5f, params.inputSize - 0.5f);
        src.a = source.sample(finishPixels, p + float2(0, params.inputY)).a;
    } else if (all(params.inputSize == params.outputSize)) {
        src = float4(image.read(uint2(pixel.x, pixel.y + params.inputY)));
    } else {
        float2 p = uv * params.inputSize + float2(0, params.inputY);
        float2 rows = params.inputY + float2(0.5f, params.inputSize.y - 0.5f);
        if (any(params.outputSize > params.inputSize)) {
            src = finishRestore(image, p, rows);
        } else {
            p.y = clamp(p.y, rows.x, rows.y);
            src = float4(image.sample(finishPixels, p));
        }
    }
    float ceiling = params.ceiling;
    float cinematic = params.cinematic;
    float3 direct = max(src.rgb, 0.0f);
    float3 glare = 0.0f;
    if (params.intensity > 0) {
        half4 micro = fine.sample(finishUV, uv);
        half4 middle = local.sample(finishUV, uv);
        half3 broad = air.sample(finishUV, uv).rgb;
        direct *= float(micro.a * 0.8h + middle.a * 0.2h);
        glare = float3(micro.rgb * 0.17h + middle.rgb * 0.36h + broad * 0.71h)
              * params.intensity;
    }
    float alpha = saturate(src.a + finishPeak(glare) * 1.3f);
    float3 light = (direct + glare) / max(0.0001f, alpha);
    float3 mapped = finishExpose(light, finishPeak(direct), ceiling, cinematic);
    return half4(half3(min(mapped, ceiling) * alpha), half(alpha));
}
