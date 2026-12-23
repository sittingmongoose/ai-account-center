import * as THREE from 'three';

const weights = {
  cinematic: [0, 0, 0],
  sculpted: [1, 0, 0],
  mechanical: [0, 1, 0],
  holographic: [0, 0, 1],
};
export const lookOf = style => new THREE.Vector3(...weights[style] ?? weights.cinematic);
export const dressed = look => look.x > 0 || look.y > 0 || look.z > 0;

export const glowing = `
  float greatest(vec3 v) { return max(v.x, max(v.y, v.z)); }
  vec3 alloy(vec3 hue, float brass) {
    float warm = brass * smoothstep(.35, 2.2, hue.x - hue.z), green = smoothstep(.1, .5, hue.y - .5 * (hue.x + hue.z));
    vec3 metal = mix(vec3(.82, 1., 1.2), vec3(1.66, .92, .3), warm);
    return mix(metal, vec3(.62, 1.12, .92), .85 * green * (1. - warm));
  }
  vec3 dressGlow(vec3 look, vec3 light) {
    float glow = greatest(light);
    vec3 shine = light / max(glow, 1e-5);
    return (1. - look.x - look.y - look.z) * light + glow * (look.x * .4 * mix(vec3(1.07, 1., .88), shine, .25)
      + look.y * .7 * alloy(shine * 2., 1.) + look.z * mix(vec3(.16, .85, 1.1), shine, .1));
  }
`;

