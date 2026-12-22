import { cabinTrip, cableHeight, cableLength, stationX, stationZ, spanX, spanZ } from './lift-clock.js';
const sin = Math.sin,
  ex = spanX / cableLength,
  ez = -spanZ / cableLength;
const roofY = (u) => 1.48 - 0.92 * (u < 0.62 ? (0.62 - u) / 2.74 : (u - 0.62) / 2.84);
function rig(T) {
  const positions = [],
    parts = [],
    faces = [];
  let x = 0,
    y = 0,
    z = 0,
    side = 1;
  const locate = (t) => {
    x = stationX - spanX * t;
    z = stationZ + spanZ * t;
    y = cableHeight(t);
  };
  const vertex = (k, u, v, w) => (
    parts.push(u, v, w, k),
    positions.push(x + side * u * ex - w * ez, y + v, z + side * u * ez + w * ex),
    positions.length / 3 - 1
  );
  const quad = (a, b, c, d) => faces.push(a, b, c, c, d, a);
  for (const s of [0, 1]) {
    locate(s);
    side = s ? -1 : 1;
    const terminal = [
        [1.83, -0.35 - y],
        [3.46, -0.35 - y],
        [3.46, 0.56],
        [0.62, 1.48],
        [-2.12, 0.56],
        [-2.12, 0.09],
        [1.83, 0.09],
        [1.83, -4.24],
        [-2.12, -4.24],
        [-2.12, -4.58],
        [1.83, -4.58],
      ],
      st = positions.length / 3;
    for (const w of [-1.48, 1.48]) {
      const i = positions.length / 3;
      for (const [u, v] of terminal) vertex(1, u, v, w);
      quad(i, i + 1, i + 2, i + 6);
      quad(i + 6, i + 2, i + 4, i + 5);
      faces.push(i + 2, i + 3, i + 4);
      quad(i + 7, i + 8, i + 9, i + 10);
    }
    for (let j = 1; j < 11; j++) quad(st + j, st + ((j + 1) % 11), st + ((j + 1) % 11) + 11, st + j + 11);
  }
  side = 1;
  for (const pl of [1, -1])
    for (let s = 0; s <= 10; s++) {
      locate(s / 10);
      const a = vertex(0, 0, -0.073, -0.08 * pl);
      vertex(0, 0, 0.073, 0.08 * pl);
      if (s) quad(a - 2, a - 1, a + 1, a);
    }
  locate(0);
  const out = [
      [-1, -0.68],
      [-0.71, -1],
      [0.71, -1],
      [1, -0.68],
      [1, 0.68],
      [0.71, 1],
      [-0.71, 1],
      [-1, 0.68],
    ],
    carriageStart = positions.length / 3;
  for (const [v, w, d] of [
    [-4.14, 1.24, 1],
    [-3.73, 1.59, 1.28],
    [-1.83, 1.54, 1.22],
    [-1.49, 1.23, 0.95],
  ]) {
    const st = positions.length / 3;
    for (const [u, p] of out) vertex(2, u * w, v, p * d);
    if (st > carriageStart)
      for (let j = 0; j < 8; j++) quad(st + j - 8, st + j, st + ((j + 1) % 8), st + ((j + 1) % 8) - 8);
  }
  for (const i of [carriageStart, carriageStart + 24])
    for (let j = 1; j < 7; j++) faces.push(i, i + j, i + j + 1);
  const bar = positions.length / 3;
  for (const h of [-1.51, 0.04])
    for (const [u, w] of [
      [-1, -1],
      [-1, 1],
      [1, 1],
      [1, -1],
    ])
      vertex(3, u * (h < 0 ? 0.48 : 0.173), h, w * 0.104);
  for (let j = 0; j < 4; j++) quad(bar + j, bar + ((j + 1) % 4), bar + 4 + ((j + 1) % 4), bar + 4 + j);
  const farCount = faces.length;
  const beam = (k, u0, v0, w0, u1, v1, w1, rx, ry, rz, m = 15) => {
    const i = positions.length / 3;
    for (const [u, v, w] of [
      [u0, v0, w0],
      [u1, v1, w1],
    ])
      for (const [s, t] of [
        [-1, -1],
        [1, -1],
        [1, 1],
        [-1, 1],
      ])
        vertex(k, u + rx * s, v + ry * (rz ? s : t), w + rz * t);
    if (m & 16) quad(i, i + 1, i + 2, i + 3);
    if (m & 32) quad(i + 4, i + 5, i + 6, i + 7);
    for (let j = 0; j < 4; j++)
      if (m & (1 << j)) quad(i + j, i + ((j + 1) % 4), i + 4 + ((j + 1) % 4), i + 4 + j);
  };
  const column = (u, w, b, t, s, k = 4, m = 15) => beam(k, u, b, w, u, t, w, s, 0, s, m);
  const box = (k, u0, v0, u1, v1, ry, rz, w, m = 15) => beam(k, u0, v0, w, u1, v1, w, 0, ry, rz, m);
  const wheel = (k, u, v, w, r) => {
    const i = positions.length / 3;
    for (let j = 0; j < 6; j++) vertex(k, u + sin(j * 1.05 + 1.57) * r, v + sin(j * 1.05) * r, w);
    for (let j = 1; j < 5; j++) faces.push(i, i + j, i + j + 1);
  };
  for (let s = 0; s <= 10; s++) {
    locate(s / 10);
    const a = vertex(0, 0, -0.29, 0);
    vertex(0, 0, -0.22, 0);
    if (s) quad(a - 2, a - 1, a + 1, a);
  }
  locate(0);
  box(2, -0.75, -1.4, 0.75, -1.4, 0.1, 0.52, 0, 62);
  for (const s of [-1, 1]) beam(3, s * 0.82, -1.48, 0, s * 0.24, -0.58, 0, 0.05, 0, 0.05);
  box(3, -0.78, -0.18, 0.78, -0.18, 0.05, 0.06, 0, 63);
  for (const u of [-0.58, -0.19, 0.19, 0.58]) wheel(3, u, -0.04, 0, 0.125);
  for (const stop of [0, 1]) {
    locate(stop);
    side = stop ? -1 : 1;
    for (const w of [-1.53, 1.53]) {
      const m = !stop && w > 0 ? 15 : 7;
      for (const t of [
        [4, -2.2, -4.54, 3.5, -4.54, 0.08, 0.06],
        [5, -2.3, 0.58, 0.62, 1.53, 0.08, 0.1],
        [5, 0.62, 1.53, 3.62, 0.58, 0.08, 0.1],
        [4, -2.05, 0.08, 3.5, 0.08, 0.06, 0.08],
      ])
        box(...t, w, m);
      column(1.89, w, -4.6, 0.3, 0.1, 4, m);
      beam(4, -0.4, -4.54, w, 1.95, -6.36, w, 0.1, 0, 0.07, m);
      column(-0.4, w, -4.8, -4.48, 0.14, 7, m);
      for (const u of stop ? [-1.3, 1.4] : w > 0 ? [-1.66, -0.22, 1.3, 3.04] : []) {
        column(u, w, -0.28, -0.02, 0.07, 6, 14);
        if (!stop) column(u, w, -0.02, 0.04, 0.12, 7, 47);
      }
    }
    beam(5, 0.62, 1.54, -1.67, 0.62, 1.54, 1.67, 0.11, 0.1, 0, stop ? 15 : 63);
    for (const w of [-1, 1]) column(3.48, w, -5.9, 0.18, 0.1, 4, 7);
    box(7, -2.32, 0.06, 1.78, 0.06, 0.03, 0.05, 0);
    for (const w of [-0.095, 0.095]) wheel(7, -2.16, -0.17, w, 0.19);
    if (stop) continue;
    column(-2.06, 1.53, -0.24, -0.04, 0.05, 6, 31);
    column(0.62, 1.5, 0.16, 1.44, 0.07, 4, 7);
    for (const u of [2, 3.26]) column(u, 1.53, -8.66, -5.82, 0.08, 4, 7);
    for (const u of [-2, -0.1, 1.72]) column(u, 1.47, -4.24, -3.84, 0.03, 7, 5);
    for (const u of [-0.76, 2.02]) box(4, 0.62, 0.54, u, 1, 0.06, 0.05, 1.5, 7);
    for (const t of [
      [4, -2.08, -3.84, 1.78, -3.84, 0.03, 0.04, 1.47],
      [5, 1.86, -5.78, 3.44, -5.78, 0.08, 0.4, 1.8],
      [6, 2.32, -5.95, 2.98, -5.95, 0.05, 0.06, 1.6],
    ])
      box(...t);
    for (const s of [0, 1])
      box(4, 1.94, -8.18 + 0.17 * s, 3.35, -8.18 + 0.17 * s, 0.09, 0.5 - 0.26 * s, 1.86);
    for (const u of [-1.18, 2.48])
      beam(4, u, roofY(u) + 0.08, -1.48, u, roofY(u) + 0.08, 1.48, 0.05, 0.05, 0, 7);
    for (const d of [-1, 1])
      for (let j = 0; j < 11; j++) {
        const a = positions.length / 3,
          w = -1.58 + j * 0.316,
          e = .06 + .13 * sin(.314 * j) + .035 * sin(1.83 * j + d),
          rc = .69 + .15 * sin(w * 2.1 + d) + .056 * sin(5.3 * w - d);
        for (const s of [0, rc * 0.6, rc])
          vertex(8, 0.62 + d * 2.78 * s, roofY(0.62 + d * 2.78 * s) + (s < rc ? e : 0.026), w);
        if (j) {
          quad(a - 3, a - 2, a + 1, a);
          quad(a - 2, a - 1, a + 2, a + 1);
        }
      }
    for (let k = 0; k < 8; k++) {
      const u = -1.9 + k * 0.74,
        v = roofY(u) - 0.03,
        dw = k % 2 ? 0.03 : -0.03;
      faces.push(
        vertex(9, u - 0.045, v, 1.62 - dw),
        vertex(9, u + 0.045, v, 1.62 + dw),
        vertex(9, u, v - 0.28 - 0.09 * (k % 3), 1.62),
      );
    }
  }
  const g = new T.BufferGeometry();
  g.setAttribute('position', new T.Float32BufferAttribute(positions, 3));
  g.setAttribute('component', new T.Float32BufferAttribute(parts, 4));
  g.setIndex(faces);
  g.userData.farCount = farCount;
  g.setDrawRange(0, farCount);
  return g;
}
const vertexShader = `
  attribute vec4 component;
  uniform vec4 tram;
  varying vec3 valley, sightline;
  varying vec4 part;
  void main() {
    part = component;
    valley = position;
    if (component.w > 1.5 && component.w < 3.5) {
      float s = sin(tram.w), c = cos(tram.w);
      valley.xz = tram.xz + mat2(.958286, -.285805, .285805, .958286) *
                                vec2(component.x * c - component.y * s, component.z);
      valley.y = tram.y + component.x * s + component.y * c;
    }
    vec3 mv = (modelViewMatrix * vec4(valley, 1.)).xyz;
    mat3 m = mat3(modelViewMatrix);
    sightline = (-mv * m) / vec3(dot(m[0], m[0]), dot(m[1], m[1]), dot(m[2], m[2]));
    gl_Position = projectionMatrix * vec4(mv, 1.);
  }
`;

