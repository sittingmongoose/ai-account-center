import assert from 'node:assert/strict';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { firmament } from '../hologram/worlds/firmament.js';
import { surfaceMap } from '../hologram/worlds/textures.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { bedrock } from '../hologram/worlds/canyon-shelves.js';
import * as rockShadow from '../hologram/worlds/canyon-rock-shadow.js';
import { flock } from '../hologram/worlds/canyon-swifts.js';
import { exhibit } from './browser/optics/samples.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { compileProgram } from '../../scripts/hologram/metal/compile.mjs';

const maps = new Map();
const textures = {
  acquire(name) {
    if (!maps.has(name)) maps.set(name, surfaceMap(name));
    return maps.get(name);
  },
};
const chart = exhibit('stack');
const mkLabel = (_, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h));
const kit = assembly(chart, chart.items[1].id, 'cinematic', true, mkLabel, textures, true);
const skyRig = firmament(textures);
skyRig.set(kit, 12, true, true);
kit.frame(1);
kit.tick();
kit.placed();
kit.prepareView(new THREE.Vector3(0, 260, 350), 1, 1920);

test.after(() => {
  kit.dispose();
  for (const map of maps.values()) map.dispose();
});

function analyzeSpirv(spvAsm) {
  const stack = [];
  const loopStack = [];
  const lines = spvAsm.split('\n');
  let inFn = false;
  let ops = 0, samples = 0, implicitLod = 0, explicitLod = 0, branches = 0;
  let inBranchFlow = 0, inLoopExp2 = 0, inLoopFMod = 0;
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].trim();
    if (/\bOpFunction\b/.test(s)) {
      inFn = true;
      stack.length = 0;
      loopStack.length = 0;
      continue;
    }
    if (/\bOpFunctionEnd\b/.test(s)) {
      inFn = false;
      continue;
    }
    if (!inFn || !s || s.startsWith(';')) continue;
    const label = s.match(/^(%\d+)\s*=\s*OpLabel\b/);
    if (label) {
      while (stack.length && stack[stack.length - 1] === label[1]) stack.pop();
      while (loopStack.length && loopStack[loopStack.length - 1] === label[1]) loopStack.pop();
      continue;
    }
    ops++;
    if (/\bOpBranchConditional\b/.test(s)) branches++;
    if (/\bOpImageSample/.test(s)) samples++;
    if (/\bOpImageSampleImplicitLod\b/.test(s)) implicitLod++;
    if (/\bOpImageSampleExplicitLod\b/.test(s)) explicitLod++;
    const loopMerge = s.match(/OpLoopMerge\s+(%\d+)/);
    if (loopMerge) {
      stack.push(loopMerge[1]);
      loopStack.push(loopMerge[1]);
      continue;
    }
    const selMerge = s.match(/OpSelectionMerge\s+(%\d+)/);
    if (selMerge) {
      const next = (lines[i + 1] || '').trim();
      if (!/^OpSwitch\s+%\w+\s+%\d+$/.test(next)) stack.push(selMerge[1]);
      continue;
    }
    if (/\b(OpImageSampleImplicitLod|OpDPdx|OpDPdy|OpFwidth)\b/.test(s) && stack.length > 0) inBranchFlow++;
    if (/\bExp2\b/.test(s) && loopStack.length > 0) inLoopExp2++;
    if (/\bOpFMod\b/.test(s) && loopStack.length > 0) inLoopFMod++;
  }
  return { ops, samples, implicitLod, explicitLod, branches, inBranchFlow, inLoopExp2, inLoopFMod };
}