export const dressing = `${glowing}
  float least(vec3 v) { return min(v.x, min(v.y, v.z)); }
  float nearness(Pane pane, float depth) {
    float seen = min(depth, .999999), held = pane.frame[2].w * (1. - (1. - seen) / (1. - pane.recede)) + pane.frame[3].w;
    return held > pane.front ? pane.frame[2].w * seen + pane.frame[3].w : held;
  }
  vec4 cluster(sampler2D depths, Pane pane, ivec2 low, ivec2 over, ivec2 along) {
    return vec4(nearAt(depths, pane, low), nearAt(depths, pane, low + over), nearAt(depths, pane, low + along), nearAt(depths, pane, low + over + along));
  }
  vec4 rowAt(sampler2D depths, Pane pane, ivec2 pixel, ivec2 over, ivec2 along, ivec2 room, float here) {
    vec4 row = vec4(cluster(depths, pane, pixel - 2 * over, over, along).xy, cluster(depths, pane, pixel + over, over, along).xy);
    if (room.x < 1) row.xy = 2. * here - row.wz;
    else if (room.x < 2) row.x = 2. * row.y - here;
    if (room.y < 1) row.zw = 2. * here - row.yx;
    else if (room.y < 2) row.w = 2. * row.z - here;
    return row;
  }
  float gentler(float back, float on) { return abs(on) <= abs(back) ? on : back; }
  vec3 spotOf(Pane pane, vec2 at, float here) {
    return (pane.frame * vec4(at, (here - pane.frame[3].w) / pane.frame[2].w, 1.)).xyz / here;
  }
  vec3 bearing(Pane pane, vec2 at, float here, vec2 slope, vec3 toward) {
    vec3 normal = pane.facing * vec3(slope, here - dot(slope, at));
    normal *= inversesqrt(max(dot(normal, normal), 1e-20));
    return dot(normal, toward) < 0. ? -normal : normal;
  }
  float leaning(sampler2D scene, Pane pane, ivec2 pixel, ivec2 over, ivec2 room, float here) {
    vec2 last = vec2(here), sum = vec2(0.), held = vec2(1.);
    float own = 0.;
    for (int reach = 8; reach < 25; reach += 8) {
      vec2 next = vec2(room.x < reach ? 1e9 : nearAt(scene, pane, pixel - reach * over), room.y < reach ? 1e9 : nearAt(scene, pane, pixel + reach * over));
      vec2 slope = vec2(last.x - next.x, next.y - last.y) / 8.;
      if (reach == 8) own = gentler(slope.x, slope.y);
      held *= 1. - smoothstep(vec2(.8), vec2(2.), abs(slope - own) * pane.focal / here);
      sum += vec2(dot(held, slope), held.x + held.y);
      last = next;
    }
    return sum.x / sum.y;
  }
  vec4 relief(sampler2D scene, Pane pane, vec2 at, ivec4 rim) {
    ivec2 pixel = ivec2(at), over = ivec2(int(pane.stride), 0), up = over.yx;
    ivec4 room = ivec4(pixel - rim.xy, rim.zw - pixel) / over.x;
    vec2 spotted = vec2(pixel) + .5;
    float here = nearAt(scene, pane, pixel);
    vec2 slope = vec2(leaning(scene, pane, pixel, over, room.xz, here), leaning(scene, pane, pixel, up, room.yw, here)) / pane.stride;
    return vec4(bearing(pane, spotted, here, slope, normalize(pane.eye - spotOf(pane, spotted, here))), here);
  }
  float strayed(Pane pane, vec4 wide, float here) { return abs(wide.w - here) * pane.focal * pane.stride / (4. * here); }
  vec4 wideAt(sampler2D carved, Pane pane, vec2 uv, float here) {
    vec4 wide = blended(carved, uv);
    if (strayed(pane, wide, here) < 2.) return wide;
    ivec2 last = sizeOf(carved) - 1, low = ivec2(floor(uv * vec2(last + 1) - .5));
    for (int k = 0; k < 4; k++) {
      vec4 next = single(carved, clamp(low + ivec2(k & 1, k >> 1), ivec2(0), last));
      if (strayed(pane, next, here) < strayed(pane, wide, here)) wide = next;
    }
    return wide;
  }
  vec3 turnsOf(vec4 row, float here) { return vec3(row.x + here - 2. * row.y, row.y + row.z - 2. * here, here + row.w - 2. * row.z); }
  float peak(vec3 turns) { return max(dot(max(turns, vec3(0.)), vec3(1.)), dot(max(-turns, vec3(0.)), vec3(1.))); }
  vec2 slide(sampler2D depths, Pane pane, ivec2 pixel, ivec2 over, ivec2 along, ivec2 room, vec4 row, float here) {
    vec4 steps = vec4(row.y - row.x, here - row.y, row.z - here, row.w - row.z), size = abs(steps);
    float most = max(max(size.x, size.y), max(size.z, size.w));
    vec3 start = size.y == most ? vec3(-1., row.y, steps.y) : size.z == most ? vec3(0., here, steps.z)
      : size.x == most ? vec3(-2., row.x, steps.x) : vec3(1., row.z, steps.w);
    ivec2 one = pixel + over * int(start.x);
    vec2 length = vec2(2.5), lean = vec2(0.);
    for (int side = 0; side < 2; side++) {
      vec4 pair = cluster(depths, pane, one + along * (side == 0 ? -2 : 1), over, along);
      if (side == 0) pair = pair.zwxy;
      vec2 kept = (pair.yw - pair.xz) * sign(start.z);
      bool first = kept.x <= .5 * abs(start.z), second = kept.y <= .5 * abs(start.z);
      int end = first ? 1 : 2;
      if (end > (side == 0 ? room.x : room.y) || !first && !second) continue;
      vec2 ends = first ? pair.xy : pair.zw;
      length[side] = float(end) - .5;
      lean[side] = abs(ends.y - start.y - start.z) > abs(ends.x - start.y) ? .5 : -.5;
    }
    float share = 2. * length.x / (length.x + length.y) - 1.;
    return vec2(lean.y * max(0., share) + lean.x * max(0., -share), length.x + length.y);
  }
  vec4 stroke(vec3 turns, float aside) {
    vec3 ridge = max(-turns, vec3(0.)), groove = max(turns, vec3(0.)), share = clamp(.75 - .5 * abs(vec3(-1., 0., 1.) - aside), 0., .5);
    return vec4(dot(ridge, vec3(1.)), dot(ridge, share), dot(groove, vec3(1.)), dot(groove, share));
  }
  float grown(float light, float level, float power, float glow) {
    return max(level * pow(light / .18, power), light * glow);
  }
  float chrome(float up) {
    return mix(.2 + .24 * smoothstep(-1., 0., up), mix(1.5, .5, smoothstep(.02, .7, up)), smoothstep(-.12, .14, up));
  }
  struct Shape { vec3 spot, normal, smoothed, toward; vec2 slope; float here, height, solid, form, ridge, bright, groove, dark; };
  Shape shapeAt(sampler2D depths, sampler2D carved, Pane pane, vec2 at, vec2 uv, ivec4 rim, float airy, float tidy) {
    Shape shape;
    ivec2 pixel = ivec2(at);
    vec2 spotted = vec2(pixel) + .5;
    float here = nearAt(depths, pane, pixel), reach = 1. / here;
    shape.here = here;
    shape.spot = spotOf(pane, spotted, here);
    shape.toward = normalize(pane.eye - shape.spot);
    shape.height = shape.spot.y - pane.ground;
    float away = length(shape.spot.xz), clear = here > nearness(pane, .999998) ? 1. - airy : 0.;
    shape.solid = clear * (1. - smoothstep(120., 330., away));
    shape.form = clear * (1. - smoothstep(50., 140., away));
    shape.normal = vec3(0., 1., 0.);
    shape.smoothed = shape.normal;
    shape.slope = vec2(0.);
    shape.ridge = 0.;
    shape.bright = 0.;
    shape.groove = 0.;
    shape.dark = 0.;
    if (shape.solid <= 0.) return shape;
    ivec2 over = ivec2(int(pane.stride), 0), up = over.yx;
    ivec4 room = ivec4(pixel - rim.xy, rim.zw - pixel) / over.x;
    vec4 row = rowAt(depths, pane, pixel, over, up, room.xz, here), column = rowAt(depths, pane, pixel, up, over, room.yw, here);
    shape.slope = vec2(gentler(here - row.y, row.z - here), gentler(here - column.y, column.z - here)) / pane.stride;
    shape.normal = bearing(pane, spotted, here, shape.slope, shape.toward);
    vec3 across = turnsOf(row, here), along = turnsOf(column, here);
    float pit = max(min(row.y, row.z), min(column.y, column.z)) - here, filled = 1. - smoothstep(.4, 1.5, pit * reach * reach);
    vec4 near = wideAt(carved, pane, uv, here);
    vec3 wide = near.xyz;
    float broad = filled * (1. - smoothstep(2., 8., strayed(pane, near, here))) * smoothstep(.35, .85, dot(shape.normal, wide));
    shape.smoothed = normalize(mix(.25 * shape.normal + shape.toward, .4 * shape.normal + 1.8 * wide, broad));
    vec2 most = vec2(peak(across), peak(along));
    float litter = smoothstep(.55, .8, wide.y) * (1. - smoothstep(1.5, 3.4, max(most.x, most.y) * reach * reach));
    float drawn = max(0., 1.1 * shape.solid * mix(.22, 1., tidy) * mix(.4, 1., broad) * (1. - .92 * litter) - .1);
    if (drawn <= 0. || max(most.x, most.y) * pane.focal < .4 * here) return shape;
    vec2 aside = (fract(at) - .5) / pane.stride, runs = vec2(1.), amount = vec2(dot(abs(across), vec3(1.)), dot(abs(along), vec3(1.)));
    bool lying = amount.y > amount.x;
    vec2 slid = slide(depths, pane, pixel, lying ? up : over, lying ? over : up, lying ? room.xz : room.yw, lying ? column : row, here);
    if (lying) {
      aside.y -= slid.x;
      runs.y = slid.y;
    } else {
      aside.x -= slid.x;
      runs.x = slid.y;
    }
    vec2 pull = amount * runs * runs;
    vec4 drawing = mix(stroke(along, aside.y), stroke(across, aside.x), pull.x / (pull.x + pull.y));
    shape.ridge = drawing.x * pane.focal * reach;
    shape.bright = drawn * min(1., 1.6 * drawing.y / max(drawing.x, 1e-12));
    shape.groove = drawing.z * pane.focal * reach;
    shape.dark = filled * drawn * min(1., 1.6 * drawing.w / max(drawing.z, 1e-12));
    return shape;
  }
  vec3 clothe(Pane pane, Shape shape, vec3 direct, float sign, float chart, float shade) {
    float light = max(dot(direct, vec3(.24, .68, .08)), 1e-5);
    vec3 hue = direct / light, shown = vec3(0.);
    float ripe = 1. - least(hue) / max(greatest(hue), 1e-5);
    if (pane.look.x > 0.) {
      vec3 clay = vec3(1.07, 1., .88), paint = min(hue, vec3(2.4));
      vec3 tint = mix(clay, paint, mix(.1, .75, chart * smoothstep(.2, .65, ripe)));
      float lit = .34 + .2 * (.5 + .5 * shape.smoothed.y) + .78 * max(0., dot(shape.smoothed, vec3(-.6212, .6613, .4208)));
      float cut = 1. - .5 * smoothstep(.6, 3.2, shape.groove) * shape.dark + .12 * smoothstep(.7, 3.2, shape.ridge) * shape.bright;
      vec3 carved = tint * grown(light, mix(.48, .42, chart), mix(.34, .75, chart), .7) * mix(.74, lit, shape.form) * pow(max(shade, .62), 2.4) * cut;
      shown += pane.look.x * mix(carved, direct * mix(vec3(1.), clay, .7), sign);
    }
    if (pane.look.y > 0.) {
      float brass = 1. - .85 * shape.solid * (1. - smoothstep(.4, 2.4, shape.height)) * smoothstep(.6, .95, shape.smoothed.y);
      vec3 metal = mix(alloy(hue, brass), clamp(mix(vec3(1.), hue, .85), 0., 2.1), .85 * chart * smoothstep(.3, .75, ripe));
      float body = grown(light, .34, .64, .6), up = 2. * dot(shape.smoothed, shape.toward) * shape.smoothed.y - shape.toward.y;
      vec3 machined = metal * (body * mix(.7, mix(chrome(up), .9, .6 * chart), shape.form) * (1. - .75 * smoothstep(.5, 2.2, shape.groove) * shape.dark)
        + smoothstep(.5, 2.2, shape.ridge) * shape.bright * (.16 + 1.05 * body));
      shown += pane.look.y * mix(machined, mix(direct, light * vec3(.9, 1., 1.12), .3), sign);
    }
    if (pane.look.z > 0.) {
      vec3 beam = vec3(.1, 1., 1.35), own = min(hue, vec3(2.6)) * vec3(.7, 1., 1.2);
      vec3 ink = mix(beam, own, mix(.08, .85, chart * smoothstep(.25, .6, ripe)));
      float body = grown(light, .19, .75, .8), edge = pow(1. - clamp(dot(shape.normal, shape.toward), 0., 1.), 2.2);
      vec2 climb = abs(vec2(pane.frame[0].y, pane.frame[1].y) + shape.slope * (pane.frame[2].y / pane.frame[2].w - shape.spot.y));
      float level = shape.spot.y / 1.1, rise = max(climb.x, climb.y) / (1.1 * shape.here);
      float scan = (1. - smoothstep(.3, 1.4, abs(level - floor(level + .5)) / max(rise, 1e-4))) * (1. - smoothstep(.18, .42, rise))
        * smoothstep(.02, .1, 1. - abs(shape.normal.y));
      vec3 lines = beam * shape.solid * (.11 * scan + .012) + smoothstep(.4, 2., shape.ridge) * shape.bright * ink * (.46 + .8 * body);
      vec3 beamed = ink * body * mix(.6, mix(.5, .95, chart) + 1.4 * edge, shape.solid) * (1. - .5 * smoothstep(.8, 2.8, shape.groove) * shape.dark) + lines;
      shown += pane.look.z * mix(beamed, mix(direct, light * vec3(.4, 1., 1.2), .35), sign);
    }
    return (1. - pane.look.x - pane.look.y - pane.look.z) * direct + shown;
  }
  vec3 dress(sampler2D depths, sampler2D carved, Pane pane, vec2 at, vec2 uv, ivec4 rim, vec3 direct, float code, float tidy, float shade) {
    float sign = 1. - smoothstep(.2, .7, code), chart = 1. - smoothstep(.86, .97, code), airy = smoothstep(1., 1.94, code);
    return clothe(pane, shapeAt(depths, carved, pane, at, uv, rim, airy, tidy), direct, sign, chart, shade);
  }
  vec3 dressVeil(Pane pane, vec3 veil) {
    Shape shape;
    shape.spot = vec3(0., 1e3, 0.);
    shape.normal = vec3(0., 1., 0.);
    shape.smoothed = shape.normal;
    shape.toward = shape.normal;
    shape.slope = vec2(0.);
    shape.here = 1.;
    shape.height = 1e3;
    shape.solid = 0.;
    shape.form = 0.;
    shape.ridge = 0.;
    shape.bright = 0.;
    shape.groove = 0.;
    shape.dark = 0.;
    return clothe(pane, shape, veil, 0., 0., 1.);
  }
`;

