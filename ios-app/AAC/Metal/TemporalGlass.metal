#include <metal_stdlib>
using namespace metal;

struct TemporalGlassParameters {
    float4x4 previousFromCurrent;
    float2 jitter;
    float2 lastJitter;
    float2 size;
    float2 lastSize;
    uint top;
    uint reset;
    uint skyMode;
    float skySpread;
    float3x3 skyRay;
    float3x3 skyProject;
    float4 skyShift;
};

kernel void temporalGlassInputs(
    constant TemporalGlassParameters &p [[buffer(0)]],
    texture2d<half, access::read> scene [[texture(0)]],
    depth2d<float, access::read> sceneDepth [[texture(1)]],
    texture2d<half> history [[texture(2)]],
    texture2d<half, access::write> color [[texture(3)]],
    texture2d<float, access::write> depth [[texture(4)]],
    texture2d<half, access::write> motion [[texture(5)]],
    texture2d<half, access::write> reactive [[texture(6)]],
    uint2 pixel [[thread_position_in_grid]]
) {
    uint2 atlas = pixel + uint2(0, p.top);
    float z = sceneDepth.read(atlas);
    half4 rgba = scene.read(atlas);
    color.write(rgba, pixel);
    depth.write(float4(z), pixel);

    float2 size = p.size;
    float2 center = float2(pixel) + 0.5f;
    float2 ndc = ((center - p.jitter) / size - 0.5f) * float2(2, -2);
    float4 old;
    if (z == 1.0f && p.skyMode != 0) {
        float3 ray = float3(ndc, 1);
        if (p.skyMode == 2) {
            ray = p.skyRay * ray;
            float radius = max(length(ray.yz), 1e-8f);
            float4 shift = p.skyShift;
            float meridian = radius * shift.x - ray.x * shift.y;
            float2 turned = ray.yz * shift.z + float2(-ray.z, ray.y) * shift.w;
            ray = meridian > 0 ? float3(ray.x * shift.x + radius * shift.y, turned * (meridian / radius)) : float3(0);
        } else if (p.skyMode == 3) {
            ray = p.skyRay * ray;
            float4 shift = p.skyShift;
            float radius = length(ray.xz);
            float meridian = radius * shift.x - ray.y * shift.y;
            float around = atan2(ray.x, -ray.z) - shift.z;
            around -= rint(around / (2 * M_PI_F)) * (2 * M_PI_F);
            float longitude = shift.w + around * p.skySpread;
            ray = meridian > 0 && abs(around * p.skySpread) <= M_PI_F
                ? float3(meridian * sin(longitude), ray.y * shift.x + radius * shift.y, -meridian * cos(longitude))
                : float3(0);
        }
        float3 screen = p.skyProject * ray;
        old = float4(screen.xy, 0, screen.z);
    } else {
        old = p.previousFromCurrent * float4(ndc, 2 * z - 1, 1);
    }
    float2 delta = (old.xy / max(old.w, 1e-6f) - ndc) * float2(0.5f, -0.5f) * size;
    float2 sampleAt = (center + delta - p.jitter) * (p.lastSize / size) + p.lastJitter;
    bool valid = !p.reset && old.w > 1e-6f && abs(old.z) <= old.w &&
                 all(sampleAt >= 0.0f) && all(sampleAt < p.lastSize);
    motion.write(half4(valid ? half2(delta) : half2(0), 0, 0), pixel);
    if (!valid) {
        reactive.write(half4(1), pixel);
        return;
    }

    constexpr sampler linearPixel(coord::pixel, address::clamp_to_edge, filter::linear);
    float4 prior = float4(history.sample(linearPixel, clamp(sampleAt, float2(0.5f), p.lastSize - 0.5f)));
    float4 current = float4(rgba);
    float3 change = abs(current.rgb - prior.rgb) / (0.08f + max(abs(current.rgb), abs(prior.rgb)));
    float residual = smoothstep(0.06f, 0.32f, max3(change.r, change.g, change.b));
    float alpha = max(abs(current.a - prior.a) * 4, 4 * current.a * (1 - current.a));
    float heat = smoothstep(0.65f, 1.35f, current.r) * smoothstep(0.1f, 0.45f, current.r - current.g);
    float emission = smoothstep(1.0f, 2.0f, max3(current.r, current.g, current.b));
    reactive.write(half4(saturate(max(max(residual, alpha), max(heat, emission)))), pixel);
}
