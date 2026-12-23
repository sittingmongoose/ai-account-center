import * as THREE from 'three';

const weights = {
  cinematic: [0, 0, 0],
  sculpted: [1, 0, 0],
  mechanical: [0, 1, 0],
  holographic: [0, 0, 1],
};
export const lookOf = style => new THREE.Vector3(...weights[style] ?? weights.cinematic);
export const dressed = look => look.x > 0 || look.y > 0 || look.z > 0;

export const clothing = `
  float greatest(vec3 v) { return max(v.x, max(v.y, v.z)); }
  float least(vec3 v) { return min(v.x, min(v.y, v.z)); }
  vec3 alloy(vec3 hue, float brass) {
    float warm = brass * smoothstep(.35, 2.2, hue.x - hue.z), green = smoothstep(.1, .5, hue.y - .5 * (hue.x + hue.z));
    vec3 metal = mix(vec3(.82, 1., 1.2), vec3(1.66, .92, .3), warm);
    return mix(metal, vec3(.62, 1.12, .92), .85 * green * (1. - warm));
  }
  vec3 dressGlow(vec3 look, vec3 light) {
    float glow = greatest(light);
    vec3 shine = light / max(glow, 1e-4);
    return (1. - look.x - look.y - look.z) * light + glow * (look.x * .4 * mix(vec3(1.07, 1., .88), shine, .25)
      + look.y * .7 * alloy(shine * 2., 1.) + look.z * mix(vec3(.16, .85, 1.1), shine, .1));
  }
  float grown(float light, float level, float power, float glow) {
    return max(level * pow(light / .18, power), light * glow);
  }
  float ramp(float low, float high, float at) { return clamp((at - low) / (high - low), 0., 1.); }
  vec4 castOf(float mark) {
    float land = ramp(.82, .62, mark);
    return vec4(ramp(.06, .94, mark / mix(1., .6, land)), land, ramp(1.03, 1.14, mark), ramp(.7, 1.2, abs(mark - .6)));
  }
  float touched(float mark) {
    vec4 part = castOf(mark);
    return part.x * (1. - part.w);
  }
  vec3 clothe(vec3 look, vec3 direct, float mark, float shade, float tidy, vec4 traced) {
    float light = max(dot(direct, vec3(.24, .68, .08)), 1e-4);
    vec4 part = castOf(mark);
    vec3 hue = direct / light, shown = vec3(0.);
    float matter = part.x, land = part.y, chart = part.z, sign = part.w, ripe = 1. - least(hue) / max(greatest(hue), 1e-4);
    float seen = mix(ramp(.002, .02, light), 1., matter);
    vec2 lines = matter * mix(.2, 1., tidy) * mix(traced.xy, clamp(2.5 * traced.xy - 1.5, 0., 1.), land);
    if (look.x > 0.) {
      vec3 clay = vec3(1.07, 1., .88), tint = mix(clay, min(hue, vec3(2.4)), mix(.1, .75, chart * ramp(.2, .65, ripe)));
      float body = seen * grown(light, mix(.48, .42, chart), mix(mix(.34, .75, chart), .5, land * matter), .7), form = mix(2. * traced.z, mix(.74, .95, matter), land);
      float hollow = max(shade, .62), cut = 1. - .5 * lines.x + .12 * lines.y;
      vec3 carved = tint * (body * form * hollow * hollow * (.6 + .4 * hollow) * cut);
      shown += look.x * mix(carved, direct * mix(vec3(1.), clay, .7), sign);
    }
    if (look.y > 0.) {
      vec3 metal = mix(alloy(hue, 1. - matter * traced.w), clamp(mix(vec3(1.), hue, .85), 0., 2.1), .85 * chart * ramp(.3, .75, ripe));
      float body = seen * grown(light, .34, .64, .6), form = mix(mix(2. * traced.z, .9, .6 * chart), mix(.7, .75, matter), land);
      vec3 machined = metal * (body * form * (1. - .75 * lines.x) + lines.y * (.16 + 1.05 * body));
      shown += look.y * mix(machined, mix(direct, light * vec3(.9, 1., 1.12), .3), sign);
    }
    if (look.z > 0.) {
      vec3 beam = vec3(.1, 1., 1.35), ink = mix(beam, min(hue, vec3(2.6)) * vec3(.7, 1., 1.2), mix(.08, .85, chart * ramp(.25, .6, ripe)));
      float body = seen * grown(light, .19, .75, .8), form = mix(2. * traced.z + .45 * chart, mix(.6, .62, matter), land);
      vec3 beamed = ink * (body * form * (1. - .5 * lines.x) + lines.y * (.46 + .8 * body)) + beam * matter * (.11 * (1. - land) * traced.w + .012);
      shown += look.z * mix(beamed, mix(direct, light * vec3(.4, 1., 1.2), .35), sign);
    }
    return (1. - look.x - look.y - look.z) * direct + shown;
  }
`;