const solid = ({ transparent, blending }) => !transparent || blending === THREE.NoBlending;
const seeThrough = ({ transparent, depthWrite, blending }) => transparent && !depthWrite && blending === THREE.NormalBlending;

export const roles = ['none', 'chart', 'sign', 'air', 'light'];

function castFor({ material: skin, renderOrder, userData, parent }) {
  let { reads } = userData, inside = false;
  for (let at = parent; at; at = at.parent) {
    reads ||= at.userData.reads;
    inside ||= at.userData.world;
  }
  if (!inside) return 'none';
  if (skin.blending === THREE.AdditiveBlending) return 'light';
  const clear = seeThrough(skin);
  if (reads) return clear ? 'sign' : solid(skin) ? 'chart' : 'none';
  if (!clear) return 'none';
  return !skin.toneMapped ? 'sign' : renderOrder >= 0 || userData.billows ? 'air' : 'none';
}

export function roleOf(node) {
  const role = node.userData.role ??= castFor(node);
  return solid(node.material) === (role === 'chart') ? role : 'none';
}

export function castRoles(scene) {
  scene.traverse(node => { if (node.material) roleOf(node); });
}

const chartShare = .8;
const codes = {
  chart: [THREE.ConstantAlphaFactor, THREE.ZeroFactor],
  sign: [THREE.ZeroFactor, THREE.OneMinusSrcAlphaFactor],
  air: [THREE.OneFactor, THREE.OneFactor],
  light: [THREE.ZeroFactor, THREE.OneFactor],
};