const fragmentShader = `
  varying vec3 valley, sightline;
  varying vec4 part;
  uniform vec4 tram;
  uniform float buildup, clock, sunrise;
  const vec3 sky = vec3(.37, .5, .75), amber = vec3(1.6, .7, .18), iron = vec3(.07, .09, .12),
             cedar = vec3(.12, .05, .02), cream = vec3(.88, .8, .62), sunlight = vec3(1.62, 1.04, .62);
  vec3 sun;
  float ramp(float a, float b, float x) {
    float t = clamp((x - a) / (b - a), 0., 1.);
    return t * t * (3. - 2. * t);
  }
  float within(float a, float b, float x) {
    return step(a, x) * step(x, b);
  }
  float hash(vec2 p) {
    p = fract(p * .103);
    return fract(dot(p, p.yx + 19.) * 23.);
  }
  vec3 toCable(vec3 d, float s) {
    return vec3(s * (.958286 * d.x - .285805 * d.z), d.y, .285805 * d.x + .958286 * d.z);
  }
  vec3 alpineSky(vec3 r) {
    float g = max(0., dot(r, sun));
    return sky * mix(.35, 1.3, ramp(-.25, .35, r.y)) + amber * .65 * exp(-abs(r.y) * 7.) * (.3 + .7 * g) +
           pow(g, 20.);
  }
  vec3 glass(vec3 c, vec3 N, vec3 V) {
    return mix(c, alpineSky(reflect(-V, N)), .18 + .72 * pow(1. - clamp(dot(N, V), 0., 1.), 3.5));
  }
  float spokes(vec2 d, float sp) {
    float l = length(d);
    return .3 + .7 * max(ramp(.74, .88, l) + ramp(.32, .2, l),
                         abs(cos((atan(d.y, l < .001 ? .001 : d.x) + sp) * 3.)) * .7);
  }
  float mitten(vec3 q, float wave) {
    vec2 elbow = q.xy - vec2(.21, .015);
    vec2 direction = vec2(sin(wave), cos(wave));
    float h = dot(elbow, direction);
    float spread = length(elbow - direction * clamp(h, 0., .38));
    return ramp(.095, .05, spread) * ramp(.21, .09, abs(q.z));
  }
  float passenger(vec3 p, vec3 r, vec3 c, float sw, out vec3 q) {
    float t = dot(c.xz - p.xz, r.xz) / max(.04, dot(r.xz, r.xz));
    q = p + r * t - c;
    float x = length(q.xz - vec2(sw * .5, 0.));
    return within(.05, 2.2, t) * max(ramp(.12, .09, length(vec2(length(q.xz - vec2(sw, 0.)), (q.y - .3) * .85))),
                                     max(ramp(.25, .21, length(vec2(x, max(0., q.y - .04) * 1.4))),
                                         ramp(.06, .04, x) * within(.06, .24, q.y)));
  }
  void main() {
    vec3 V = normalize(sightline), n = normalize(cross(dFdx(valley), dFdy(valley)) + vec3(0., 1e-6, 0.));
    if (dot(n, V) < 0.)
      n = -n;
    sun = normalize(vec3(-.85, .36 + .05 * sunrise, .33 + .06 * sunrise));
    vec3 N = n, albedo = iron, emission = vec3(0.);
    float y = part.y, k = part.w, st = valley.x > -20. ? 1. : -1., a = abs(part.z) > .99 ? part.x : part.z,
          roughness = .74, metallic = 0., ao = .85, shade = 1., snow = 0., cabinShade = 1.;
    bool terminal = k > .5 && k < 1.5;
    bool stationDetail = k > 3.5, nonTimberDetail = k > 5.5;
    bool shingles = terminal && n.y > .35 && y > .5;
    vec3 timber = vec3(0.);
    if ((terminal || stationDetail) && !shingles) {
      if (!nonTimberDetail) {
        float wy = y * 3.1;
        timber = cedar * (1.7 + .9 * hash(vec2(floor(a * .9), floor(wy))) + .4 * sin(wy * 10. + sin(a * 2.5))) *
                 (1. - .4 * ramp(.43, .49, abs(fract(wy) - .5)));
      }
      vec3 ray = toCable(sun, st), belowCar = valley - tram.xyz + vec3(0., 2.82, 0.);
      vec2 sl = ray.xz / ray.y;
      vec2 d1 = abs(part.xz + sl * (.56 - y) - vec2(.65, 0.)) - vec2(2.93, 1.62),
           d2 = abs(part.xz + sl * (-4.58 - y) - vec2(-.14, 0.)) - vec2(2.02, 1.54);
      shade = 1. - .75 * ramp(.15, -.15, min(y < .55 ? max(d1.x, d1.y) : 1., y < -4.59 ? max(d2.x, d2.y) : 1.));
      if (terminal)
        cabinShade = 1. - .68 * ramp(2., 1.1, length(belowCar.xz)) * ramp(1.3, .4, abs(belowCar.y + .9));
      float tG = dot(-belowCar, sun);
      shade = min(shade, 1. - .82 * ramp(1.65, .95, length(belowCar + sun * max(0., tG))) * ramp(0., .5, tG));
    }
    if (k > 8.5) {
      float f = pow(max(0., 1. - dot(n, V)), 3.);
      albedo = mix(sky * 1.2, vec3(1.), .4 + .6 * f);
      emission = sky * .5 * f + .1;
      roughness = .06;
    } else if (k > 7.5) {
      ao = .6 + .4 * n.y;
      float bank = abs(part.x - .62);
      float frost = sin(3.7 * part.z + 1.9 * part.x) + .36 * sin(part.z * 8. + part.x * 3.);
      N = normalize(n + vec3(.12 * frost, 0., .08 * cos(5. * part.x + frost)));
      albedo = iron * 1.22;
      snow = .58 + .42 * ramp(2.15, 1.3, bank + .36 * frost);
    } else if (k > 6.5 || within(2.5, 3.5, k) > .5) {
      bool p = k > 6.5;
      roughness = .26;
      metallic = .82;
      albedo = iron * 1.5;
      snow = ramp(.6, .9, n.y) * .35;
      if (p ? part.x < -1.9 && abs(y + .17) < .23 : y > -.17 && abs(part.z) < .01)
        albedo = iron * (.5 + 4. * spokes(p ? vec2(part.x + 2.16, y + .17) / .19
                                            : vec2(mod(part.x + .78, .39) - .195, y + .04) / .125,
                                          -tram.x * (p ? 4.4 * st : 5.2)));
    } else if (nonTimberDetail) {
      emission = part.x < -1.92 ? mix(amber * 1.5, vec3(.14, 2.1, .68),
                                      ramp(.04, .4, min(abs(tram.x - 7.65), abs(tram.x + 49.35))))
                                : amber * 1.5 * (.95 + .05 * sin(clock * 2. + part.x * 4.));
      albedo *= 0.;
    } else if (stationDetail) {
      albedo = timber;
      ao = .55 + .45 * ramp(-4.6, -3., y);
      snow = ramp(k > 4.5 ? .35 : .65, .88, n.y) * (.55 + .45 * buildup) * step(-8.4, y);
    } else if (terminal) {
      albedo = timber;
      if (y > .075) {
        if (shingles) {
          float px = part.x - .62, sd = sign(px), sD = abs(px), c = sD * 4.6, row = floor(c),
                cc = part.z * 3.8 + .5 * mod(row, 2.), fx = fract(cc) - .5, sc = fract(c) + .9 * fx * fx,
                lp = fract(sc);
          albedo = cedar * (1. + 2. * hash(vec2(floor(cc), row + floor(sc))));
          float dl = (.69 + .15 * sin(part.z * 2.1 + sd) + .056 * sin(part.z * 5.3 - sd)) * 2.78;
          ao = (.42 + .58 * ramp(0., .26, lp)) * (.74 + .26 * ramp(.49, .36, abs(fx))) *
               (1. - .45 * ramp(.3, 0., abs(sD - dl)));
          N = normalize(n + vec3(st * .958286, 0., -st * .285805) * (sd * .22 * ramp(.72, .98, lp)));
          snow = ramp(.18, 0., lp) * (.2 + .2 * buildup)
               + ramp(dl + .47, dl - .02, sD + .14 * sin(part.z * 5.2 + sD)) * (.41 + .3 * buildup);
        } else {
          float rf = step(.38, abs(fract(a * 1.7) - .5));
          albedo *= (.68 + .34 * rf) * (.58 + .42 * step(.15 + .05 * sin(a * 12.), y));
          ao = .45 + .55 * ramp(.56, .12, y);
          emission = amber * (.2 * exp(-4. * abs(y - .08)) * step(0., part.z) * (.55 + .45 * sin(a * 3.8)) +
                              .72 * step(abs(abs(part.x - .62) - .24), .11) * within(.88, 1.16, y));
        }
      } else if (y > -4.21) {
        float wf = step(1.46, abs(part.z)), cx = wf > .5 ? part.x - 2.64 : part.z, wX = wf > .5 ? .68 : 1.12;
        float gl = within(-3.52, -.48, y) * step(abs(cx), wX) * step(abs(fract(cx * 1.46) - .5), .44) *
                   step(.04, abs(y + 1.22));
        ao = (.52 + .48 * ramp(.06, -1.1, y)) * cabinShade;
        snow = within(-3.58, -3.5, y) * step(abs(cx), wX);
        if (gl > .01) {
          vec3 rS = -normalize(toCable(V, st)), ip = part.xyz + rS * 1.1, q;
          float operatorMask = passenger(part.xyz, rS, vec3(2.64, -2.5, .42), .02 * sin(clock), q);
          vec3 rm = mix(cedar * .56 + amber * (.15 + .92 * exp(-1.9 * length(ip - vec3(2.64, -1.26, .26)))),
                        iron * .28 + amber * .19 * ramp(.1, .45, q.y), operatorMask) *
                    (.55 + .45 * step(-2.65, ip.y));
          float rails = ramp(.04, .013, abs(fract(ip.y * .97 + .3) - .5));
          rm *= (1. - .53 * rails) * (.68 + .32 * ramp(.0, .44, wX - abs(cx)));
          rm += amber * (.36 * exp(-12. * abs(y + 1.34)) + .23 * exp(-9. * abs(y + .67)));
          emission = glass(rm, normalize(n + vec3(0., .22 + .037 * sin(9.2 * cx), 0.)), V) * gl;
          albedo *= 1. - gl;
          snow *= 1. - gl;
        }
      } else if (y > -4.59) {
        if (n.y > .45) {
          albedo = mix(timber * (1. - .35 * ramp(.42, .49, abs(fract(part.z * 4.8) - .5))), amber * .55,
                       within(-2.05, -1.9, part.x) * .8);
          ao = cabinShade * (.62 + .38 * ramp(1.83, 1.25, part.x));
          snow = clamp(ramp(-1.1, -1.85, part.x) + ramp(.9, 1.38, abs(part.z)) - .15 +
                           .12 * sin(part.x * 2. + part.z * 3.),
                       0., 1.) *
                 (.65 + .35 * buildup) * cabinShade;
          emission = amber * .35 * exp(-1.2 * (1.83 - part.x)) * ramp(1.5, .2, abs(part.z)) * cabinShade;
        } else {
          roughness = .3;
          metallic = .75;
          ao = .55;
        }
      } else {
        float sy = y * 2.65, dk = floor(sy), ax = a * 1.5 + .5 * mod(dk, 2.), fy = fract(sy) - .5,
              m = ramp(.42, .47, max(abs(fract(ax) - .5), abs(fy)));
        albedo =
            iron * (2.2 + 2. * hash(vec2(floor(ax), dk))) * (1. - .65 * m) * (.55 + .45 * ramp(-8.8, -7.4, y));
        N = normalize(n + vec3(0., sign(fy) * ramp(.35, .46, abs(fy)) * .25, 0.));
        ao = .46 + .54 * ramp(-4.58, -5.7, y);
        snow = ramp(.38, .46, fy) * (.2 + .3 * buildup) * step(-8.1, y);
        if (part.z > 1.47 && st > 0.) {
          float dx = abs(part.x - 2.64);
          if (dx < .58 && within(-8.4, -5.8, y) > .5) {
            float dg = within(.04, .45, dx) * within(-7.5, -6.1, y) * step(.04, abs(y + 6.55));
            albedo = timber * (1. - dg);
            snow = 0.;
            emission = glass(amber * .7, n, V) * dg;
          }
          emission += amber * .25 * exp(-2.4 * length(vec2(dx, y + 5.96)));
        }
      }
    } else if (k > 1.5 && k < 2.5) {
      vec2 uv = abs(part.xz);
      float al = uv.x > 1.5 ? part.z : part.x, ch = ramp(.03, .01, abs(abs(y + 3.34) - .08));
      albedo = mix(mix(vec3(.5, .02, .01), cream, ramp(.06, .02, abs(y + 3.34))) *
                       (1. - .5 * ramp(.025, .008, abs(al)) * step(y, -1.95)),
                   iron * 6.5, ch);
      roughness = .15;
      metallic = mix(.08, .92, ch);
      ao = .64 + .36 * ramp(-4.14, -3.45, y);
      if (y > -1.84) {
        albedo = iron * 4.5;
        roughness = .22;
        metallic = .75;
        snow = ramp(.55, .88, n.y) * (.38 + .45 * buildup);
      } else if (within(-3.09, -2.03, y) > .5) {
        float sw = tram.w;
        vec3 vl = toCable(V, 1.), ry = -normalize(vec3(vl.x + vl.y * sw, vl.y - vl.x * sw, vl.z)),
             ip = part.xyz + ry * 1.25;
        float fill = ramp(-4.45, -2.26, ip.y);
        float trim = ramp(.02, .078, min(abs(ip.x), abs(abs(ip.x) - .92)));
        vec3 cab = mix(iron * .4, amber * (.12 + .65 * fill), .31 + .69 * trim);
        cab += amber * (.63 * exp(-15. * abs(y + 2.09)) + .28 * exp(-21. * abs(ip.y + 3.62)));
        for (float j = -1.; j < 2.; j += 2.) {
          vec3 q;
          float m = passenger(part.xyz, ry, vec3(j * .52, -3.29, .4 + .1 * j),
                              -sw * .6 + .03 * sin(clock * (1.3 + .2 * j) + j), q);
          if (j < 0.) {
            float greet = ramp(4.8, .08, min(abs(tram.x - 7.65), abs(tram.x + 49.35)));
            float arm = mix(2.97, .27 + .56 * sin(9.1 * clock), greet);
            m = max(m, mitten(q, arm));
          }
          cab = mix(cab,
                    mix(j > 0. ? vec3(.025, .095, .14) : vec3(.21, .043, .027), iron * .23, ramp(.13, .23, q.y)) +
                        amber * .27 * ramp(.29, .44, q.y),
                    m);
        }
        cab = mix(cab, iron,
                  step(abs(fract(al + .45) - .5 + (y + 2.) * sw * 2.), .03) * within(-2.32, -2.04, y) * .6);
        float p = ramp(.03, .06, abs(al)) * ramp(.04, .07, abs(abs(al) - 1.02)) *
                  ramp(.02, .05, min(y + 3.09, -2.03 - y));
        albedo = iron * (1. - p);
        roughness = .24;
        metallic = .82 * (1. - p);
        vec3 pane = normalize(n + vec3(0., .27 + .48 * (y + 2.56), .035 * sin(5. * al)));
        vec3 glint = reflect(-V, pane);
        float line = .15 + .035 * sin(17. * glint.x + 5. * glint.z);
        vec3 frost = sky * ramp(.0, .08, glint.y - line) * (.55 + .45 * ramp(.5, .1, glint.y));
        emission = (glass(cab, pane, V) + .53 * frost) * p;
      }
      vec2 cs = abs(vec2(al, y + 3.65));
      if (max(cs.x, cs.y) < .12)
        albedo = mix(albedo, cream, step(min(cs.x, cs.y), .03));
      emission += amber * 1.1 * step(1.03, uv.x) * step(1.12, uv.y) * within(-1.98, -1.9, y);
    } else {
      albedo = iron * (1. + .3 * sin(valley.x * 34. + step(y, -.16) * tram.x * 22.));
      roughness = .22;
      metallic = .88;
    }
    float diffuse = max(0., dot(N, sun)) * shade, front = clamp(dot(N, V), 0., 1.);
    vec3 f0 = mix(vec3(.04), albedo, metallic), F = f0 + (1. - f0) * pow(1. - front, 4.);
    vec3 paint = albedo * (sunlight * diffuse + sky * .72 * (.52 + .48 * N.y) * ao) * (1. - .65 * metallic) +
                 (sunlight * pow(max(0., dot(N, normalize(sun + V))), mix(96., 10., roughness)) * diffuse *
                      (1. - .8 * roughness) +
                  alpineSky(reflect(-V, N)) * (1. - roughness) * ao) *
                     F;
    if (snow > .005) {
      float dr = sin(part.x * 2. + sin(part.z * 2.5));
      vec3 Ns = normalize(N + vec3(dr * .14, .05, sin(part.z * 3.5 + part.x) * .12));
      float sl = ramp(.04, .68, dot(Ns, sun)) * shade;
      paint = mix(paint,
                  (mix(sky * .35, sky * .92, ramp(.08, .72, Ns.y)) + sunlight * .42 * sl) * (.92 + .16 * dr) *
                          (.52 + .48 * ao) +
                      ramp(.97, 1., hash(floor(part.xz * 19.))) * sl,
                  snow);
    }
    gl_FragColor = vec4(paint + emission, 1.);
#include <tonemapping_fragment>
#include <colorspace_fragment>
  }
`;

