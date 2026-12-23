import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { Group, Mesh, MeshBasicMaterial, Raycaster, Triangle, Vector3 } from 'three';
import { twister } from '../hologram/worlds/twister.js';
import { wheat } from '../hologram/worlds/wheat.js';
import { farmMesh, leaves, metal, plank, soil } from '../hologram/worlds/farm-mesh.js';
import {
  farmBench,
  farmBenchBounds,
  farmBenchSolid,
  groundHeight,
  terrainGeometry,
} from '../hologram/worlds/farm-relief.js';
import { barn, farmOccluderBoxes } from '../hologram/worlds/farm-buildings.js';
import {
  buildFunnelAxisGlsl,
  decodeProfileAxis,
  funnelAxisAt,
  funnelPath,
  funnelProfileBounds,
  funnelTouchdownRadius,
  glslFloat,
  profileBoundsFor,
} from '../hologram/worlds/squall-field.js';
import { evenSteps, squallVolume } from '../hologram/worlds/squall-volume.js';
import { functionSource, program } from './glsl-float.mjs';

function mountPrairieStorm(count = 5) {
  const root = new Group();
  const cleanup = [];
  const ticks = [];
  const kit = {
    root,
    phase: { enabled: true },
    exhibit: { items: Array(count) },
    prepareView: fn => { kit.prepareView = fn; },
    tick: fn => { ticks.push(fn); },
    animate: fn => { kit.animate = fn; },
    release: fn => { cleanup.push(fn); },
  };
  wheat(kit, (count - 1) * 5.2);
  twister(kit);
  return { root, kit, ticks, release: () => cleanup.forEach(fn => fn()) };
}