export function wardrobe() {
  const worn = new Map();
  function takeOff(skin) {
    skin.removeEventListener('dispose', thrownAway);
    Object.assign(skin, worn.get(skin));
    worn.delete(skin);
  }
  function thrownAway({ target }) { takeOff(target); }
  function wear(node) {
    const { material: skin } = node;
    if (!skin || worn.has(skin)) return;
    const role = roleOf(node), code = codes[role];
    if (!code) return;
    const { blending, blendSrc, blendDst, blendSrcAlpha, blendDstAlpha, blendAlpha } = skin;
    worn.set(skin, { blending, blendSrc, blendDst, blendSrcAlpha, blendDstAlpha, blendAlpha });
    skin.addEventListener('dispose', thrownAway);
    Object.assign(skin, {
      blending: THREE.CustomBlending,
      blendSrc: role === 'chart' || skin.premultipliedAlpha ? THREE.OneFactor : THREE.SrcAlphaFactor,
      blendDst: role === 'chart' ? THREE.ZeroFactor : role === 'light' ? THREE.OneFactor : THREE.OneMinusSrcAlphaFactor,
      blendSrcAlpha: code[0], blendDstAlpha: code[1], blendAlpha: chartShare,
    });
  }
  return {
    putBack() { for (const skin of worn.keys()) takeOff(skin); },
    dress({ root, expanded }) {
      root.traverseVisible(wear);
      expanded.traverseVisible(wear);
    },
  };
}

