export const maximum = 1600 / 203;
const white = 1.055 * .5 ** .41666 - .055;
const span = (maximum + 1) / (maximum - 1);

export const encodeHighlights = `
  float encodeLight(float compressed, float base, float boundary, float pivot, float width, float cap) {
    if (base < boundary) return base;
    float bright = width * max(0., 2. * compressed - 1.);
    float rounded = bright >= .5 * (floor(cap) + cap) ? ceil(cap) : floor(bright + .5);
    return pivot + rounded;
  }
  vec3 highlightCodes(vec3 compressed, vec3 srgb, float alpha, float limit) {
    float count = floor(alpha * 255. + .5);
    float split = count * ${white};
    float boundary = .5 * (floor(split) + split);
    vec3 code = srgb * count;
    if (max(code.r, max(code.g,code.b)) < boundary) return srgb * alpha;
    float pivot = ceil(split);
    float width = (count - pivot) * ${span};
    float cap = width * (limit - 1.) / (limit + 1.);
    return vec3(encodeLight(compressed.r,code.r,boundary,pivot,width,cap),
                encodeLight(compressed.g,code.g,boundary,pivot,width,cap),
                encodeLight(compressed.b,code.b,boundary,pivot,width,cap)) / 255.;
  }
`;

export const decodeHighlights = `
  @group(0) @binding(1) var<uniform> ceiling: f32;

  fn expandLight(code: f32, pivot: f32, width: f32) -> f32 {
    let band = max(0.0, code - pivot) / width;
    let light = (1.0 + band) / (1.0 - band);
    return 1.055 * pow(light, 1.0 / 2.4) - 0.055;
  }
  fn resolveLight(channel: f32, code: f32, pivot: f32, width: f32, coverage: vec2f, cap: f32) -> f32 {
    if (code < pivot) { return expand(channel) * coverage.x; }
    return min(cap, expandLight(code, pivot, width) * coverage.y);
  }
  fn presentLight(pixel: vec4f) -> vec4f {
    let rgb = saturate(pixel.rgb / pixel.a);
    let count = round(pixel.a * 255.0);
    let pivot = ceil(count * ${white});
    let code = round(pixel.rgb * 255.0);
    if (all(code < vec3f(pivot))) {
      return vec4f(vec3f(expand(rgb.r), expand(rgb.g), expand(rgb.b)) * pixel.a, pixel.a);
    }
    let width = max(1.0, (count - pivot) * ${span});
    let bits = bitcast<u32>(pixel.a);
    let alpha = bitcast<f32>((bits + 4095u + ((bits >> 13u) & 1u)) & 0xffffe000u);
    let cap = bitcast<f32>(bitcast<u32>(ceiling * alpha) & 0xffffe000u);
    let coverage = vec2f(pixel.a, alpha);
    return vec4f(resolveLight(rgb.r, code.r, pivot, width, coverage, cap),
                 resolveLight(rgb.g, code.g, pivot, width, coverage, cap),
                 resolveLight(rgb.b, code.b, pivot, width, coverage, cap), alpha);
  }
`;
