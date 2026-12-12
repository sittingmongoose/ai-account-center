#include <metal_stdlib>
using namespace metal;

struct TemporalGlassParameters {
    float4x4 previousFromCurrent;
    float2 jitter;
    float2 lastJitter;
    uint top;
    uint reset;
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

    float2 size = float2(color.get_width(), color.get_height());
    float2 center = float2(pixel) + 0.5f;
    float2 ndc = ((center - p.jitter) / size - 0.5f) * float2(2, -2);
    float4 old = p.previousFromCurrent * float4(ndc, 2 * z - 1, 1);
    float2 delta = (old.xy / max(old.w, 1e-6f) - ndc) * float2(0.5f, -0.5f) * size;
    float2 sampleAt = center + delta + p.lastJitter - p.jitter;
    bool valid = !p.reset && old.w > 1e-6f && abs(old.z) <= old.w &&
                 all(sampleAt >= 0.0f) && all(sampleAt < size);
    motion.write(half4(valid ? half2(delta) : half2(0), 0, 0), pixel);
    if (!valid) {
        reactive.write(half4(1), pixel);
        return;
    }

    constexpr sampler linearPixel(coord::pixel, address::clamp_to_edge, filter::linear);
    float4 prior = float4(history.sample(linearPixel, sampleAt));
    float4 current = float4(rgba);
    float3 change = abs(current.rgb - prior.rgb) / (0.08f + max(abs(current.rgb), abs(prior.rgb)));
    float residual = smoothstep(0.06f, 0.32f, max3(change.r, change.g, change.b));
    float alpha = max(abs(current.a - prior.a) * 4, 4 * current.a * (1 - current.a));
    float heat = smoothstep(0.65f, 1.35f, current.r) * smoothstep(0.1f, 0.45f, current.r - current.g);
    float emission = smoothstep(1.0f, 2.0f, max3(current.r, current.g, current.b));
    reactive.write(half4(saturate(max(max(residual, alpha), max(heat, emission)))), pixel);
}