const middle = new THREE.Vector3(), place = new THREE.Vector3();
function chartDistance({ targets, root }, camera) {
  middle.set(0, 0, 0);
  for (const node of targets.keys()) middle.add(place.setFromMatrixPosition(node.matrixWorld));
  if (targets.size) middle.divideScalar(targets.size);
  else middle.setFromMatrixPosition(root.matrixWorld);
  return -middle.applyMatrix4(camera.matrixWorldInverse).z;
}

export const pattern = () => ({ frame: new THREE.Matrix4(), facing: new THREE.Matrix3(), eye: new THREE.Vector3(), look: new THREE.Vector3(), ground: 0, recede: 0, front: 0, focal: 1, stride: 1 });

const inward = new THREE.Matrix4(), pixels = new THREE.Matrix4();
export function measure(pane, { look, model }, { camera, width, height, y }, rows, fromTop) {
  const { root, phase } = model, recede = phase.depthShift ?? 0;
  const [step, start] = fromTop ? [-2 / height, 2 * (rows - y) / height - 1] : [2 / height, -1 - 2 * y / height];
  inward.copy(root.matrixWorld).invert();
  pixels.set(2 / width, 0, 0, -1, 0, step, 0, start, 0, 0, 2, -1, 0, 0, 0, 1);
  pane.frame.multiplyMatrices(camera.matrixWorld, camera.projectionMatrixInverse).premultiply(inward).multiply(pixels);
  const { elements: seen } = pixels.copy(pane.frame).invert();
  pane.facing.set(seen[0], seen[1], seen[3], seen[4], seen[5], seen[7], seen[8], seen[9], seen[11]);
  pane.eye.setFromMatrixPosition(camera.matrixWorld).applyMatrix4(inward);
  pane.look.copy(look);
  pane.ground = phase.ground ?? 0;
  pane.recede = recede;
  pane.front = 1 / (chartDistance(model, camera) * Math.sqrt(1 - recede));
  pane.stride = rows < 2100 ? 1 : 2;
  pane.focal = camera.projectionMatrix.elements[5] * height / 2 / pane.stride;
  return pane;
}