function mainBody(shader) {
  const m = /\bvoid\s+main\s*\(\s*\)\s*\{/.exec(shader);
  if (!m) throw new Error('missing main()');
  let depth = 0, start = shader.indexOf('{', m.index);
  for (let i = start; i < shader.length; i++) {
    if (shader[i] === '{') depth++;
    if (shader[i] === '}' && --depth === 0) return shader.slice(start + 1, i);
  }
  throw new Error('unterminated main()');
}

function cleanGlsl(src) {
  return src
    .replace(/\b(highp|mediump|lowp|flat)\s+/g, '')
    .replace(/^\s*#.*$/gm, '')
    .replace(/^\s*(uniform|attribute|varying)\b[^;]*;/gm, '');
}

function shippedConstDecls(src) {
  return (src.match(/^\s*const\s+vec[234]\s+\w+\s*=\s*[^;]+;/gm) ?? [])
    .map(l => l.replace(/^\s*const\s+/, ''))
    .join('\n');
}

function compileDamageVertex(vertexShader) {
  const cleaned = cleanGlsl(vertexShader);
  const idx = cleaned.search(/\bvoid\s+main\s*\(/);
  const helpers = cleaned.slice(0, idx);
  const body = mainBody(cleaned);
  const cut = body.indexOf('vec4 mv');
  if (cut < 0) throw new Error('missing mv in Wind damage vertexShader');
  const evaluate = (name, result) => `vec4 ${name}(vec3 position, vec4 motion, vec4 surface, float finish, float seconds, vec3 bank, float rise, vec3 eye) {\nvec3 tint = vec3(1.), albedo = vec3(1.), point = vec3(0.), rest = vec3(0.);\nvec4 finishDetail = vec4(0.);\nfloat materialId = 0., covered = 0.;\n${body.slice(0, cut)}\nreturn ${result};\n}`;
  return program([`${helpers}\n${evaluate('evalVertex', 'vec4(p, flight)')}\n${evaluate('evalCover', 'vec4(covered)')}`]);
}

function compileStormVertex(vertexShader) {
  const cleaned = cleanGlsl(vertexShader);
  const body = mainBody(cleaned)
    .replace(/gl_Position\.z\s*=\s*[^;]+;/g, '{}')
    .replace(/gl_Position\s*=\s*[^;]+;/g, '{}')
    .replace(/\breturn\s*;/g, 'return entry;');
  const wrapped = `vec3 evalEntry(vec3 position, vec3 eye, float enclosed, vec3 bank) {\nvec3 entry = vec3(0.);\n${body}\nreturn entry;\n}`;
  return program([wrapped]);
}

function compileStormVolumeStep(fragmentShader, unmirrored = false) {
  let src = fragmentShader;
  if (unmirrored) {
    src = src
      .replace(/const vec2 frameMirror = vec2\([^)]*\);/, 'const vec2 frameMirror = vec2(1.,1.);')
      .replace(/const vec2 worldSun = vec2\([^)]*\);/, 'const vec2 worldSun = vec2(.898,-.44);');
  }
  const c = cleanGlsl(src);
  const fns = [functionSource(c, 'wind'), functionSource(c, 'windM'), functionSource(c, 'ramp')];
  if (/\bvec2\s+windCCW\s*\(/.test(c)) fns.push(functionSource(c, 'windCCW'));
  const consts = shippedConstDecls(c);
  const body = mainBody(c);
  const loopStart = body.indexOf('for (int i=0;i<steps;i++) {');
  const loopEnd = body.indexOf('float absorbed =');
  const pre = body.slice(0, loopStart)
    .split('\n')
    .filter(l => /backlight|soilScale|driftM|driftHeight|scrollUv|fineOffset|spinA|spin\b/.test(l))
    .join('\n');
  const dfStart = body.indexOf('vec2 worldDf') >= 0 ? body.indexOf('vec2 worldDf') : body.indexOf('vec2 df = entryFoot');
  const stepBody = body.slice(dfStart, loopEnd)
    .replace(/vec2 worldDf = entryFoot\+ray\.xz\*t;/, 'vec2 worldDf = inDf;')
    .replace(/vec2 df = entryFoot\+ray\.xz\*t;/, 'vec2 df = inDf;')
    .replace(/vec4 track = textureLod\(profile,[^;]+;/, 'vec4 track = vec4(0., 0., inRot * .5 + .5);')
    .replace(/vec2 offset = \(worldDf\+[^;]+frameMirror;/, 'vec2 offset = inOffset * frameMirror;')
    .replace(/vec2 offset = df\+[^;]+;/, 'vec2 offset = inOffset;')
    .replace(/textureLod\(field,/g, 'textureLod(0,')
    .replace(/textureLod\(shadeMap,/g, 'textureLod(1,')
    .replace(/\bcontinue;/g, 'return vec4(-1., -1., -1., -1.);');
  const helpers = `
vec2 normalize(vec2 v) { return v * inversesqrt(dot(v, v)); }
float exp2(float x) { return exp(x * 0.69314718); }
vec4 textureLod(int tex, vec3 u, float lod) {
  if (tex == 2) return vec4(.65, .5, 0., 1.);
  if (tex == 3) return vec4(.75, .5, 0., 1.);
  vec3 a = u * 6.2831853;
  if (tex == 1) {
    float s = .5 + .36 * sin(a.x * 1.07 - .23 + a.y * .83) * cos(a.z * 1.29 + .31);
    return vec4(clamp(s, 0., 1.), 0., 0., 1.);
  }
  float r = .5 + .35 * sin(a.x * 1.13 + .41) * cos(a.y * 1.37 - .29) + .14 * sin(a.z * 1.71 + a.x * .61 - .17);
  float g = .5 + .32 * cos(a.x * .89 - .53) * sin(a.y * 1.19 + .37) + .15 * cos(a.z * 1.43 - a.y * .73 + .22);
  return vec4(clamp(r, 0., 1.), clamp(g, 0., 1.), 0., 1.);
}
`;
  const rollCut = stepBody.indexOf('vec3 uv =');
  const lobeLine = stepBody.match(/vec2\s+lobeU\s*=\s*[^;]+;/)?.[0];
  const rollLobeBody = `${stepBody.slice(0, rollCut)}\n${lobeLine ?? 'vec2 lobeU = vec2(0.);'}`;
  const flatSoilBody = stepBody
    .replace(/textureLod\(0,uv,0\.\)/g, 'textureLod(2,uv,0.)')
    .replace(/textureLod\(0,fineUv,0\.\)/g, 'textureLod(3,fineUv,0.)');
  const wrapped = `
${helpers}
${fns.join('\n')}
vec4 evalColor(vec2 inOffset, vec2 inDf, vec3 ray, float py, float seconds, vec2 inRot, vec2 drift, float activePlume, float sand, float sw) {
  ${consts}
  float closeup = 0., dustLift = 1., closeupM = 0., across = length(ray.xz);
  ${pre}
  ${stepBody}
  return vec4(color, density);
}
vec4 evalMeta(vec2 inOffset, vec2 inDf, vec3 ray, float py, float seconds, vec2 inRot, vec2 drift, float activePlume, float sand, float sw) {
  ${consts}
  float closeup = 0., dustLift = 1., closeupM = 0., across = length(ray.xz);
  ${pre}
  ${stepBody}
  return vec4(relief, ribSlope, lit, shRaw);
}
vec4 evalRollLobe(vec2 inOffset, vec2 inDf, vec3 ray, float py, float seconds, vec2 inRot, vec2 drift, float activePlume, float sand, float sw) {
  ${consts}
  float closeup = 0., dustLift = 1., closeupM = 0., across = length(ray.xz);
  ${pre}
  ${rollLobeBody}
  return vec4(roll, lobeU);
}
vec4 evalFlatSoil(vec2 inOffset, vec2 inDf, vec3 ray, float py, float seconds, vec2 inRot, vec2 drift, float activePlume, float sand, float sw) {
  ${consts}
  float closeup = 0., dustLift = 1., closeupM = 0., across = length(ray.xz);
  ${pre}
  ${flatSoilBody}
  return vec4(soil, vapor, density, rM);
}
`;
  return program([wrapped]);
}

function compileStormBounds(fragmentShader) {
  const cleaned = cleanGlsl(fragmentShader);
  const fns = ['lobe', 'interval', 'boxSpan', 'meets', 'backSpan', 'benchMeets'].map(name => functionSource(cleaned, name));
  const body = mainBody(cleaned);
  const cut = body.indexOf('vec2 a=interval');
  const setup = body.slice(0, cut)
    .replace(/if\s*\(reveal<=0\.\)\s*discard;/g, '')
    .replace(/if\s*\(max\(dust\.z,maxPlume\)<=0\.\)\s*discard;/g, '');
  const wrapper = `vec4 evalDustStem(vec3 entry, vec3 eye, vec3 bank) {\n${shippedConstDecls(cleaned)}\n${setup}\nvec2 a = interval(dust, bounds);\nvec2 b = interval(stem, bounds);\nreturn vec4(a, b);\n}`;
  return program([...fns, wrapper], { domain: [0, 0, 0], closeup: 0 });
}

function collectBoxes(geometry, pred) {
  const { position, motion, surface, finish } = geometry.attributes;
  const groups = new Map();
  for (let i = 0; i < motion.count; i++) {
    const mx = motion.getX(i), my = motion.getY(i), mz = motion.getZ(i), mw = motion.getW(i);
    if (!pred(mx, my, mz, mw)) continue;
    const key = `${mx}:${my}:${mz}:${mw}`;
    let g = groups.get(key);
    if (!g) {
      g = { motion: [mx, my, mz, mw], finish: finish.getX(i), verts: [] };
      groups.set(key, g);
    }
    g.verts.push({
      pos: [position.getX(i), position.getY(i), position.getZ(i)],
      surf: [surface.getX(i), surface.getY(i), surface.getZ(i), surface.getW(i)],
    });
  }
  return [...groups.values()];
}

const seat = [0, 55, 140];

function evalBoxBounds(prog, box, t, bank = [0, 0, 0], fast = false) {
  const verts = fast ? [box.verts[0], box.verts[box.verts.length - 1]] : box.verts;
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity, minZ = Infinity, maxZ = -Infinity;
  let cx = 0, cy = 0, cz = 0, flight = 1;
  for (const v of verts) {
    const p = prog.call('evalVertex', [v.pos, box.motion, v.surf, box.finish, t, bank, 1, seat]);
    cx += p[0]; cy += p[1]; cz += p[2];
    if (p[3] < flight) flight = p[3];
    if (p[0] < minX) minX = p[0]; if (p[0] > maxX) maxX = p[0];
    if (p[1] < minY) minY = p[1]; if (p[1] > maxY) maxY = p[1];
    if (p[2] < minZ) minZ = p[2]; if (p[2] > maxZ) maxZ = p[2];
  }
  const n = verts.length;
  return {
    center: [cx / n, cy / n, cz / n],
    diag: Math.hypot(maxX - minX, maxY - minY, maxZ - minZ),
    flight,
  };
}

function buildPushedStormMesh(storm, prog, eye, bank) {
  const geom = storm.geometry.clone();
  const pos = geom.attributes.position;
  const eyeArr = eye.toArray(), bankArr = bank.toArray();
  let maxRayErr = 0, belowGround = 0;
  for (let i = 0; i < pos.count; i++) {
    const base = [pos.getX(i), pos.getY(i), pos.getZ(i)];
    const banked = new Vector3(base[0] + bank.x * base[1], base[1] + bank.y * base[1], base[2] + bank.z * base[1]);
    const out = prog.call('evalEntry', [base, eyeArr, 0, bankArr]);
    if (out[1] < -.01 && base[1] >= 0) belowGround++;
    const pushed = new Vector3(out[0], out[1], out[2]);
    maxRayErr = Math.max(maxRayErr, banked.clone().sub(eye).normalize().distanceTo(pushed.clone().sub(eye).normalize()));
    pos.setXYZ(i, out[0], out[1], out[2]);
  }
  return { mesh: new Mesh(geom, new MeshBasicMaterial()), maxRayErr, belowGround };
}

function compileFunnelWidth(fragmentShader) {
  const body = mainBody(cleanGlsl(fragmentShader));
  const lines = body.slice(body.indexOf('float growth ='), body.indexOf('vec4 track ='));
  return program([`float funnelWidth(float h) {\n${lines}\nreturn width;\n}`]);
}

function decodeProfileRot(profile, y) {
  const { data, width } = profile.image;
  const u = Math.max(0, Math.min(1, y / funnelProfileBounds.height)) * (width - 1);
  const i0 = Math.floor(u), i1 = Math.min(width - 1, i0 + 1), f = u - i0;
  const rx = (data[i0 * 4 + 2] * (1 - f) + data[i1 * 4 + 2] * f) / 127.5 - 1;
  const ry = (data[i0 * 4 + 3] * (1 - f) + data[i1 * 4 + 3] * f) / 127.5 - 1;
  return [rx, ry];
}

function auditTrajectory(prog, piece, t0, t1, hz) {
  const dt = 1 / hz;
  const traj = [];
  for (let k = 0; t0 + k * dt <= t1 + 1e-9; k++) {
    traj.push(evalBoxBounds(prog, piece, t0 + k * dt, [0, 0, 0], true));
  }
  const maxDiag = Math.max(...traj.map(s => s.diag));
  const groundY = q => q.center[1] - (q.flight > .5 ? 0 : farmBench);
  let stillRuns = 0, tangentialStalls = 0, cw = 0, ccw = 0, vanishMidAir = 0, pops = 0, run = 0;
  let maxFadeEndY = 0;
  for (let k = 1; k < traj.length; k++) {
    const a = traj[k - 1], b = traj[k];
    if (a.diag > .7 * maxDiag && b.diag <= .7 * maxDiag) {
      for (let m = k; m < Math.min(traj.length, k + Math.round(1.5 * hz)); m++) {
        if (traj[m].diag > .7 * maxDiag) break;
        if (traj[m].diag < .1 * maxDiag) {
          const y = groundY(traj[m]);
          if (y > maxFadeEndY) maxFadeEndY = y;
          if (y > 3.5) vanishMidAir++;
          break;
        }
      }
    }
    if (a.diag < .1 * maxDiag && b.diag > .5 * maxDiag && groundY(b) > 3.5) pops++;
    const aloft = b.diag > .3 * maxDiag && groundY(b) > 1.2 && b.flight > .5;
    if (aloft && Math.hypot(b.center[0] - a.center[0], b.center[1] - a.center[1], b.center[2] - a.center[2]) < .06 * dt) run++;
    else run = 0;
    if (run === Math.round(.5 * hz)) stillRuns++;
    if (aloft && a.flight > .5 && a.diag > .3 * maxDiag && b.center[1] > 2) {
      const ax0 = funnelAxisAt(a.center[1], t0 + (k - 1) * dt);
      const ax1 = funnelAxisAt(b.center[1], t0 + k * dt);
      if (Math.hypot(a.center[0] - ax0[0], a.center[2] - ax0[1]) < 30) {
        const g0 = Math.atan2(a.center[2] - ax0[1], a.center[0] - ax0[0]);
        const g1 = Math.atan2(b.center[2] - ax1[1], b.center[0] - ax1[0]);
        const d = Math.atan2(Math.sin(g1 - g0), Math.cos(g1 - g0));
        if (d > 1e-4) cw++; else if (d < -1e-4) ccw++;
        if (Math.abs(d) < .35 * dt) tangentialStalls++;
      }
    }
  }
  return { stillRuns, tangentialStalls, cw, ccw, vanishMidAir, pops, maxFadeEndY };
}

function slabTriBounds(build, yLo, yHi) {
  const fm = farmMesh(() => .5);
  build(fm);
  const g = fm.geometry();
  const pos = g.attributes.position, mot = g.attributes.motion, idx = g.index;
  let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
  const add = (x, z) => {
    if (x < minX) minX = x; if (x > maxX) maxX = x;
    if (z < minZ) minZ = z; if (z > maxZ) maxZ = z;
  };
  for (let i = 0; i < idx.count; i += 3) {
    const ids = [idx.getX(i), idx.getX(i + 1), idx.getX(i + 2)];
    if (ids.some(k => mot.getW(k) !== 0)) continue;
    const pts = ids.map(k => [pos.getX(k), pos.getY(k), pos.getZ(k)]);
    const ys = pts.map(p => p[1]);
    if (Math.max(...ys) < yLo || Math.min(...ys) > yHi) continue;
    for (const p of pts) if (p[1] >= yLo && p[1] <= yHi) add(p[0], p[2]);
    for (let e = 0; e < 3; e++) {
      const a = pts[e], b = pts[(e + 1) % 3];
      for (const yCut of [yLo, yHi]) {
        if ((a[1] - yCut) * (b[1] - yCut) < 0) {
          const t = (yCut - a[1]) / (b[1] - a[1]);
          add(a[0] + t * (b[0] - a[0]), a[2] + t * (b[2] - a[2]));
        }
      }
    }
  }
  g.dispose();
  return { minX, maxX, minZ, maxZ };
}

test('wheat draws before Supercell and clears the moving funnel touchdown without thinning surrounding crop', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const crop = root.getObjectByName('Winter wheat');
  const storm = root.getObjectByName('Supercell');
  const farm = root.getObjectByName('Wind damage');
  assert.ok(crop && storm && farm);
  assert.ok(crop.renderOrder < storm.renderOrder, `Winter wheat renderOrder (${crop.renderOrder}) drew after Supercell (${storm.renderOrder})`);
  assert.ok(storm.renderOrder < 0 && !farm.material.transparent);
  const roots = crop.geometry.attributes.rootSeed;
  let worstInTouchdown = 0, worstT = 0;
  for (let sec = 0; sec < 60; sec += .5) {
    const [ax, az] = funnelAxisAt(0, sec);
    let n = 0;
    for (let i = 0; i < roots.count; i++) {
      if (Math.hypot(roots.getX(i) - ax, roots.getZ(i) - az) < 8) n++;
    }
    if (n > worstInTouchdown) { worstInTouchdown = n; worstT = sec; }
  }
  assert.equal(worstInTouchdown, 0, `${worstInTouchdown} static wheat clumps within 8 units of moving touchdown at t=${worstT}`);
  let fgCount = 0, flankCount = 0, ringCount = 0;
  for (let i = 0; i < roots.count; i++) {
    const x = roots.getX(i), z = roots.getZ(i);
    if (z >= 12 && z <= 42 && Math.abs(x) <= 45) fgCount++;
    if (x >= -55 && x <= -15 && z >= -45 && z <= -15) flankCount++;
    const d = Math.hypot(x - funnelPath.x0, z - funnelPath.z0);
    if (d >= funnelTouchdownRadius && d <= funnelTouchdownRadius + 8) ringCount++;
  }
  const fgDensity = fgCount / (90 * 30), flankDensity = flankCount / (40 * 30);
  assert.ok(fgCount > 0 && flankCount > 0 && fgDensity >= flankDensity * .5, `foreground wheat thinned (${fgDensity.toFixed(3)} vs flank ${flankDensity.toFixed(3)})`);
  assert.ok(ringCount > 0, 'wheat missing immediately outside funnel scour ring');
});

test('Supercell vertex shader sorts front and back debris cleanly and bounds depth sensitivity across eyes', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const storm = root.getObjectByName('Supercell');
  const prog = compileStormVertex(storm.material.vertexShader);
  const baseX = funnelPath.x0 + 1, baseZ = funnelPath.z0, shiftX = funnelPath.tiltX - 3, height = funnelPath.height;
  const views = [
    ['flat', new Vector3(0, 55, 140), new Vector3(0, 0, 0)],
    ['tabletop105', new Vector3(0, 173, 233), new Vector3(0, -.2098, -.1251)],
    ['tabletop134', new Vector3(0, 173, 233), new Vector3(0, -.3532, -.4712)],
    ['yaw45', new Vector3(105, 55, 95), new Vector3(0, 0, 0)],
  ];
  const rc = new Raycaster();
  for (const [label, eye, bank] of views) {
    const { mesh: pushMesh, maxRayErr, belowGround } = buildPushedStormMesh(storm, prog, eye, bank);
    assert.ok(maxRayErr < 1e-5, `${label} ray invariance violated: ${maxRayErr}`);
    assert.equal(belowGround, 0, `${label} pushed ${belowGround} vertices below ground`);
    const origGeom = storm.geometry.clone();
    const op = origGeom.attributes.position;
    for (let i = 0; i < op.count; i++) {
      const y = op.getY(i);
      op.setXYZ(i, op.getX(i) + bank.x * y, y + bank.y * y, op.getZ(i) + bank.z * y);
    }
    const origMesh = new Mesh(origGeom, new MeshBasicMaterial());
    for (const py of [16, 24, 36, 50]) {
      const front = new Vector3(baseX + shiftX * py / height, py, baseZ + 7).addScaledVector(bank, py);
      const back = new Vector3(baseX + shiftX * py / height, py, baseZ - 7).addScaledVector(bank, py);
      rc.set(eye, front.clone().sub(eye).normalize());
      const hf = rc.intersectObject(pushMesh);
      assert.ok(hf.length > 0 && front.distanceTo(eye) < hf[0].distance - 1, `${label} y=${py} front debris occluded by Supercell (dObj=${front.distanceTo(eye).toFixed(1)}, dStorm=${hf[0]?.distance.toFixed(1)})`);
      rc.set(eye, back.clone().sub(eye).normalize());
      const hb = rc.intersectObject(pushMesh);
      assert.ok(hb.length > 0 && back.distanceTo(eye) > hb[0].distance + 1, `${label} y=${py} back debris not behind Supercell`);
    }
    for (let h = 4; h <= 76; h += 12) {
      const pt = new Vector3(baseX + shiftX * h / height + 12, h, baseZ).addScaledVector(bank, h);
      rc.set(eye, pt.clone().sub(eye).normalize());
      if (rc.intersectObject(origMesh).length > 0) assert.ok(rc.intersectObject(pushMesh).length > 0, `${label} h=${h} silhouette hole`);
    }
    const enc = prog.call('evalEntry', [[baseX, height * .5, baseZ], eye.toArray(), 1, bank.toArray()]);
    assert.ok(Math.hypot(enc[0] - (eye.x - shiftX * .5), enc[1] - eye.y, enc[2] - eye.z) < 1e-3);
  }
  const closeEye = new Vector3(24, 15, 36);
  const { mesh: closeMesh } = buildPushedStormMesh(storm, prog, closeEye, new Vector3());
  const closeTree = new Vector3(26.5, 11.5, -14);
  rc.set(closeEye, closeTree.clone().sub(closeEye).normalize());
  const closeHit = rc.intersectObject(closeMesh);
  assert.ok(!closeHit.length || closeHit[0].distance > closeTree.distanceTo(closeEye), `close view occluded barn-side tree (dTree=${closeTree.distanceTo(closeEye).toFixed(1)}, dStorm=${closeHit[0]?.distance.toFixed(1)})`);
  const basePos = storm.geometry.attributes.position;
  const limits = { 70: 8, 110: 4.5, 160: 2, 250: 1 };
  const banks = [new Vector3(), new Vector3(0, -.2098, -.1251), new Vector3(0, -.3532, -.4712)];
  for (const dist of [70, 110, 160, 250]) {
    let worst = 0;
    for (const bank of banks) {
      const bArr = bank.toArray();
      for (const yawDeg of [-120, -46, -20, 0, 80, 180]) {
        const yaw = yawDeg * Math.PI / 180;
        for (const h of [12, 55, 120, 173]) {
          const e1 = new Vector3(baseX + dist * Math.sin(yaw), h, baseZ + dist * Math.cos(yaw));
          const e2 = e1.clone().add(new Vector3(.15, .1, -.12));
          const step = e2.distanceTo(e1);
          const a1 = e1.toArray(), a2 = e2.toArray();
          for (let i = 0; i < basePos.count; i++) {
            const p0 = [basePos.getX(i), basePos.getY(i), basePos.getZ(i)];
            const o1 = prog.call('evalEntry', [p0, a1, 0, bArr]);
            const o2 = prog.call('evalEntry', [p0, a2, 0, bArr]);
            const jump = Math.hypot(o1[0] - o2[0], o1[1] - o2[1], o1[2] - o2[2]) / step;
            if (jump > worst) worst = jump;
          }
        }
      }
    }
    assert.ok(worst <= limits[dist], `Supercell proxy depth jump at dist=${dist} exceeded limit (${worst.toFixed(2)} > ${limits[dist]})`);
  }
});

const foldedViews = [
  ['flat', new Vector3(0, 55, 140), new Vector3()],
  ['tab105', new Vector3(0, 173, 233), new Vector3(0, -.2098, -.1251)],
  ['tab134', new Vector3(0, 173, 233), new Vector3(0, -.3532, -.4712)],
];

function stormProbe(storm, vProg, fProg) {
  const rc = new Raycaster();
  return function probeRay(eye, bank, target) {
    const { mesh } = buildPushedStormMesh(storm, vProg, eye, bank);
    const dir = target.clone().sub(eye).normalize();
    rc.set(eye, dir);
    const hits = rc.intersectObject(mesh);
    if (!hits.length || hits[0].distance >= target.distanceTo(eye)) {
      return { drawn: false, dustFront: 0, dustBehind: 0, stemFront: 0, stemBehind: 0 };
    }
    const hit = hits[0].point;
    const res = fProg.call('evalDustStem', [hit.toArray(), eye.toArray(), bank.toArray()]);
    const slope = bank.clone().divideScalar(1 + bank.y);
    const dom = v => v.clone().sub(slope.clone().multiplyScalar(v.y));
    const view = dom(hit).sub(dom(eye));
    const vdir = view.clone().normalize();
    const tT = dom(target).sub(dom(hit)).dot(vdir);
    const front = (lo, hi) => Math.max(0, Math.min(hi, tT) - lo);
    const behind = (lo, hi) => Math.max(0, hi - Math.max(lo, tT));
    return {
      drawn: true,
      dustFront: front(res[0], res[1]),
      dustBehind: behind(res[0], res[1]),
      stemFront: front(res[2], res[3]),
      stemBehind: behind(res[2], res[3]),
    };
  };
}

test('Supercell preserves near-side dust using shipped lobes while matching rendered bench and slab-clipped building occluders', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const storm = root.getObjectByName('Supercell');
  const vProg = compileStormVertex(storm.material.vertexShader);
  const fProg = compileStormBounds(storm.material.fragmentShader);
  const rc = new Raycaster();

  const bench = farmBenchSolid();
  const stands = (x, z) => {
    if (x < bench.minX || x > bench.maxX || z < bench.minZ || z > bench.maxZ) return 0;
    const at = ([rise, east, south]) => rise + east * x + south * z;
    const [rear, ...front] = bench.side.map(at);
    return Math.max(0, Math.min(bench.maxY, ...bench.back.map(at), Math.max(rear, Math.min(...front))));
  };
  let overCover = 0, sunk = 0;
  for (let x = 14; x <= 64; x += .25) {
    for (let z = -28; z <= 14; z += .25) {
      if (stands(x, z) > groundHeight(x, z) + .05) overCover++;
      if (x <= 36 && z >= bench.minZ && z <= -9) sunk = Math.max(sunk, Math.min(farmBench, groundHeight(x, z)) - stands(x, z));
    }
  }
  assert.equal(overCover, 0, `the storm's farm ground stands above ${overCover} samples of the land`);
  assert.ok(sunk < .25, `the storm's farm ground lies ${sunk.toFixed(2)} below the yard and its banks`);
  const gTerrain = terrainGeometry();
  const tp = gTerrain.attributes.position, ti = gTerrain.index, tri = new Triangle(), norm = new Vector3();
  for (let i = 0; i < ti.count; i += 3) {
    tri.setFromAttributeAndIndices(tp, ti.getX(i), ti.getX(i + 1), ti.getX(i + 2));
    assert.ok(tri.getNormal(norm).y > 0, `farmBenchBounds edit folded terrain triangle ${i / 3}`);
  }
  gTerrain.dispose();

  for (const maxY of [2.9, 1.5]) {
    const [barnBox] = farmOccluderBoxes(maxY);
    const trueBarn = slabTriBounds(barn, Math.min(.5, maxY * .5), maxY);
    assert.ok(
      Math.abs(barnBox.minX - trueBarn.minX) < .05 &&
      Math.abs(barnBox.maxX - trueBarn.maxX) < .05 &&
      Math.abs(barnBox.minZ - trueBarn.minZ) < .05 &&
      Math.abs(barnBox.maxZ - trueBarn.maxZ) < .05,
      `barn occluder box diverged from true slab at maxWallY=${maxY}`,
    );
  }

  const probeRay = stormProbe(storm, vProg, fProg);

  const benchX = farmBenchBounds.minX + 1.25;
  const benchZ = farmBenchBounds.minZ + 1;
  const benchY = groundHeight(benchX, benchZ);
  assert.ok(Math.abs(benchY - farmBench) < .05, `rendered bench at (${benchX},${benchZ}) separated from farmBenchBounds (y=${benchY.toFixed(2)})`);
  const flatBench = probeRay(new Vector3(0, 55, 140), new Vector3(), new Vector3(benchX, benchY, benchZ));
  assert.ok(flatBench.drawn && flatBench.dustFront > 2, `flat farm bench lost near-side dust (drawn=${flatBench.drawn}, dustFront=${flatBench.dustFront.toFixed(2)})`);
  assert.ok(flatBench.stemBehind < .1 && flatBench.dustBehind < .1, `flat behind-bench volume leaked onto bench (stemBehind=${flatBench.stemBehind.toFixed(2)}, dustBehind=${flatBench.dustBehind.toFixed(2)})`);

  const baseGndX = funnelPath.x0 - 6, baseGndZ = funnelPath.z0 + 10;
  const land = new Mesh(terrainGeometry(), new MeshBasicMaterial());
  const seen = (label, eye, x, z) => {
    const spot = new Vector3(x, groundHeight(x, z), z);
    rc.set(eye, spot.clone().sub(eye).normalize());
    assert.ok(rc.intersectObject(land)[0].point.distanceTo(spot) < .05, `${label} (${x},${z}) is hidden by the land`);
    return spot;
  };
  for (const [label, eye, bank] of foldedViews) {
    const gnd = probeRay(eye, bank, seen(label, eye, baseGndX, baseGndZ));
    assert.ok(gnd.drawn && gnd.dustFront > 8, `${label} base ground lost near-side dust (${gnd.dustFront.toFixed(2)})`);
    const cliff = probeRay(eye, bank, seen(label, eye, farmBenchBounds.minX - 1.5, -15));
    assert.ok(cliff.drawn && cliff.dustFront > 1.5, `${label} bench cliff lost near-side dust (drawn=${cliff.drawn}, dustFront=${cliff.dustFront.toFixed(2)})`);
    assert.ok(cliff.stemBehind < .1, `${label} behind-bench funnel leaked onto bench cliff (stemBehind=${cliff.stemBehind.toFixed(2)})`);
  }

  const boxes = farmOccluderBoxes();
  assert.ok(boxes.length >= 2);
  const yawM08 = new Vector3(95, 55, 103);
  for (const box of boxes) {
    const midX = (box.minX + box.maxX) * .5;
    const midZ = (box.minZ + box.maxZ) * .5;
    for (const tz of [midZ, box.minZ + .25]) {
      for (const ty of [farmBench + 1.5, farmBench + box.maxY - .15]) {
        const hit = probeRay(yawM08, new Vector3(), new Vector3(midX, ty, tz));
        assert.ok(hit.dustBehind < .1 && hit.stemBehind < .1, `yaw -0.8 building occluded by behind-wall volume at (${midX.toFixed(1)},${ty.toFixed(2)},${tz.toFixed(1)}) (dustBehind=${hit.dustBehind.toFixed(2)}, stemBehind=${hit.stemBehind.toFixed(2)})`);
      }
    }
  }

  const barnBox = boxes[0];
  const rearEye = new Vector3(0, 55, -140);
  const barnBehind = probeRay(rearEye, new Vector3(), new Vector3((barnBox.minX + barnBox.maxX) * .5, farmBench + 1.5, (barnBox.minZ + barnBox.maxZ) * .5));
  assert.ok(barnBehind.drawn && barnBehind.stemFront > 20, `rear view tornado failed to veil barn behind it (stemFront=${barnBehind.stemFront.toFixed(2)})`);
});

test('the dust over the land has no step where the farm yard rises on its banks', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const storm = root.getObjectByName('Supercell');
  const probeRay = stormProbe(storm, compileStormVertex(storm.material.vertexShader), compileStormBounds(storm.material.fragmentShader));
  const spacing = .1;
  const rc = new Raycaster(), vProg = compileStormVertex(storm.material.vertexShader);
  for (const [label, eye, bank] of foldedViews.slice(1)) for (const height of [6.5, 8, 11.5, 15]) {
    const tree = new Vector3(26.5, height, -14), { mesh } = buildPushedStormMesh(storm, vProg, eye, bank);
    rc.set(eye, tree.clone().sub(eye).normalize());
    const [cloud] = rc.intersectObject(mesh);
    assert.ok(!cloud || cloud.distance > tree.distanceTo(eye), `${label}: the storm is drawn over the tree beside the barn at height ${height}`);
  }
  for (const [label, eye, bank] of foldedViews) for (const z of [-15, -13]) {
    let last, deepest = 0;
    for (let x = farmBenchBounds.minX - 4; x <= farmBenchBounds.minX + 2; x += spacing) {
      const { dustFront, dustBehind } = probeRay(eye, bank, new Vector3(x, groundHeight(x, z), z));
      const veil = dustFront + dustBehind;
      if (last !== undefined) assert.ok(Math.abs(veil - last) < .75, `${label}: the dust changes from ${last.toFixed(2)} to ${veil.toFixed(2)} within ${spacing} at (${x.toFixed(2)},${z})`);
      last = veil;
      deepest = Math.max(deepest, veil);
    }
    assert.ok(deepest > last, `${label} at ${z}: ${last.toFixed(2)} on the yard, ${deepest.toFixed(2)} beside it`);
    if (z < -14) assert.ok(last > .5, `${label} at ${z}: no dust on the yard (${last.toFixed(2)})`);
  }
});

function funnelReach(fragmentShader) {
  const cleaned = cleanGlsl(fragmentShader), body = mainBody(cleaned);
  const line = name => body.match(new RegExp(`float ${name} = [^;]+;`))[0];
  const search = body.slice(body.indexOf('float rCull'), body.indexOf('vec3 fineUv')).replace('continue;', 'return 0.;');
  return program([`float plumeFadeAt(vec3 at) {
    ${shippedConstDecls(cleaned)}
    vec3 s = (at-waist)*invStem, c = (at-crown)*invCap;
    float plume = max(1.-dot(s,s),1.-dot(c,c));
    ${line('plumeFade')}
    return plumeFade;
  }`, functionSource(cleaned, 'ramp'), `float rimFadeAt(float rM, vec2 billow, float py) {
    bool hitDust = false;
    float bankSize = 9., activePlume = 1., width = 3.76;
    ${search}
    ${line('env')}
    return env;
  }`]);
}

function stormMarch(fragmentShader, settings) {
  const cleaned = cleanGlsl(fragmentShader), body = mainBody(cleaned);
  const between = (from, to) => body.slice(body.indexOf(from), body.indexOf(to));
  const paint = /backlight|driftM|driftHeight|scrollUv|fineOffset|entryFoot|spin/;
  const setup = between('vec3 chartSlope', 'vec3 center=')
    .replace(/discard;/g, 'return vec4(0.);')
    .replace(/const (int|float)/g, '$1')
    .replace(/orderByEntry\((\w),(\w)\);/g, 'if ($1.x>$2.x) { vec2 swap=$1; $1=$2; $2=swap; }')
    .replace(evenSteps, '')
    .split('\n').filter(line => !paint.test(line)).join('\n');
  const march = program([functionSource(cleaned, 'lobe'), functionSource(cleaned, 'interval'), `vec4 marchTo(vec3 entry, vec3 eye, vec3 bank, vec3 target, float shift) {
    ${shippedConstDecls(cleaned)}
    ${setup}
    float reached = dot(target-domain,ray), first = stepW, here = 0., passed = 0., walked = 0.;
    for (int i=0;i<steps;i++) {
      ${between('float sw = stepW;', 'vec3 dist=')}
      float share = clamp((reached-t)/sw+.5,0.,1.);
      if (share>0.) here = sw;
      passed += share;
      walked += sw;
    }
    return vec4(here,first,passed,walked);
  }`], { domain: [0, 0, 0], closeup: 0, dustLift: 1.04, ...settings });
  return (eye, bank, target, shift = 0) => {
    const way = new Vector3(...target).sub(new Vector3(...eye)).normalize();
    const [step, first, passed, walked] = march.call('marchTo', [new Vector3(...target).addScaledVector(way, -20).toArray(), eye, bank, target, shift]);
    return { step, first, passed, walked, across: Math.hypot(way.x, way.z) };
  };
}

test('a look down on the storm takes as many steps through the funnel as its long path needs, and a level look keeps them even', () => {
  const { pierces, material, geometry } = squallVolume({});
  const march = stormMarch(pierces), gauge = compileFunnelWidth(material.fragmentShader);
  const sight = (eye, target) => march(eye, [0, 0, 0], target);
  const above = [62.9466, 341.71, 189.8168], crossings = [];
  for (let y = 8; y <= 32; y += 8) for (let clock = 0; clock < 120; clock += 10) for (const side of [-.8, 0, .8]) {
    const [ax, az] = funnelAxisAt(y, clock), width = gauge.call('funnelWidth', [y / funnelPath.height]);
    const { step, across } = sight(above, [ax + side * width, y, az]);
    assert.ok(step > 0, `no storm at height ${y}, ${clock} s`);
    crossings.push(2.06 * width / across / step);
  }
  const mean = crossings.reduce((sum, steps) => sum + steps, 0) / crossings.length;
  assert.ok(mean > 3.8, `a look down takes ${mean.toFixed(2)} steps through the funnel`);
  for (const y of [8, 20, 40]) {
    const { step, first } = sight([24, y, 200], [24, y, -32]);
    assert.ok(step > 0 && Math.abs(step / first - 1) < .001, `a level look at height ${y} steps ${first.toFixed(2)} first and ${step.toFixed(2)} at the funnel`);
  }
  geometry.dispose();
  material.dispose();
});

test('where the thin dust behind the funnel comes into view, the steps inside the funnel stay at their depth from pixel to pixel', () => {
  const { pierces, material, geometry } = squallVolume({});
  const march = stormMarch(pierces, { closeup: 1 }), gauge = compileFunnelWidth(material.fragmentShader);
  for (const [label, eye, bank, pixel] of [
    ['phone', [-129.367, 281.129, 128.338], [.24238, -.27673, -.24112], .0693],
    ['laptop', [64.314, 84.72, 102.294], [0, 0, 0], .0559],
  ]) for (const side of [-.7, 0, .7]) {
    let last, slide = 0, height = 0;
    for (let y = 3; y < 50;) {
      const [ax, az] = funnelAxisAt(y, 30), width = gauge.call('funnelWidth', [y / funnelPath.height]);
      const { passed, step, across } = march(eye, bank, [ax + side * width, y, az]);
      assert.ok(step > 0, `${label}: no storm at height ${y.toFixed(1)}`);
      if (Math.abs(passed - last) > slide) { slide = Math.abs(passed - last); height = y; }
      last = passed;
      y += pixel / across;
    }
    assert.ok(slide < .3, `${label}, ${side} widths beside the middle: at height ${height.toFixed(1)} the steps slide by ${slide.toFixed(2)} of a step within one pixel`);
  }
  geometry.dispose();
  material.dispose();
});

test('the wide steps through thin dust behind the funnel add up to its whole depth, and thick dust keeps the steps of the funnel', () => {
  const { pierces, material, geometry } = squallVolume({});
  const eye = [-129.367, 281.129, 128.338], bank = [.24238, -.27673, -.24112];
  const thin = stormMarch(pierces, { closeup: 1 }), thick = stormMarch(pierces, { closeup: 1, dustLift: 11 });
  let depth = 0, walked = 0;
  for (let y = 4; y < 40; y += .25) {
    const [ax, az] = funnelAxisAt(y, 30), funnel = [ax, y, az];
    const way = new Vector3(...funnel).sub(new Vector3(...eye)).normalize(), behind = new Vector3(...funnel).addScaledVector(way, 60).toArray();
    const whole = thick(eye, bank, behind);
    const woven = [-.375, -.125, .125, .375].reduce((sum, shift) => sum + thin(eye, bank, funnel, shift).walked / 4, 0);
    assert.ok(whole.step <= thick(eye, bank, funnel).step * 1.001, `thick dust below height ${y} is walked in steps of ${whole.step.toFixed(2)}`);
    assert.ok(Math.abs(woven / whole.walked - 1) < .02, `at height ${y} the steps cover ${woven.toFixed(2)} of ${whole.walked.toFixed(2)}`);
    depth += whole.walked;
    walked += woven;
  }
  assert.ok(Math.abs(walked / depth - 1) < .002, `the steps cover ${(100 * walked / depth).toFixed(2)} % of the storm's depth`);
  geometry.dispose();
  material.dispose();
});

test('the shapes that bound the storm never cut the funnel, and its wisps fade out before the search radius ends', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const { fragmentShader } = root.getObjectByName('Supercell').material;
  const reach = funnelReach(fragmentShader), gauge = compileFunnelWidth(fragmentShader);
  let core = 1, mantle = 1, cut = '';
  for (let y = 14; y <= 66; y += 4) for (let clock = 0; clock < 120; clock += 5) {
    const [ax, az] = funnelAxisAt(y, clock), width = gauge.call('funnelWidth', [y / funnelPath.height]);
    for (let k = 0; k < 12; k++) {
      const at = r => [ax + r * width * Math.cos(k * Math.PI / 6), y, az + r * width * Math.sin(k * Math.PI / 6)];
      const fade = reach.call('plumeFadeAt', [at(1.03)]);
      if (fade < core) { core = fade; cut = `height ${y}, ${clock} s, direction ${30 * k}`; }
      mantle = Math.min(mantle, reach.call('plumeFadeAt', [at(1.2)]));
    }
  }
  assert.ok(core > .98 && mantle > .9, `the storm's bounds leave ${core.toFixed(2)} of the funnel at ${cut} and ${mantle.toFixed(2)} of its mantle`);
  for (const y of [20, 30, 40]) assert.equal(reach.call('plumeFadeAt', [[funnelPath.x0 + 24, y, funnelPath.z0]]), 0, `unbounded at height ${y}`);
  for (const [py, cap] of [[30, 1.84], [70, 1.64]]) for (let billow = -.5; billow <= .5; billow += .05) {
    let last;
    for (let r = .4; r < cap; r += .01) {
      const fade = reach.call('rimFadeAt', [r, [billow, 0], py]);
      if (last !== undefined) assert.ok(fade <= last && last - fade < .1, `step from ${last.toFixed(2)} to ${fade.toFixed(2)} at ${r.toFixed(2)} widths`);
      last = fade;
    }
    assert.ok(last < .05, `the funnel ends at ${last.toFixed(2)} of its strength at height ${py} for a billow of ${billow.toFixed(2)}`);
    assert.equal(reach.call('rimFadeAt', [.6, [billow, 0], py]), 1);
  }
});

test('Supercell reflects local frame cleanly for CCW funnel/dust spin, exact mirror symmetry, and base suction', t => {
  const { root, ticks, release } = mountPrairieStorm(5);
  t.after(release);
  const storm = root.getObjectByName('Supercell');
  const { profile, drift } = storm.material.uniforms;
  const mirroredProg = compileStormVolumeStep(storm.material.fragmentShader, false);
  const unmirroredProg = compileStormVolumeStep(storm.material.fragmentShader, true);

  const mirrorSamples = [
    { offset: [-3.2, 2.1], df: [-4.1, 1.8], ray: [.28, -.15, -.948], py: 32, sec: 12.54, activePlume: .92, sand: 0, sw: 1.8 },
    { offset: [4.4, -1.7], df: [3.1, -2.5], ray: [-.42, -.12, -.899], py: 44, sec: 19.3, activePlume: .85, sand: 0, sw: 2.1 },
    { offset: [-2.8, 2.2], df: [-4.5, 3.1], ray: [.35, -.31, -.884], py: 15, sec: 12.54, activePlume: .88, sand: 0, sw: 1.6 },
    { offset: [-3.4, 3.8], df: [-5.1, 4.4], ray: [.24, -.41, -.880], py: 6.5, sec: 15.0, activePlume: .80, sand: .65, sw: 1.4 },
  ];
  for (const s of mirrorSamples) {
    ticks.forEach(fn => fn(s.sec));
    const rot = decodeProfileRot(profile.value, s.py);
    const dr = [drift.value.x, drift.value.y];
    const a = [s.offset, s.df, s.ray, s.py, s.sec, rot, dr, s.activePlume, s.sand, s.sw];
    const b = [[-s.offset[0], s.offset[1]], [-s.df[0], s.df[1]], [-s.ray[0], s.ray[1], s.ray[2]], s.py, s.sec, rot, dr, s.activePlume, s.sand, s.sw];
    const cA = mirroredProg.call('evalColor', a), cB = unmirroredProg.call('evalColor', b);
    const mA = mirroredProg.call('evalMeta', a), mB = unmirroredProg.call('evalMeta', b);
    assert.ok(cA[3] > 0 && cB[3] > 0, `mirror sample at py=${s.py} unexpectedly culled`);
    const colErr = Math.max(...cA.map((v, i) => Math.abs(v - cB[i])));
    const metaErr = Math.max(...mA.map((v, i) => Math.abs(v - mB[i])));
    assert.ok(colErr < 1e-4 && metaErr < 1e-4, `volume mirror broken at py=${s.py} (colErr=${colErr.toExponential(2)}, metaErr=${metaErr.toExponential(2)})`);
  }

  function worldSpinAt(py, radial, sand) {
    const t0 = 6.0, dt = .25;
    ticks.forEach(fn => fn(t0));
    const rot0 = decodeProfileRot(profile.value, py);
    const dr0 = [drift.value.x, drift.value.y];
    const r0 = mirroredProg.call('evalRollLobe', [[0, radial], [0, radial], [0, -.2, -.98], py, t0, rot0, dr0, .9, sand, 1.5]);
    ticks.forEach(fn => fn(t0 + dt));
    const rot1 = decodeProfileRot(profile.value, py);
    const dr1 = [drift.value.x, drift.value.y];
    const r1 = mirroredProg.call('evalRollLobe', [[0, radial], [0, radial], [0, -.2, -.98], py, t0 + dt, rot1, dr1, .9, sand, 1.5]);
    assert.ok(!(r0[0] === -1 && r0[1] === -1) && !(r1[0] === -1 && r1[1] === -1), `spin sample culled at py=${py}, radial=${radial}`);
    const wrap = (a, b) => Math.atan2(Math.sin(b - a), Math.cos(b - a));
    const rollNow = [r0[0], r0[1]], rollNext = [r1[0], r1[1]];
    const lobeNow = [r0[2], r0[3]], lobeNext = [r1[2], r1[3]];
    const probeEps = .05;
    const ccwWorld = [radial * Math.sin(probeEps), radial * Math.cos(probeEps)];
    const rCcw = mirroredProg.call('evalRollLobe', [ccwWorld, ccwWorld, [0, -.2, -.98], py, t0, rot0, dr0, .9, sand, 1.5]);
    assert.ok(!(rCcw[0] === -1 && rCcw[1] === -1), `spin eps sample culled at py=${py}, radial=${radial}`);
    const ccwSignRoll = Math.sign(wrap(Math.atan2(rollNow[1], rollNow[0]), Math.atan2(rCcw[1], rCcw[0])));
    const ccwSignLobe = Math.sign(wrap(Math.atan2(lobeNow[1], lobeNow[0]), Math.atan2(rCcw[3], rCcw[2])));
    const dRollTime = wrap(Math.atan2(rollNow[1], rollNow[0]), Math.atan2(rollNext[1], rollNext[0]));
    const dLobeTime = wrap(Math.atan2(lobeNow[1], lobeNow[0]), Math.atan2(lobeNext[1], lobeNext[0]));
    return {
      rollCcwMotion: -dRollTime * ccwSignRoll,
      lobeCcwMotion: -dLobeTime * ccwSignLobe,
    };
  }

  const midSpin = worldSpinAt(24, 3.8, 0);
  assert.ok(midSpin.rollCcwMotion > .1, `Supercell mid-funnel roll spun clockwise (${midSpin.rollCcwMotion.toFixed(3)})`);
  assert.ok(midSpin.lobeCcwMotion > .1, `Supercell relief lobes spun clockwise (${midSpin.lobeCcwMotion.toFixed(3)})`);

  const baseSpin = worldSpinAt(4, 11.5, .8);
  assert.ok(baseSpin.rollCcwMotion > .05, `Supercell base dust/skirt spun clockwise (${baseSpin.rollCcwMotion.toFixed(3)})`);

  ticks.forEach(fn => fn(10));
  const rotBase = decodeProfileRot(profile.value, 4);
  const drBase = [drift.value.x, drift.value.y];
  let minSoil = Infinity, maxSoil = -Infinity;
  for (let i = 0; i < 24; i++) {
    const ang = i * Math.PI * 2 / 24;
    const rad = 5.4;
    const off = [rad * Math.cos(ang), rad * Math.sin(ang)];
    const s = mirroredProg.call('evalFlatSoil', [off, off, [0, -.2, -.98], 4, 10, rotBase, drBase, .9, .8, 1.4]);
    if (s[0] < minSoil) minSoil = s[0];
    if (s[0] > maxSoil) maxSoil = s[0];
  }
  assert.ok(maxSoil - minSoil > .04, `base suction vortex modulation missing (soil span ${(maxSoil - minSoil).toFixed(4)})`);
});

test('Wind damage moves all flying classes cyclonically over 60s with inflow/ejection widening and ground fallout', t => {
  const { root, ticks, release } = mountPrairieStorm(5);
  t.after(release);
  const farm = root.getObjectByName('Wind damage');
  const storm = root.getObjectByName('Supercell');
  const profile = storm.material.uniforms.profile.value;
  const prog = compileDamageVertex(farm.material.vertexShader);
  const boxes = collectBoxes(farm.geometry, (x, y, z, w) => w > 0 && y < 0);
  assert.equal(boxes.length, 113);

  let lowOmega = 0, lowN = 0, highOmega = 0, highN = 0;
  let inflowExcessSum = 0, inflowN = 0, coreExcessSum = 0, coreN = 0, ejectExcessSum = 0, ejectN = 0;
  const dt = .2;
  const sampleTs = [6, 10, 14, 24, 38, 52];
  const profByT = new Map();
  for (const sec of [...sampleTs, ...sampleTs.map(s => s + dt)]) {
    ticks.forEach(fn => fn(sec));
    profByT.set(sec, profile.image.data.slice());
  }
  const axisAt = (sec, y) => decodeProfileAxis({ image: { data: profByT.get(sec), width: profile.image.width } }, y);
  const coreRadiusAt = y => {
    const hy = Math.max(0, Math.min(1, y / funnelPath.height));
    return 3.9 + hy * (7.8 + 12.5 * hy * hy);
  };

  for (const box of boxes) {
    const mw = box.motion[3];
    const tier = Math.max(0, Math.min(1, (-box.motion[1] - 1) / 6));
    const id = (mw * 37.13) % 1;
    const rate = (.148 * (1 - tier) + .102 * tier) * (.88 + .24 * id);
    let moved = 0;
    for (const sec of sampleTs) {
      const a = evalBoxBounds(prog, box, sec, [0, 0, 0], true);
      const b = evalBoxBounds(prog, box, sec + dt, [0, 0, 0], true);
      if (a.diag > .15 && b.diag > .15 && Math.hypot(b.center[0] - a.center[0], b.center[1] - a.center[1], b.center[2] - a.center[2]) < 15) {
        const dist = Math.hypot(b.center[0] - a.center[0], b.center[1] - a.center[1], b.center[2] - a.center[2]);
        assert.ok(dist > .3, `debris box stationary at t=${sec} (dist=${dist.toFixed(4)})`);
        moved++;
        const axA = axisAt(sec, a.center[1]), axB = axisAt(sec + dt, b.center[1]);
        const angA = Math.atan2(a.center[2] - axA[1], a.center[0] - axA[0]);
        const angB = Math.atan2(b.center[2] - axB[1], b.center[0] - axB[0]);
        const dAng = Math.atan2(Math.sin(angB - angA), Math.cos(angB - angA));
        assert.ok(dAng < 0, `debris box orbited clockwise at t=${sec} (dAng=${dAng.toFixed(3)})`);
        const omega = -dAng / dt;
        if (tier < .3 && a.center[1] > 4) { lowOmega += omega; lowN++; }
        if (tier > .7 && a.center[1] > 4) { highOmega += omega; highN++; }
        const life = (sec * rate + mw) % 1;
        const r = Math.hypot(a.center[0] - axA[0], a.center[2] - axA[1]);
        const excess = r - coreRadiusAt(a.center[1]);
        if (life >= .04 && life <= .09) { inflowExcessSum += excess; inflowN++; }
        else if (life >= .30 && life <= .44) { coreExcessSum += excess; coreN++; }
        else if (life >= .82 && life <= .93) { ejectExcessSum += excess; ejectN++; }
      }
    }
    assert.ok(moved >= 3, 'debris piece stalled across 0-60s samples');
  }
  assert.ok(inflowN > 5 && coreN > 10 && ejectN > 5, 'missing inflow/core/eject samples');
  const inflowExcess = inflowExcessSum / inflowN, coreExcess = coreExcessSum / coreN, ejectExcess = ejectExcessSum / ejectN;
  assert.ok(inflowExcess > coreExcess + 3.5, `inflow radial widening missing (inflow=${inflowExcess.toFixed(2)} vs core=${coreExcess.toFixed(2)})`);
  assert.ok(ejectExcess > coreExcess + 4.5, `ejection centrifugal widening missing (eject=${ejectExcess.toFixed(2)} vs core=${coreExcess.toFixed(2)})`);
  assert.ok(lowOmega / lowN > highOmega / highN * 1.2, `expected inner/lower tier faster than upper/outer (${(lowOmega / lowN).toFixed(2)} vs ${(highOmega / highN).toFixed(2)})`);

  const loopSample = boxes.filter((_, i) => i % 10 === 0);
  for (const box of loopSample) {
    const st = auditTrajectory(prog, box, 0, 60, 30);
    assert.equal(st.stillRuns, 0, `looping debris sat still in air during 0-60s (${st.stillRuns} runs)`);
    assert.equal(st.tangentialStalls, 0, `looping debris stalled tangentially during 0-60s (${st.tangentialStalls})`);
    assert.equal(st.cw, 0, `looping debris orbited clockwise during 0-60s (${st.cw})`);
    assert.equal(st.vanishMidAir, 0, `looping debris vanished mid-air (maxFadeEndY=${st.maxFadeEndY.toFixed(2)})`);
    assert.equal(st.pops, 0, `looping debris popped mid-air (${st.pops})`);
  }

  for (const [label, pred] of [
    ['sheet', (x, y, z, w) => w >= 50 && w < 99 && y >= 0],
    ['bale', (x, y, z, w) => w >= 100 && y >= 0],
  ]) {
    const pieces = collectBoxes(farm.geometry, pred);
    assert.ok(pieces.length > 0, `missing ${label} pieces`);
    let cw = 0, ccw = 0, still = 0, stalls = 0, vanish = 0, pops = 0, worstY = 0;
    for (const p of pieces) {
      const st = auditTrajectory(prog, p, 0, 60, 30);
      cw += st.cw; ccw += st.ccw; still += st.stillRuns; stalls += st.tangentialStalls;
      vanish += st.vanishMidAir; pops += st.pops; worstY = Math.max(worstY, st.maxFadeEndY);
    }
    assert.equal(still, 0, `${label} sat still in air (${still} runs) over 0-60s`);
    assert.equal(stalls, 0, `${label} stalled tangentially (${stalls}) over 0-60s`);
    assert.ok(ccw > 100, `no in-flight CCW orbit samples for ${label}`);
    assert.equal(cw, 0, `${label} moved clockwise in ${cw} samples over 0-60s`);
    assert.equal(vanish, 0, `${label} vanished mid-air (${vanish} fades, top y=${worstY.toFixed(2)})`);
    assert.equal(pops, 0, `${label} popped mid-air (${pops})`);
  }

  let axisErrSum = 0, staticErrSum = 0, axisErrN = 0;
  for (const yBand of [22, 34]) {
    const sec = 12;
    ticks.forEach(fn => fn(sec));
    const ax = decodeProfileAxis(profile, yBand);
    let sx = 0, sz = 0, cn = 0;
    for (const box of boxes) {
      const st = evalBoxBounds(prog, box, sec, [0, 0, 0], true);
      if (st.diag > .1 && Math.abs(st.center[1] - yBand) < 7) { sx += st.center[0]; sz += st.center[2]; cn++; }
    }
    if (cn >= 6) {
      axisErrSum += Math.hypot(sx / cn - ax[0], sz / cn - ax[1]);
      staticErrSum += Math.hypot(sx / cn - funnelPath.x0, sz / cn - funnelPath.z0);
      axisErrN++;
    }
  }
  assert.ok(axisErrN > 0 && axisErrSum < staticErrSum, `debris cloud did not track curved squall-field axis (axisErr=${axisErrSum.toFixed(2)}, staticErr=${staticErrSum.toFixed(2)})`);

  const { position, motion, finish } = farm.geometry.attributes;
  for (let i = 0; i < position.count; i++) {
    if (finish.getX(i) === leaves) assert.ok(motion.getW(i) < 0);
    if (position.getZ(i) > 0 && finish.getX(i) === metal) assert.equal(motion.getW(i), 0);
  }
});

test('Wind damage recycled roof shingles move continuously over 60s, never pop, return to ground, and track banked funnel', t => {
  const { root, ticks, release } = mountPrairieStorm(5);
  t.after(release);
  const farm = root.getObjectByName('Wind damage');
  const storm = root.getObjectByName('Supercell');
  const profile = storm.material.uniforms.profile.value;
  const prog = compileDamageVertex(farm.material.vertexShader);
  const shingles = collectBoxes(farm.geometry, (x, y, z, w) => w >= 3 && w < 47 && y > 4);
  assert.ok(shingles.length > 40);

  let popped = 0, aliveAtRecycled = 0, highFadeEnds = 0;
  const restShingle = shingles[0];
  const atZero = evalBoxBounds(prog, restShingle, 0, [0, -.3532, -.4712]);
  assert.ok(Math.hypot(atZero.center[0] - restShingle.motion[0], atZero.center[1] - (restShingle.motion[1] + farmBench), atZero.center[2] - restShingle.motion[2]) < .2);

  for (const s of shingles) {
    const mw = s.motion[3];
    const sid = (mw * 17.3) % 1;
    const rate = .105 + .035 * sid;
    const cycleSec = 1 / rate;
    const baseDiag = evalBoxBounds(prog, s, 0, [0, 0, 0], true).diag;
    const pre = evalBoxBounds(prog, s, mw + 9.2 - 1 / 60, [0, 0, 0], true);
    const at = evalBoxBounds(prog, s, mw + 9.2, [0, 0, 0], true);
    const post = evalBoxBounds(prog, s, mw + 9.2 + 1 / 60, [0, 0, 0], true);
    if (Math.max(pre.diag, at.diag, post.diag) > baseDiag * .15) popped++;
    const peakRecycled = evalBoxBounds(prog, s, mw + 9.2 + cycleSec * .45, [0, 0, 0], true);
    if (peakRecycled.diag > baseDiag * .5) aliveAtRecycled++;
    const endRecycled = evalBoxBounds(prog, s, mw + 9.2 + cycleSec * .95, [0, 0, 0], true);
    if (endRecycled.center[1] > 1.5) highFadeEnds++;
  }
  assert.equal(popped, 0, `${popped} recycled shingles popped in mid-air at age 9.2`);
  assert.ok(aliveAtRecycled > 35, `shingles vanished permanently instead of recycling (${aliveAtRecycled} active)`);
  assert.equal(highFadeEnds, 0, `${highFadeEnds} recycled shingles faded out above ground at end of cycle`);

  const shingleSample = shingles.filter((_, i) => i % 6 === 0);
  for (const s of shingleSample) {
    const st = auditTrajectory(prog, s, 0, 60, 30);
    assert.equal(st.stillRuns, 0, `recycled shingle sat still in air during 0-60s (${st.stillRuns} runs)`);
    assert.equal(st.tangentialStalls, 0, `recycled shingle stalled tangentially during 0-60s (${st.tangentialStalls})`);
    assert.equal(st.cw, 0, `recycled shingle orbited clockwise during 0-60s (${st.cw})`);
    assert.equal(st.vanishMidAir, 0, `recycled shingle vanished mid-air (maxFadeEndY=${st.maxFadeEndY.toFixed(2)})`);
    assert.equal(st.pops, 0, `recycled shingle popped mid-air (${st.pops})`);
  }

  const bank134 = [0, -.3532, -.4712];
  const s0 = shingles[0];
  const tStart = s0.motion[3] + 9.2 + .05;
  const startPos = evalBoxBounds(prog, s0, tStart);
  assert.ok(startPos.center[1] < 1.5, `recycled shingle started mid-air at y=${startPos.center[1].toFixed(2)}`);

  const tMid = s0.motion[3] + 12.2;
  ticks.forEach(fn => fn(tMid));
  const flatPos = evalBoxBounds(prog, s0, tMid, [0, 0, 0]);
  const bankedPos = evalBoxBounds(prog, s0, tMid, bank134);
  const expectedBank = [
    flatPos.center[0] + bank134[0] * flatPos.center[1],
    flatPos.center[1] + bank134[1] * flatPos.center[1],
    flatPos.center[2] + bank134[2] * flatPos.center[1],
  ];
  const bankGap = Math.hypot(bankedPos.center[0] - expectedBank[0], bankedPos.center[1] - expectedBank[1], bankedPos.center[2] - expectedBank[2]);
  assert.ok(bankGap < .25, `recycled shingle drifted ${bankGap.toFixed(2)} units off banked funnel at 134 deg`);
  const axMid = decodeProfileAxis(profile, flatPos.center[1]);
  assert.ok(Math.hypot(flatPos.center[0] - axMid[0], flatPos.center[2] - axMid[1]) < 26);
});

test('the funnel core covers debris that passes behind it, and pieces in front or beside stay in view', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const farm = root.getObjectByName('Wind damage');
  const prog = compileDamageVertex(farm.material.vertexShader);
  const gauge = compileFunnelWidth(root.getObjectByName('Supercell').material.fragmentShader);
  const widths = Array.from({ length: 129 }, (_, i) => gauge.call('funnelWidth', [i / 128]));
  const pieces = collectBoxes(farm.geometry, (x, y, z, w) => w > 0 && y < 0);
  assert.match(mainBody(farm.material.fragmentShader), /^\s*if \(covered>\.5\) discard;/);
  for (const [label, eye, bank] of [
    ['flat', [0, 55, 140], [0, 0, 0]],
    ['from above', [6, 128, 118], [0, 0, 0]],
    ['folded', [0, 173, 233], [0, -.3532, -.4712]],
    ['from the left', [-60, 60, 128], [0, 0, 0]],
  ]) {
    const level = ([x, y, z]) => {
      const h = y / (1 + bank[1]);
      return [x - bank[0] * h, h, z - bank[2] * h];
    };
    const from = level(eye);
    let covered = 0, clear = 0;
    for (let sec = 12; sec < 60; sec += 1.7) for (const piece of pieces) {
      const free = evalBoxBounds(prog, piece, sec, bank, true);
      if (free.diag < .2) continue;
      const cover = piece.verts.map(v => prog.call('evalCover', [v.pos, piece.motion, v.surf, piece.finish, sec, bank, 1, eye])[0]);
      const at = level(free.center), ray = at.map((v, i) => v - from[i]), length = Math.hypot(...ray);
      let near = Infinity, along = 1, height = Infinity;
      for (let i = 0; i <= 600; i++) {
        const s = 1 - .5 * i / 600, y = from[1] + ray[1] * s;
        const [ax, az] = funnelAxisAt(y, sec);
        const reach = Math.hypot(from[0] + ray[0] * s - ax, from[2] + ray[2] * s - az) / widths[Math.round(Math.max(0, Math.min(1, y / funnelPath.height)) * 128)];
        if (y < 62 && reach < near) { near = reach; along = s; height = y; }
      }
      if (near < .5 && height < 34 && (1 - along) * length > 4) {
        covered++;
        assert.ok(cover.every(hidden => hidden > .5), `${label}: a piece ${((1 - along) * length).toFixed(1)} behind the axis at ${near.toFixed(2)} of the core shows (t=${sec.toFixed(1)}, ${cover.map(v => v.toFixed(2))})`);
      } else if (along === 1 || near > 1.35) {
        clear++;
        assert.ok(cover.every(hidden => hidden < .5), `${label}: a piece clear of the core is hidden (t=${sec.toFixed(1)}, ${near.toFixed(2)}, ${cover.map(v => v.toFixed(2))})`);
      }
    }
    assert.ok(covered > 30 && clear > 900, `${label}: ${covered} covered and ${clear} clear samples`);
  }
});