export const tracing = `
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
  float leaning(sampler2D depths, Pane pane, ivec2 pixel, ivec2 over, ivec2 room, float here) {
    vec2 last = vec2(here), sum = vec2(0.), held = vec2(1.);
    float own = 0.;
    for (int reach = 8; reach < 25; reach += 8) {
      vec2 next = vec2(room.x < reach ? 1e9 : nearAt(depths, pane, pixel - reach * over), room.y < reach ? 1e9 : nearAt(depths, pane, pixel + reach * over));
      vec2 slope = vec2(last.x - next.x, next.y - last.y) / 8.;
      if (reach == 8) own = gentler(slope.x, slope.y);
      held *= 1. - smoothstep(vec2(.8), vec2(2.), abs(slope - own) * pane.focal / here);
      sum += vec2(dot(held, slope), held.x + held.y);
      last = next;
    }
    return sum.x / sum.y;
  }
  vec4 relief(sampler2D depths, Pane pane, vec2 at, ivec4 rim) {
    ivec2 pixel = ivec2(at), over = ivec2(int(pane.stride), 0), up = over.yx;
    ivec4 room = ivec4(pixel - rim.xy, rim.zw - pixel) / over.x;
    vec2 spotted = vec2(pixel) + .5;
    float here = nearAt(depths, pane, pixel);
    vec2 slope = vec2(leaning(depths, pane, pixel, over, room.xz, here), leaning(depths, pane, pixel, up, room.yw, here)) / pane.stride;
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
  float chrome(float up) {
    return mix(.2 + .24 * smoothstep(-1., 0., up), mix(1.5, .5, smoothstep(.02, .7, up)), smoothstep(-.12, .14, up));
  }
  float shaping(vec3 look, vec3 normal, vec3 smoothed, vec3 toward) {
    float form = 0.;
    if (look.x > 0.) form += look.x * (.44 + .1 * smoothed.y + .78 * max(0., dot(smoothed, vec3(-.6212, .6613, .4208))));
    if (look.y > 0.) form += look.y * chrome(2. * dot(smoothed, toward) * smoothed.y - toward.y);
    if (look.z > 0.) form += look.z * (.5 + 1.4 * pow(1. - clamp(dot(normal, toward), 0., 1.), 2.2));
    return form;
  }
  vec4 trace(sampler2D depths, sampler2D carved, Pane pane, ivec2 pixel, vec2 uv, ivec4 rim) {
    vec3 look = pane.look / max(pane.look.x + pane.look.y + pane.look.z, 1e-4);
    float here = nearAt(depths, pane, pixel), reach = 1. / here, calm = dot(look, vec3(.74, .7, .6));
    vec2 spotted = vec2(pixel) + .5;
    vec3 spot = spotOf(pane, spotted, here), toward = normalize(pane.eye - spot);
    float away = length(spot.xz), solid = here > nearness(pane, .999998) ? 1. - smoothstep(120., 330., away) : 0.;
    if (solid <= 0.) return vec4(0., 0., .5 * calm, 0.);
    ivec2 over = ivec2(int(pane.stride), 0), up = over.yx;
    ivec4 room = ivec4(pixel - rim.xy, rim.zw - pixel) / over.x;
    vec4 row = rowAt(depths, pane, pixel, over, up, room.xz, here), column = rowAt(depths, pane, pixel, up, over, room.yw, here);
    vec2 slope = vec2(gentler(here - row.y, row.z - here), gentler(here - column.y, column.z - here)) / pane.stride;
    vec3 normal = bearing(pane, spotted, here, slope, toward);
    vec3 across = turnsOf(row, here), along = turnsOf(column, here);
    float pit = max(min(row.y, row.z), min(column.y, column.z)) - here, filled = 1. - smoothstep(.4, 1.5, pit * reach * reach);
    vec4 near = wideAt(carved, pane, uv, here);
    vec3 wide = near.xyz;
    float broad = filled * (1. - smoothstep(2., 8., strayed(pane, near, here))) * smoothstep(.35, .85, dot(normal, wide));
    vec3 smoothed = normalize(mix(.25 * normal + toward, .4 * normal + 1.8 * wide, broad));
    float form = shaping(look, normal, smoothed, toward);
    float shown = mix(1. - smoothstep(50., 140., away), solid, look.z);
    vec4 traced = vec4(0., 0., .5 * mix(calm, form, shown), 0.);
    if (look.y > 0.) traced.w = look.y * .85 * solid * (1. - smoothstep(.4, 2.4, spot.y - pane.ground)) * smoothstep(.3, .7, smoothed.y);
    if (look.z > 0.) {
      vec2 climb = abs(vec2(pane.frame[0].y, pane.frame[1].y) + slope * (pane.frame[2].y / pane.frame[2].w - spot.y));
      float level = spot.y / 1.1, rise = max(climb.x, climb.y) / (1.1 * here);
      traced.w += look.z * solid * (1. - smoothstep(.3, 1.4, abs(level - floor(level + .5)) / max(rise, 1e-4))) * (1. - smoothstep(.18, .42, rise))
        * smoothstep(.02, .1, 1. - abs(normal.y));
    }
    vec2 most = vec2(peak(across), peak(along));
    float litter = smoothstep(.55, .8, wide.y) * (1. - smoothstep(1.5, 3.4, max(most.x, most.y) * reach * reach));
    float drawn = max(0., 1.1 * solid * mix(.4, 1., broad) * (1. - .92 * litter) - .1);
    if (drawn <= 0. || max(most.x, most.y) * pane.focal < .4 * here) return traced;
    vec2 aside = vec2(.5 / pane.stride - .5), runs = vec2(1.), amount = vec2(dot(abs(across), vec3(1.)), dot(abs(along), vec3(1.)));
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
    vec2 bend = drawing.zx * pane.focal * reach, share = 1.6 * drawing.wy / max(drawing.zx, vec2(1e-12));
    traced.xy = drawn * vec2(filled, 1.) * min(share, vec2(1.)) * smoothstep(vec2(dot(look, vec3(.6, .5, .8)), dot(look, vec3(.7, .5, .4))),
      vec2(dot(look, vec3(3.2, 2.2, 2.8)), dot(look, vec3(3.2, 2.2, 2.))), bend);
    return traced;
  }
`;