test('F-MESA-3: all Canyon material shaders compile through SPIR-V and MSL with pinned in-branch op counts, cost ceilings and loop hoisting', () => {
  const expected = new Set([
    'Canyon sky', 'Navajo sandstone', 'Sunrise balloon', 'Far balloon',
    'Survey cairns', 'Survey stakes', 'Painted cliffs', 'Painted dunes',
    'Yucca and scree', 'Alluvial talus', 'Crosswind',
  ]);
  const budgets = {
    'Canyon sky': { maxOps: 1674, maxSamples: 36, maxImplicitLod: 0, minBranches: 22, inBranchFlow: 3, noLoopRecurrence: false },
    'Navajo sandstone': { maxOps: 656, maxSamples: 19, maxImplicitLod: 9, minBranches: 19, inBranchFlow: 6, noLoopRecurrence: false },
    'Sunrise balloon': { maxOps: 692, maxSamples: 0, maxImplicitLod: 0, minBranches: 17, inBranchFlow: 5, noLoopRecurrence: false },
    'Far balloon': { maxOps: 692, maxSamples: 0, maxImplicitLod: 0, minBranches: 17, inBranchFlow: 5, noLoopRecurrence: false },
    'Survey cairns': { maxOps: 1361, maxSamples: 17, maxImplicitLod: 12, minBranches: 48, inBranchFlow: 0, noLoopRecurrence: true },
    'Survey stakes': { maxOps: 1361, maxSamples: 17, maxImplicitLod: 12, minBranches: 48, inBranchFlow: 0, noLoopRecurrence: true },
    'Alluvial talus': { maxOps: 1361, maxSamples: 17, maxImplicitLod: 12, minBranches: 48, inBranchFlow: 0, noLoopRecurrence: true },
    'Painted cliffs': { maxOps: 1361, maxSamples: 17, maxImplicitLod: 12, minBranches: 48, inBranchFlow: 0, noLoopRecurrence: true },
    'Painted dunes': { maxOps: 1490, maxSamples: 20, maxImplicitLod: 11, minBranches: 52, inBranchFlow: 0, noLoopRecurrence: true },
    'Yucca and scree': { maxOps: 947, maxSamples: 6, maxImplicitLod: 1, minBranches: 46, inBranchFlow: 1, noLoopRecurrence: true },
    'Crosswind': { maxOps: 61, maxSamples: 3, maxImplicitLod: 3, minBranches: 0, inBranchFlow: 0, noLoopRecurrence: false },
  };
  const reserved = /\b(active|common|partition|half|fixed|output|input|filter|cast|resource|external|superp)\b/;
  const builtins = new Set(['cameraPosition', 'modelMatrix', 'modelViewMatrix', 'projectionMatrix', 'viewMatrix', 'normalMatrix', 'aacProjectionOffset', 'aacViewportHeight']);
  const found = new Set();
  const seenPrograms = new Map();
  const visit = (node) => {
    if (!node.isMesh || !node.material?.visible) return;
    const name = node.name || 'Canyon sky';
    if (!expected.has(name) || found.has(name)) return;
    found.add(name);
    const prog = programFor(node);
    assert.ok(prog, `Missing program for ${name}`);
    const { vert, frag } = shaderPair(prog);
    const body = frag.split('\n').filter(l => !l.trim().startsWith('#')).join('\n');
    assert.doesNotMatch(body, reserved, `${name} contains reserved GLSL keyword`);
    const m = node.material;
    const decls = [...(m.fragmentShader || '').matchAll(/\buniform\s+(?:highp|mediump|lowp)?\s*(?:float|int|bool|vec2|vec3|vec4|mat3|mat4|sampler2D)\s+([^;]+);/g)];
    for (const [, list] of decls) {
      for (const raw of list.split(',')) {
        const u = raw.trim().replace(/\[.*$/, '');
        if (!u || builtins.has(u)) continue;
        assert.ok(m.uniforms && u in m.uniforms, `${name} missing uniform ${u}`);
        assert.notEqual(m.uniforms[u].value, undefined, `${name} undefined uniform ${u}`);
      }
    }
    if (!seenPrograms.has(prog.key)) seenPrograms.set(prog.key, { name, prog, vert, frag });
  };
  skyRig.group.traverse(visit);
  kit.root.traverse(visit);
  assert.equal(found.size, expected.size);

  const dir = mkdtempSync(join(tmpdir(), 'aac-canyon-perf-'));
  try {
    for (const { name, prog, vert, frag } of seenPrograms.values()) {
      const compiled = compileProgram(prog);
      assert.ok(compiled.source.includes(`namespace aac_${prog.key}_f`), `${name} missing Metal fragment namespace`);
      writeFileSync(join(dir, 's.vert'), vert);
      writeFileSync(join(dir, 's.frag'), frag);
      const glsl = spawnSync('glslangValidator', ['-V', '-R', '--sdub', 'AACUniforms', '0', '0', '--aml', '-Os', '--lto', '-l', 's.vert', 's.frag'], { cwd: dir, encoding: 'utf8' });
      assert.equal(glsl.status, 0, `${name} glslangValidator failed: ${glsl.stdout}${glsl.stderr}`);
      const val = spawnSync('spirv-val', ['frag.spv'], { cwd: dir, encoding: 'utf8' });
      assert.equal(val.status, 0, `${name} spirv-val failed: ${val.stderr}`);
      const dis = spawnSync('spirv-dis', ['frag.spv'], { cwd: dir, encoding: 'utf8' });
      assert.equal(dis.status, 0, `${name} spirv-dis failed`);
      const stats = analyzeSpirv(dis.stdout);
      const gate = budgets[name];
      assert.equal(stats.inBranchFlow, gate.inBranchFlow, `${name} in-branch flow op count drifted: ${stats.inBranchFlow} !== ${gate.inBranchFlow}`);
      assert.ok(stats.ops <= gate.maxOps, `${name} SPIR-V ops ${stats.ops} > ${gate.maxOps}`);
      assert.ok(stats.samples <= gate.maxSamples, `${name} SPIR-V samples ${stats.samples} > ${gate.maxSamples}`);
      assert.ok(stats.implicitLod <= gate.maxImplicitLod, `${name} SPIR-V implicitLod ${stats.implicitLod} > ${gate.maxImplicitLod}`);
      assert.ok(stats.branches >= gate.minBranches, `${name} SPIR-V early-out branches ${stats.branches} < ${gate.minBranches}`);
      if (gate.noLoopRecurrence) {
        assert.equal(stats.inLoopExp2, 0, `${name} moved Exp2 inside loop`);
        assert.equal(stats.inLoopFMod, 0, `${name} moved OpFMod inside loop`);
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('F-MESA-2: Canyon sky keeps baseline program and SPIR-V CSE for 0.16*lace to prevent Apple GPU fast-math FMA drift', () => {
  let skyMesh = null;
  skyRig.group.traverse(n => {
    if (n.isMesh && n.material?.visible && (!n.name || n.name === 'Canyon sky')) skyMesh = n;
  });
  assert.ok(skyMesh, 'Canyon sky mesh missing');
  const prog = programFor(skyMesh);
  assert.ok(prog, 'Missing program for Canyon sky');
  assert.equal(prog.key, 'p8b201fddfef797eb', 'Canyon sky must stay exact baseline to avoid Apple GPU fast-math FMA drift');
  const compiled = compileProgram(prog);
  assert.match(compiled.source, /float _\d+ = 0\.1599999964237213134765625 \* _\d+;/);
  assert.doesNotMatch(compiled.source, /_\d+ \+ \(0\.1599999964237213134765625 \* _\d+\)/);
  assert.doesNotMatch(kit.sky.fragmentShader, /if \(47\.\*b\+28\.\*c>12\.99\)/);
  assert.match(kit.sky.fragmentShader, /float deck = smoothstep\(\.38,\.814,\.47\*billow\+\.28\*cloud\+\.16\*lace\+\.09\*curls\)/);
  assert.match(kit.sky.fragmentShader, /float silver = cirrus\*\(1\.-smoothstep\(\.45,\.72,billow\+\.16\*lace\)\)/);
});

const shadowWidth = 672, shadowHeight = 888, shadowDensity = 12;
const shadowRise = 0.46 / (0.86 ** 2 + 0.55 ** 2);
function unprojectShadow(px, py, depth) {
  const u = (px + 0.5) / shadowDensity - 28;
  const det = 0.86 * 0.86 + 0.55 * 0.55;
  return [
    (-0.86 * depth - 0.55 * u) / det,
    (py + 0.5) / shadowDensity - 20 + shadowRise * depth,
    (-0.55 * depth + 0.86 * u) / det,
  ];
}

function refCastShadow(geometry, colX, colZ) {
  const points = geometry.attributes.position;
  const index = geometry.index.array;
  const pixels = new Uint8Array(2 * shadowWidth * shadowHeight);
  const proj = new Float32Array(points.count * 3);
  for (let i = 0; i < points.count; i++) {
    const x = points.getX(i) + colX, z = points.getZ(i) + colZ;
    const depth = -0.86 * x - 0.55 * z;
    proj[3 * i] = (-0.55 * x + 0.86 * z + 28) * shadowDensity - 0.5;
    proj[3 * i + 1] = (points.getY(i) - shadowRise * depth + 20) * shadowDensity - 0.5;
    proj[3 * i + 2] = (depth + 64) * 512;
  }
  for (let i = 0; i < index.length; i += 3) {
    const a = index[i] * 3, b = index[i + 1] * 3, c = index[i + 2] * 3;
    const x = proj[a], y = proj[a + 1], z = proj[a + 2];
    const bx = proj[b] - x, by = proj[b + 1] - y, bz = proj[b + 2] - z;
    const cx = proj[c] - x, cy = proj[c + 1] - y, cz = proj[c + 2] - z;
    const area = bx * cy - by * cx;
    if (area < 0.0001) continue;
    const x0 = Math.max(0, Math.ceil(x + Math.min(0, bx, cx)));
    const x1 = Math.min(shadowWidth - 1, Math.floor(x + Math.max(0, bx, cx)));
    const y0 = Math.max(0, Math.ceil(y + Math.min(0, by, cy)));
    const y1 = Math.min(shadowHeight - 1, Math.floor(y + Math.max(0, by, cy)));
    for (let row = y0; row <= y1; row++) {
      for (let col = x0; col <= x1; col++) {
        const u = ((col - x) * cy - (row - y) * cx) / area;
        const v = ((row - y) * bx - (col - x) * by) / area;
        if (u < 0 || v < 0 || u + v > 1) continue;
        const depth = Math.round(z + u * bz + v * cz);
        const k = 2 * (row * shadowWidth + col);
        if (depth <= pixels[k] * 256 + pixels[k + 1]) continue;
        pixels[k] = depth >> 8;
        pixels[k + 1] = depth & 255;
      }
    }
  }
  return pixels;
}

test('F-MESA-1: rock shadow cast matches single-division barycentrics on grid-aligned edges and valid neighbors', () => {
  const edgeAligned = new THREE.BufferGeometry();
  edgeAligned.setAttribute('position', new THREE.Float32BufferAttribute([
    ...unprojectShadow(200, 200, 0), ...unprojectShadow(212, 202, 1.5), ...unprojectShadow(205, 205, 3.0),
  ], 3));
  edgeAligned.setIndex([0, 1, 2]);
  const refAligned = refCastShadow(edgeAligned, 0, 0);
  const uAligned = rockShadow.shadows({ animate() {}, release() {} }, edgeAligned, { x: 0, z: 0 });
  const gotAligned = uAligned.depths.value.image.data;
  const edgeIdx = (202 * shadowWidth + 212) * 2;
  assert.equal((gotAligned[edgeIdx] << 8) + gotAligned[edgeIdx + 1], 33536);
  for (let i = 0; i < refAligned.length; i++) assert.equal(gotAligned[i], refAligned[i]);
  uAligned.depths.value.dispose();
  edgeAligned.dispose();

  const nbrGeo = new THREE.BufferGeometry();
  nbrGeo.setAttribute('position', new THREE.Float32BufferAttribute([0, 4, 0, 2, 4, 0, 0, 8, 2], 3));
  nbrGeo.setIndex([0, 1, 2]);
  const refNbr = refCastShadow(nbrGeo, 0, 0);
  const uNbr = rockShadow.shadows({ animate() {}, release() {} }, nbrGeo, { x: 0, z: 0 });
  for (let i = 0; i < refNbr.length; i++) assert.equal(uNbr.depths.value.image.data[i], refNbr[i]);
  uNbr.depths.value.dispose();
  nbrGeo.dispose();

  const subPxGeo = new THREE.BufferGeometry();
  subPxGeo.setAttribute('position', new THREE.Float32BufferAttribute([
    ...unprojectShadow(200.3, 200.3, 0), ...unprojectShadow(212.3, 202.3, 1.5), ...unprojectShadow(205.3, 205.3, 3.0),
  ], 3));
  subPxGeo.setIndex([0, 1, 2]);
  const refSub = refCastShadow(subPxGeo, 0, 0);
  const uSub = rockShadow.shadows({ animate() {}, release() {} }, subPxGeo, { x: 0, z: 0 });
  for (let i = 0; i < refSub.length; i++) assert.equal(uSub.depths.value.image.data[i], refSub[i]);
  uSub.depths.value.dispose();
  subPxGeo.dispose();
});

test('F-MESA-4: rock shadow bounds and shadowMax enclose every occupied texel and match baseline border clipping for JS and nativeCast', () => {
  const dunes = kit.root.getObjectByName('Painted dunes').material;
  const data = dunes.uniforms.depths.value.image.data;
  const b = dunes.uniforms.shadowBounds.value;
  const sMax = dunes.uniforms.shadowMax.value;
  assert.ok(b && typeof b.x === 'number');
  assert.ok(b.x > 0 && b.z < shadowWidth && b.y > 0 && b.w < shadowHeight);
  let maxDepth = -64, outside = 0;
  for (let row = 0; row < shadowHeight; row++) {
    for (let col = 0; col < shadowWidth; col++) {
      const k = (row * shadowWidth + col) * 2;
      const hi = data[k], lo = data[k + 1];
      if (hi || lo) {
        const d = (hi / 255) * 127.5 + (lo / 255) * 0.498046875 - 64;
        if (d > maxDepth) maxDepth = d;
        if (col < b.x || col >= b.z || row < b.y || row >= b.w) outside++;
      }
    }
  }
  assert.equal(outside, 0);
  assert.ok(sMax > maxDepth);

  const edgeGeo = new THREE.BufferGeometry();
  edgeGeo.setAttribute('position', new THREE.Float32BufferAttribute([
    0, 45.8, 32.3, 0, 46.5, 32.8, 0.4, 46.5, 32.3,
  ], 3));
  edgeGeo.setIndex([0, 1, 2]);
  const edgeU = rockShadow.shadows({ animate() {}, release() {} }, edgeGeo, { x: 0, z: 0 });
  assert.equal(edgeU.shadowBounds.value.z, shadowWidth);
  assert.equal(edgeU.shadowBounds.value.w, shadowHeight);
  edgeU.depths.value.dispose();
  edgeGeo.dispose();

  const evalSun = (texData, bounds, maxD, atX, atY, depth, baseline) => {
    if (baseline) {
      if (atX < 0 || atY < 0 || atX >= shadowWidth || atY >= shadowHeight) return 1;
    } else {
      if (depth + 0.072 >= maxD) return 1;
      if (atX < bounds.x || atY < bounds.y || atX >= bounds.z || atY >= bounds.w) return 1;
    }
    const sample = (ux, uy, target) => {
      const cx = Math.min(shadowWidth - 1, Math.max(0, Math.floor(ux * shadowWidth)));
      const cy = Math.min(shadowHeight - 1, Math.max(0, Math.floor(uy * shadowHeight)));
      const k = (cy * shadowWidth + cx) * 2;
      const dist = (texData[k] / 255) * 127.5 + (texData[k + 1] / 255) * 0.498046875 - 64;
      return dist < -63 ? 0 : THREE.MathUtils.smoothstep(dist - target, 0.018, 0.13);
    };
    const ux = (Math.floor(atX) + 0.5) / shadowWidth, uy = (Math.floor(atY) + 0.5) / shadowHeight;
    const sx = 1 / shadowWidth, sy = 1 / shadowHeight;
    const fx = atX - Math.floor(atX), fy = atY - Math.floor(atY);
    const target = depth + 0.055 / 0.415;
    const s00 = sample(ux, uy, target), s10 = sample(ux + sx, uy, target);
    const s01 = sample(ux, uy + sy, target), s11 = sample(ux + sx, uy + sy, target);
    return 1 - ((s00 * (1 - fx) + s10 * fx) * (1 - fy) + (s01 * (1 - fx) + s11 * fx) * fy);
  };

  const maxBorderGeo = new THREE.BufferGeometry();
  maxBorderGeo.setAttribute('position', new THREE.Float32BufferAttribute([
    ...unprojectShadow(669, 885, 0), ...unprojectShadow(673, 885, 0), ...unprojectShadow(671, 889, 0),
  ], 3));
  maxBorderGeo.setIndex([0, 1, 2]);
  const uMaxB = rockShadow.shadows({ animate() {}, release() {} }, maxBorderGeo, { x: 0, z: 0 });
  const maxBData = uMaxB.depths.value.image.data;
  assert.equal((maxBData[(887 * shadowWidth + 671) * 2] << 8) + maxBData[(887 * shadowWidth + 671) * 2 + 1], 32768);
  assert.equal(uMaxB.shadowBounds.value.z, shadowWidth);
  assert.equal(uMaxB.shadowBounds.value.w, shadowHeight);
  assert.equal(evalSun(maxBData, uMaxB.shadowBounds.value, uMaxB.shadowMax.value, 671.5, 887.5, -5, false), 0);
  assert.equal(evalSun(maxBData, uMaxB.shadowBounds.value, uMaxB.shadowMax.value, 671.5, 887.5, -5, true), 0);
  assert.equal(evalSun(maxBData, uMaxB.shadowBounds.value, uMaxB.shadowMax.value, 672.2, 887.2, -5, false), 1);
  assert.equal(evalSun(maxBData, uMaxB.shadowBounds.value, uMaxB.shadowMax.value, 672.2, 887.2, -5, true), 1);
  uMaxB.depths.value.dispose();
  maxBorderGeo.dispose();

  const minBorderGeo = new THREE.BufferGeometry();
  minBorderGeo.setAttribute('position', new THREE.Float32BufferAttribute([
    ...unprojectShadow(-2, -2, 0), ...unprojectShadow(2, -2, 0), ...unprojectShadow(0, 2, 0),
  ], 3));
  minBorderGeo.setIndex([0, 1, 2]);
  const uMinB = rockShadow.shadows({ animate() {}, release() {} }, minBorderGeo, { x: 0, z: 0 });
  const minBData = uMinB.depths.value.image.data;
  assert.equal((minBData[0] << 8) + minBData[1], 32768);
  assert.equal(uMinB.shadowBounds.value.x, 0);
  assert.equal(uMinB.shadowBounds.value.y, 0);
  const minInCand = evalSun(minBData, uMinB.shadowBounds.value, uMinB.shadowMax.value, 0.2, 0.2, -5, false);
  const minInBase = evalSun(minBData, uMinB.shadowBounds.value, uMinB.shadowMax.value, 0.2, 0.2, -5, true);
  assert.equal(minInCand, minInBase);
  assert.ok(minInCand < 0.1);
  assert.equal(evalSun(minBData, uMinB.shadowBounds.value, uMinB.shadowMax.value, -0.2, 0.2, -5, false), 1);
  assert.equal(evalSun(minBData, uMinB.shadowBounds.value, uMinB.shadowMax.value, -0.2, 0.2, -5, true), 1);
  uMinB.depths.value.dispose();
  minBorderGeo.dispose();

  const mesas = [];
  kit.root.traverse(n => {
    if (n.isMesh && n.name === 'Navajo sandstone') {
      const ox = n.material.uniforms.offsetXZ.value;
      mesas.push({ g: n.geometry, col: { x: ox.x, z: ox.y } });
    }
  });
  const fk = { animate() {}, release() {} };
  let natCalls = 0, uNat;
  rockShadow.installRockShadows(() => { natCalls++; return true; });
  try {
    for (const { g, col } of mesas) uNat = rockShadow.shadows(fk, g, col);
  } finally {
    rockShadow.installRockShadows(null);
  }
  assert.equal(natCalls, mesas.length);
  assert.equal(uNat.shadowBounds.value.x, b.x);
  assert.equal(uNat.shadowBounds.value.y, b.y);
  assert.equal(uNat.shadowBounds.value.z, b.z);
  assert.equal(uNat.shadowBounds.value.w, b.w);
  assert.equal(uNat.shadowMax.value, sMax);
  uNat.depths.value.dispose();

  assert.equal(typeof rockShadow.emptyShadowUniforms, 'function');
  const empty = rockShadow.emptyShadowUniforms();
  assert.equal(empty.reveal.value, 0);
  assert.equal(empty.shadowMax.value, -64);
  assert.ok(empty.shadowBounds.value.x > empty.shadowBounds.value.z);
});

test('F-MESA-3: clearShade UV box covers >= 9% of sceneryDepth, is strictly zero across tap footprint and preserves sub-floor receivers', () => {
  const dunes = kit.root.getObjectByName('Painted dunes').material;
  const tex = dunes.uniforms.sceneryDepth.value;
  const verifyTex = (t) => {
    const cs = t.userData.clearShade;
    assert.ok(cs, 'clearShade box missing on sceneryDepth');
    const w = t.image.width, h = t.image.height, d = t.image.data;
    assert.ok(cs.z > cs.x && cs.w > cs.y);
    const areaRatio = (cs.z - cs.x) * (cs.w - cs.y);
    assert.ok(areaRatio >= 0.09, `clearShade area ratio ${areaRatio.toFixed(4)} fell below 0.09 cost floor`);
    const cMin = Math.max(0, Math.floor(cs.x * w - 2));
    const cMax = Math.min(w - 1, Math.ceil(cs.z * w + 2));
    const rMin = Math.max(0, Math.floor(cs.y * h - 2));
    const rMax = Math.min(h - 1, Math.ceil(cs.w * h + 2));
    let nz = 0;
    for (let r = rMin; r <= rMax; r++) {
      for (let c = cMin; c <= cMax; c++) if (d[r * w + c] !== 0) nz++;
    }
    assert.equal(nz, 0);
  };
  verifyTex(tex);
  const packedCopy = new Uint8Array(tex.image.data);
  scenerySource({ read(name) { return name === 'desert-shade' ? packedCopy : undefined; } });
  const kitPacked = assembly(chart, chart.items[1].id, 'cinematic', true, mkLabel, textures, true);
  try {
    verifyTex(kitPacked.root.getObjectByName('Painted dunes').material.uniforms.sceneryDepth.value);
  } finally {
    kitPacked.dispose();
    scenerySource(null);
  }
  assert.match(dunes.fragmentShader, /textureLod\(sceneryDepth,uv,0\.\)/);
  assert.match(dunes.fragmentShader, /p\.y<=-2\.025 \|\| depthUV\.x<clearShade\.x/);
  assert.match(dunes.fragmentShader, /point\.y>-2\.055 && uv\.x>=clearShade\.x/);
  const occluderZero = 0 * 25.5 - 2;
  assert.ok(THREE.MathUtils.smoothstep(occluderZero - (-2.1), 0.025, 0.24) > 0);
  assert.equal(THREE.MathUtils.smoothstep(occluderZero - (-2.0), 0.025, 0.24), 0);
});

test('F-MESA-3: Navajo sandstone skips back-lit shadow lookups while preserving selected glint and cap normalization', () => {
  const rock = kit.root.getObjectByName('Navajo sandstone').material.fragmentShader;
  assert.match(rock, /float exposure = \(nds>-\.39 \|\| g>0\.\) \? sunlightAt\(p,facet\) : 0\.;/);
  assert.match(rock, /fracture = splitRock\([\s\S]+if \(face<=0\.\) \{ N = normalize\(N\); return vec3\(1\.\); \}/);
  const sun = new THREE.Vector3(-0.86, 0.46, -0.55).normalize();
  const ortho = new THREE.Vector3(0, 1, 0).addScaledVector(sun, -sun.y).normalize();
  const nBack = sun.clone().multiplyScalar(-0.45).addScaledVector(ortho, Math.sqrt(1 - 0.45 * 0.45));
  const view = sun.clone().negate().addScaledVector(ortho, 0.05).normalize();
  const half = sun.clone().add(view).normalize();
  const nds = nBack.dot(sun);
  const g = Math.max(0, nBack.dot(half));
  assert.ok(nds <= -0.39);
  assert.ok(g > 0.85);
  assert.equal(Math.max(0, nds), 0);
  assert.equal(THREE.MathUtils.smoothstep(nds, -0.39, 0.42), 0);
  assert.ok(g ** 26 > 0.01);
});

test('F-MESA-3 and F-MESA-6: Painted cliffs, Yucca and scree, surveyShade and penumbra short-circuit exact shadow bounds with baseline fan.y', () => {
  const cliffs = kit.root.getObjectByName('Painted cliffs').material.fragmentShader;
  const brush = kit.root.getObjectByName('Yucca and scree').material.fragmentShader;
  for (const code of [cliffs, brush]) {
    assert.match(code, /if \(a\.w>\.5 && abs\(q\.y-a\.z\)<d\.z\+8\.\+fan\.y\)/);
    assert.match(code, /if \(shade<1\.\) shade = max\(shade,sceneShade\(/);
    assert.match(code, /if \(shade<\.8\) shade = max\(shade,hawkShade\(/);
    assert.match(code, /if \(shade<\.72\) shade = max\(shade,passingShade\(/);
    assert.match(code, /if \(shade<1\.\) shade = max\(shade,surveyShade\(p\)\.x\);/);
    assert.match(code, /if \(j0>=0\. && ax-j0\*a\.y<=xLim\)/);
    assert.match(code, /if \(s2<1\.5376\)/);
    assert.match(code, /if \(area<\.001\) return 0\.;[\s\S]+if \(reach<0\.\) return 0\.;/);
  }
  for (let j0 = 0; j0 < 9; j0++) {
    let bit = Math.fround(2 ** (-j0 - 1));
    let parity = 1 - 2 * (j0 % 2);
    for (let k = 0; k <= j0; k++) {
      const j = j0 - k;
      assert.equal(bit, Math.fround(2 ** (-j - 1)));
      assert.equal(parity, 1 - 2 * (j % 2));
      bit = Math.fround(bit * 2);
      parity = -parity;
    }
  }
});

test('F-MESA-3 and F-MESA-6: bedrock dense grid matches brute scan, enforces cell-scan/zero-read work gates and preserves splitCell precision', () => {
  const wrapReads = (geo) => {
    let reads = 0;
    const proxyOf = (arr) => new Proxy(arr, {
      get(target, prop) {
        if (typeof prop === 'string' && prop !== 'length' && Number.isInteger(Number(prop))) reads++;
        return Reflect.get(target, prop, target);
      },
    });
    const wrapped = {
      attributes: { position: { array: proxyOf(geo.attributes.position.array) } },
      index: { array: proxyOf(geo.index.array) },
    };
    return { wrapped, reset: () => { reads = 0; }, count: () => reads };
  };

  for (const name of ['Painted dunes', 'Painted cliffs']) {
    const geo = kit.root.getObjectByName(name).geometry;
    const { wrapped, reset, count } = wrapReads(geo);
    const query = bedrock(wrapped);
    const pos = geo.attributes.position.array;
    const idx = geo.index.array;
    const brute = (x, z) => {
      let best = -Infinity;
      for (let i = 0; i < idx.length; i += 3) {
        const a = 3 * idx[i], b = 3 * idx[i + 1], c = 3 * idx[i + 2];
        const ax = pos[a], az = pos[a + 2], bx = pos[b], bz = pos[b + 2], cx = pos[c], cz = pos[c + 2];
        const u = bx - ax, v = bz - az, s = cx - ax, t = cz - az, area = v * s - u * t;
        if (area <= 0) continue;
        const m = ((z - az) * s - (x - ax) * t) / area;
        const n = ((x - ax) * v - (z - az) * u) / area;
        if (m < 0 || n < 0 || m + n > 1) continue;
        best = Math.max(best, pos[a + 1] * (1 - m - n) + pos[b + 1] * m + pos[c + 1] * n);
      }
      return best;
    };
    const pts = [];
    for (let i = 0; i < 60; i++) pts.push([-60 + i * 2.1, -40 + ((i * 19) % 80)]);
    for (const [x, z] of pts) assert.ok(Object.is(query(x, z), brute(x, z)), `${name} mismatch at (${x},${z})`);
    reset();
    for (const [x, z] of pts) query(x, z);
    assert.equal(count(), 0, `${name} bedrock must perform 0 vertex/index array reads on cached queries`);
    assert.equal(query(9999, 9999), -Infinity);
  }

  const densePos = [], denseIdx = [];
  for (let i = 0; i < 20; i++) {
    const sx = i % 4, sz = (i >> 2) % 4, v = i * 3;
    densePos.push(sx + 0.1, 5 + i * 0.1, sz + 0.1, sx + 0.1, 5 + i * 0.1, sz + 0.9, sx + 0.9, 5 + i * 0.1, sz + 0.1);
    denseIdx.push(v, v + 1, v + 2);
  }
  for (let i = 0; i < 2; i++) {
    const v = (20 + i) * 3;
    densePos.push(4.1, 3 + i, 0.1, 4.1, 3 + i, 0.9, 4.9, 3 + i, 0.1);
    denseIdx.push(v, v + 1, v + 2);
  }
  const synGeo = {
    attributes: { position: { array: new Float64Array(densePos) } },
    index: { array: new Uint16Array(denseIdx) },
  };
  const { wrapped: synWrapped, reset: synReset, count: synCount } = wrapReads(synGeo);
  const synQuery = bedrock(synWrapped);
  synReset();
  assert.equal(synQuery(4.2, 0.2), 4);
  assert.equal(synCount(), 0, 'sparse cell query must not trigger splitCell or source array reads');
  synReset();
  assert.ok(synQuery(0.2, 0.2) >= 5);
  assert.equal(synCount(), 9 * 20, 'first dense cell query must lazily run splitCell over exact original vertices');
  synReset();
  for (let i = 0; i < 200; i++) synQuery(0.2 + (i % 4), 0.2 + ((i >> 2) % 4));
  assert.equal(synCount(), 0, 'steady-state dense cell queries must perform 0 source array reads');

  const precPos = [3, 10, 0, 1 - 1e-16, 10, 0, 3, 10, 2];
  const precIdx = [0, 1, 2];
  for (let i = 1; i <= 11; i++) {
    const v = i * 3;
    precPos.push(2.1, 1, 2.1, 2.9, 1, 2.1, 2.1, 1, 2.9);
    precIdx.push(v, v + 2, v + 1);
  }
  const precGeo = {
    attributes: { position: { array: new Float64Array(precPos) } },
    index: { array: new Uint16Array(precIdx) },
  };
  const precQuery = bedrock(precGeo);
  assert.equal(precQuery(1 - 1e-16, 0), 10);
  assert.equal(precQuery(1.5, 0.25), 10);

  const emptyGeo = new THREE.BufferGeometry();
  emptyGeo.setAttribute('position', new THREE.Float32BufferAttribute([], 3));
  emptyGeo.setIndex([]);
  assert.equal(bedrock(emptyGeo)(0, 0), -Infinity);
});

test('F-MESA-3 and F-MESA-5: surveySupports caps entrance place() calls, keeps staggered reveal, restores layout after layer changes without prepareView and swifts flock stays finite', () => {
  const emptyKit = assembly({ ...chart, items: [] }, null, 'cinematic', true, mkLabel, textures, true);
  try {
    emptyKit.frame(1);
    emptyKit.prepareView(new THREE.Vector3(0, 260, 350), 1, 1920);
    const d = emptyKit.root.getObjectByName('Painted dunes').material;
    assert.equal(d.uniforms.survey.value[3], 0);
    assert.equal(d.uniforms.reveal.value, 0);
  } finally {
    emptyKit.dispose();
  }

  const entKit = assembly(chart, chart.items[1].id, 'cinematic', true, mkLabel, textures, true);
  try {
    const d = entKit.root.getObjectByName('Painted dunes').material;
    const stones = entKit.root.getObjectByName('Survey cairns');
    const stakes = entKit.root.getObjectByName('Survey stakes');
    const totalCols = stones.count;
    entKit.frame(0.10);
    assert.equal(stakes.visible, false);
    assert.equal(d.uniforms.survey.value[3], 0);
    entKit.frame(0.25);
    assert.equal(stakes.visible, true);
    const midShown = d.uniforms.survey.value[3];
    assert.ok(midShown > 0 && midShown < totalCols);
    entKit.frame(0);
    const vStones0 = stones.instanceMatrix.version;
    const vStakes0 = stakes.instanceMatrix.version;
    for (let f = 1; f <= 180; f++) entKit.frame(f / 180);
    const stoneUpdates = stones.instanceMatrix.version - vStones0;
    const stakeUpdates = stakes.instanceMatrix.version - vStakes0;
    assert.ok(stoneUpdates >= 9 && stoneUpdates <= 10, `expected <= 10 entrance place() calls, got ${stoneUpdates}`);
    assert.equal(stakeUpdates, stoneUpdates);
  } finally {
    entKit.dispose();
  }

  const layerKit = assembly(chart, chart.items[1].id, 'cinematic', true, mkLabel, textures, true);
  try {
    const d = layerKit.root.getObjectByName('Painted dunes').material;
    const stones = layerKit.root.getObjectByName('Survey cairns');
    const stakes = layerKit.root.getObjectByName('Survey stakes');
    const totalCols = stones.count;
    layerKit.frame(0);
    layerKit.prepareView(new THREE.Vector3(0, 240, 350), 1, 1200);
    stakes.layers.set(2);
    layerKit.frame(1);
    stakes.layers.set(0);
    layerKit.frame(0.6);
    assert.equal(d.uniforms.survey.value[3], totalCols);
    const arr = stones.instanceMatrix.array;
    for (let i = 0; i < totalCols; i++) assert.ok(arr[i * 16 + 13] > -50, `stone ${i} stayed hidden at y=${arr[i * 16 + 13]}`);

    layerKit.prepareView(new THREE.Vector3(0, 240, 350), 1, 1200);
    assert.equal(d.uniforms.survey.value[3], totalCols);

    layerKit.frame(1);
    stakes.layers.set(2);
    layerKit.prepareView(new THREE.Vector3(0, 240, 350), 1, 1200);
    assert.equal(d.uniforms.survey.value[3], 0);
    stakes.layers.set(0);
    layerKit.frame(1);
    assert.equal(d.uniforms.survey.value[3], 0);
    layerKit.frame(0.6);
    assert.equal(d.uniforms.survey.value[3], totalCols);
    layerKit.prepareView(new THREE.Vector3(0, 240, 350), 1, 1200);
    assert.equal(d.uniforms.survey.value[3], totalCols);
  } finally {
    layerKit.dispose();
  }

  const ticks = [];
  const fKit = { root: new THREE.Group(), phase: { time: { value: 0 }, frozen: false }, tick(f) { ticks.push(f); }, release() {} };
  flock(THREE, fKit);
  ticks[0](12.5);
  const swifts = fKit.root.getObjectByName('Soaring swifts');
  const pos = swifts.geometry.attributes.position.array;
  const norm = swifts.geometry.attributes.normal.array;
  assert.ok(pos.length > 0 && norm.length === pos.length);
  for (let i = 0; i < pos.length; i++) {
    assert.ok(Number.isFinite(pos[i]) && Number.isFinite(norm[i]));
  }
});