test('funnel path owner derives unclamped profile bounds and compiles under GLSL ES 300 across edits', t => {
  const { root, ticks, release } = mountPrairieStorm(5);
  t.after(release);
  const profile = root.getObjectByName('Supercell').material.uniforms.profile.value;
  let maxProfErr = 0;
  for (const sec of [0, 7, 13, 21, 34]) {
    ticks.forEach(fn => fn(sec));
    for (const y of [0, 12, 30, 55, funnelPath.height]) {
      const [ex, ez] = funnelAxisAt(y, sec);
      const [px, pz] = decodeProfileAxis(profile, y);
      maxProfErr = Math.max(maxProfErr, Math.hypot(px - ex, pz - ez));
    }
  }
  assert.ok(maxProfErr < .12, `profile texture clamped or diverged from funnelAxisAt (maxErr=${maxProfErr.toFixed(3)})`);

  const shifted = { ...funnelPath, x0: 36, z0: -22, bendAmpX: 5, bendAmpZ: 4, height: 96 };
  const shiftedBounds = profileBoundsFor(shifted);
  assert.equal(shiftedBounds.height, 96);
  for (let i = 0; i < 128; i++) {
    const h = i / 127;
    const cx = shifted.x0 + shifted.swayX * Math.sin(h * shifted.swayFreq) + shifted.tiltX * h;
    assert.ok(cx - shifted.bendAmpX > shiftedBounds.xMin && cx + shifted.bendAmpX < shiftedBounds.xMin + shiftedBounds.xSpan);
    assert.ok(shifted.z0 - shifted.bendAmpZ > shiftedBounds.zMin && shifted.z0 + shifted.bendAmpZ < shiftedBounds.zMin + shiftedBounds.zSpan);
  }

  const variants = [
    funnelPath,
    { ...funnelPath, x0: 25 },
    { ...funnelPath, x0: 24.5 },
    { ...funnelPath, bendAmpX: 3 },
    { ...funnelPath, tiltX: 4 },
    { ...funnelPath, tiltX: -10.5, bendRate: 1, bendAmpZ: -2.5 },
  ];
  const dir = mkdtempSync(join(tmpdir(), 'aac-funnel-glsl-'));
  try {
    for (let i = 0; i < variants.length; i++) {
      const p = variants[i];
      const glsl = buildFunnelAxisGlsl(p);
      const shader = join(dir, `v${i}.vert`);
      writeFileSync(shader, `#version 300 es\nprecision highp float;\nuniform float t;\n${glsl}\nvoid main(){vec2 a=funnelAxis(10.,t);gl_Position=vec4(a,0.,1.);}\n`);
      const res = spawnSync('glslangValidator', [shader], { encoding: 'utf8' });
      assert.equal(res.status, 0, `variant ${i} failed GLSL ES 300 compile: ${res.stdout}${res.stderr}`);
      const prog = program([glsl]);
      for (const [y, sec] of [[0, 0], [20, 7.5], [55, 19.2]]) {
        const h = Math.min(1, Math.max(0, y / p.height));
        const bend = sec * p.bendRate - h * p.bendTwist;
        const cpuX = p.x0 + p.swayX * Math.sin(h * p.swayFreq) + p.tiltX * h + p.bendAmpX * Math.sin(bend);
        const cpuZ = p.z0 + p.bendAmpZ * Math.sin(bend * p.bendPhaseZ + h * p.zFreq);
        const gpu = prog.call('funnelAxis', [y, sec]);
        assert.ok(Math.hypot(gpu[0] - cpuX, gpu[1] - cpuZ) < 1e-4, `emitted GLSL diverged from CPU axis: ${gpu} vs ${[cpuX, cpuZ]}`);
        if (p === funnelPath) {
          const owner = funnelAxisAt(y, sec);
          assert.ok(Math.hypot(gpu[0] - owner[0], gpu[1] - owner[1]) < 1e-4, `shipped GLSL diverged from funnelAxisAt: ${gpu} vs ${owner}`);
        }
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('looping debris spans metal, timber and soil finishes with visible varied shapes within mobile budgets', t => {
  const { root, release } = mountPrairieStorm(5);
  t.after(release);
  const farm = root.getObjectByName('Wind damage');
  const boxes = collectBoxes(farm.geometry, (x, y, z, w) => w > 0 && y < 0);
  assert.equal(boxes.length, 113);
  const counts = new Map();
  let minSpan = Infinity, maxAspect = 0;
  for (const b of boxes) {
    assert.equal(b.verts.length, 8);
    counts.set(b.finish, (counts.get(b.finish) ?? 0) + 1);
    const xs = b.verts.map(v => v.pos[0]), ys = b.verts.map(v => v.pos[1]), zs = b.verts.map(v => v.pos[2]);
    const dims = [Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys), Math.max(...zs) - Math.min(...zs)].sort((a, c) => a - c);
    minSpan = Math.min(minSpan, dims[2]);
    maxAspect = Math.max(maxAspect, dims[2] / Math.max(1e-4, dims[0]));
  }
  assert.ok((counts.get(metal) ?? 0) >= 20, `expected >= 20 metal sheets, got ${counts.get(metal) ?? 0}`);
  assert.ok((counts.get(plank) ?? 0) >= 50);
  assert.ok((counts.get(soil) ?? 0) >= 20, `expected >= 20 soil clods, got ${counts.get(soil) ?? 0}`);
  assert.ok(minSpan >= .29, `expected visible debris max-dim >= 0.29, got ${minSpan.toFixed(3)}`);
  assert.ok(maxAspect >= 8, `expected thin sheets/planks aspect >= 8, got ${maxAspect.toFixed(2)}`);
  assert.ok(farm.geometry.index.count / 3 < 22000);
});