const solid = ({ transparent, blending }) => !transparent || blending === THREE.NoBlending;
const bringsCover = ({ blendDstAlpha }) => blendDstAlpha === THREE.OneFactor;

export const marks = { sign: 2, chart: 1.2, land: .6, air: 0, frame: -.8, glass: -.8 };
export const roles = ['none', 'chart', 'sign', 'air', 'light', 'land', 'frame', 'glass', 'stain'];
const firm = new Set(['chart', 'land', 'frame']), kept = new Set(['light', 'stain']);

const coarse = { area: 4, turn: 4.5, samples: 96 };
const corners = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()], face = new THREE.Vector3(), bent = new THREE.Vector3();
function rounderThanCut({ index, attributes: { position, normal } }) {
  const faces = Math.floor((index ?? position)?.count / 3), skip = Math.max(1, Math.floor(faces / coarse.samples));
  if (!normal || !(faces > 0)) return false;
  let taken = 0, area = 0, turn = 0;
  for (let at = 0; at < faces; at += skip) {
    const spots = [0, 1, 2].map(k => index ? index.getX(3 * at + k) : 3 * at + k);
    for (const [k, spot] of spots.entries()) corners[k].fromBufferAttribute(position, spot);
    const [a, b, c] = corners;
    face.subVectors(b, a).cross(c.sub(a));
    const twice = face.length();
    taken++;
    if (!twice) continue;
    area += twice / 2;
    for (const spot of spots) turn += twice / 6 * Math.acos(Math.min(1, Math.abs(bent.fromBufferAttribute(normal, spot).normalize().dot(face) / twice)));
  }
  return area > coarse.area * taken && THREE.MathUtils.radToDeg(turn) > coarse.turn * area;
}

function castFor({ material: skin, geometry, renderOrder, userData, parent }) {
  let { reads, frames } = userData;
  for (let at = parent; at; at = at.parent) {
    reads ||= at.userData.reads;
    frames ||= at.userData.frames;
  }
  if (skin.blending === THREE.AdditiveBlending) return 'light';
  if (frames) return solid(skin) ? 'frame' : 'glass';
  if (solid(skin)) return reads ? 'chart' : rounderThanCut(geometry) ? 'land' : 'none';
  if (skin.depthWrite) return 'none';
  return reads || !skin.toneMapped ? 'sign' : renderOrder >= 0 || userData.billows || bringsCover(skin) ? 'air' : 'stain';
}

export function roleOf(node) {
  const role = node.userData.role ??= castFor(node);
  return solid(node.material) === firm.has(role) ? role : 'none';
}

export function castRoles(scene) {
  scene.traverse(node => { if (node.material) roleOf(node); });
}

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
    const role = roleOf(node);
    if (role === 'none') return;
    const { blending, blendSrc, blendDst, blendSrcAlpha, blendDstAlpha, blendAlpha } = skin;
    worn.set(skin, { blending, blendSrc, blendDst, blendSrcAlpha, blendDstAlpha, blendAlpha });
    skin.addEventListener('dispose', thrownAway);
    Object.assign(skin, {
      blending: THREE.CustomBlending,
      blendSrc: firm.has(role) || skin.premultipliedAlpha ? THREE.OneFactor : THREE.SrcAlphaFactor,
      blendDst: firm.has(role) ? THREE.ZeroFactor : role === 'light' ? THREE.OneFactor : THREE.OneMinusSrcAlphaFactor,
      blendSrcAlpha: marks[role] ? THREE.ConstantAlphaFactor : THREE.ZeroFactor,
      blendDstAlpha: firm.has(role) ? THREE.ZeroFactor : kept.has(role) ? THREE.OneFactor : THREE.OneMinusSrcAlphaFactor,
      blendAlpha: marks[role] ?? 0,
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
  pane.stride = rows < 1800 ? 1 : 2;
  pane.focal = camera.projectionMatrix.elements[5] * height / 2 / pane.stride;
  return pane;
}