const cabinHalf = 1.3, hangerTop = .21;
function track(T) {
  const positions = [], faces = [];
  for (let s = 0; s <= 10; s++) {
    const t = s / 10;
    for (const w of [-cabinHalf, cabinHalf]) positions.push(stationX - spanX * t - w * ez, cableHeight(t) + hangerTop, stationZ + spanZ * t + w * ex);
    if (s) faces.push(2 * s - 2, 2 * s - 1, 2 * s + 1, 2 * s + 1, 2 * s, 2 * s - 2);
  }
  const g = new T.BufferGeometry();
  g.setAttribute('position', new T.Float32BufferAttribute(positions, 3));
  g.setIndex(faces);
  return g;
}

export function tramway(T, uniforms) {
  const tram = { value: new T.Vector4() };
  const material = new T.ShaderMaterial({
    side: T.DoubleSide,
    uniforms: { ...uniforms, tram },
    vertexShader,
    fragmentShader,
  });
  function update(time) {
    const t = cabinTrip(time),
      i = Math.min(9, Math.floor(10 * t)),
      u = 10 * t - i;
    const sw = Math.min(1, 15 * t, 15 * (1 - t));
    tram.value.set(
      stationX - spanX * t,
      cableHeight(i / 10) * (1 - u) + cableHeight((i + 1) / 10) * u,
      stationZ + spanZ * t,
      sw ? (0.031 * sin(2.6 * time) + 0.014 * sin(0.94 * time)) * sw : 0,
    );
  }
  update(0);
  const mesh = new T.Mesh(rig(T), material);
  mesh.userData.track = () => track(T);
  return { tram, update, mesh };
}
