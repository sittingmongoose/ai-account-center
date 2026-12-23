import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { outcrops, puffinPerches } from '../hologram/worlds/skerry-chart.js';
import { boathouse } from '../hologram/worlds/haven.js';
import { exhibit } from './browser/optics/samples.js';

function rockFloor(geometry) {
  const { position, pigment } = geometry.attributes;
  const index = geometry.index.array;
  const faces = [];
  for (let i = 0; i < index.length; i += 3) {
    if (pigment.getW(index[i]) !== 0) continue;
    faces.push(new THREE.Triangle().setFromAttributeAndIndices(position, index[i], index[i + 1], index[i + 2]));
  }
  const ray = new THREE.Ray(new THREE.Vector3(), new THREE.Vector3(0, -1, 0));
  const hit = new THREE.Vector3();
  return (x, z) => {
    ray.origin.set(x, 60, z);
    let top = -Infinity;
    for (const face of faces) {
      if (ray.intersectTriangle(face.a, face.b, face.c, false, hit)) top = Math.max(top, hit.y);
    }
    return top;
  };
}

function measurePuffins(geometry) {
  const { position, pigment, hinge } = geometry.attributes;
  const floor = rockFloor(geometry);
  const birds = new Map();
  const v = new THREE.Vector3();
  for (let i = 0; i < position.count; i++) {
    const kind = pigment.getW(i);
    if (kind !== 2 && kind !== 3) continue;
    const hx = hinge.getX(i), hz = hinge.getY(i);
    const key = hx.toFixed(4) + ',' + hz.toFixed(4);
    if (!birds.has(key)) {
      birds.set(key, {
        hx, hz, count: 0, minY: Infinity, maxY: -Infinity,
        bellyMinY: Infinity, headMinY: Infinity,
        headSumX: 0, headSumZ: 0, headCount: 0,
        verts: [], headVerts: [],
      });
    }
    const bird = birds.get(key);
    v.fromBufferAttribute(position, i);
    bird.count++;
    bird.minY = Math.min(bird.minY, v.y);
    bird.maxY = Math.max(bird.maxY, v.y);
    bird.verts.push(v.clone());
    if (kind === 2 && pigment.getX(i) > .7 && pigment.getY(i) > .7) {
      bird.bellyMinY = Math.min(bird.bellyMinY, v.y);
    }
    if (kind === 3) {
      bird.headMinY = Math.min(bird.headMinY, v.y);
      if (pigment.getX(i) < .05 && pigment.getY(i) < .05) {
        bird.headSumX += v.x;
        bird.headSumZ += v.z;
        bird.headCount++;
      }
      bird.headVerts.push(v.clone());
    }
  }
  const placements = puffinPerches.map(({ ledge, dx, dz, yaw, size }) =>
    [outcrops[ledge][0] + dx, outcrops[ledge][1] + dz, outcrops[ledge][5] * .88, yaw, size]);
  return [...birds.values()].map(bird => {
    const match = placements.reduce((best, item) => {
      const d = Math.hypot(bird.hx - item[0], bird.hz - item[1]);
      return d < best.d ? { d, item } : best;
    }, { d: Infinity, item: null }).item;
    const [px, pz, expectedCrown, yaw, baseSize] = match;
    const crown = floor(px, pz);
    const c = Math.cos(yaw), s = Math.sin(yaw);
    let minZ = Infinity, maxZ = -Infinity;
    for (const p of bird.verts) {
      const localZ = (p.x - px) * s + (p.z - pz) * c;
      minZ = Math.min(minZ, localZ);
      maxZ = Math.max(maxZ, localZ);
    }
    const standingHeight = bird.maxY - crown;
    const length = maxZ - minZ;
    const footEmbed = crown - bird.minY;
    const scale = standingHeight / (baseSize * 2.232);
    return {
      ...bird, px, pz, yaw, baseSize, crown, expectedCrown,
      standingHeight, length, footEmbed, scale,
      headMeanX: bird.headSumX / bird.headCount,
      headMeanZ: bird.headSumZ / bird.headCount,
    };
  }).sort((a, b) => a.px - b.px);
}

test('Lighthouse puffins are scaled below the adjacent boathouse door while staying above ledge grass, grounded, proportioned and aligned with their head hinge and contact shadow', t => {
  const chart = exhibit('heat');
  const rig = assembly(chart, chart.items[44].id, 'cinematic', true, (_, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h)));
  t.after(() => rig.dispose());
  rig.frame(1);
  rig.root.updateMatrixWorld(true);
  const ledge = rig.root.getObjectByName('Puffin ledges');
  assert.ok(ledge?.geometry);
  assert.equal(rig.root.getObjectsByProperty('name', 'Puffin ledges').length, 1);

  const doorHeight = boathouse.doorHeight;

  const { position, pigment } = ledge.geometry.attributes;
  const largeOutcrops = outcrops.filter(([, , r]) => r > 4.12);
  let maxGrass = 0;
  for (let i = 0; i < position.count; i++) {
    if (pigment.getW(i) !== 1) continue;
    const gx = position.getX(i), gz = position.getZ(i);
    const owner = largeOutcrops.reduce((best, item) => {
      const d = Math.hypot(gx - item[0], gz - item[1]);
      return d < best.d ? { d, item } : best;
    }, { d: Infinity, item: null }).item;
    maxGrass = Math.max(maxGrass, position.getY(i) - owner[5] * .88);
  }
  assert.ok(maxGrass > 1.2 && maxGrass < 1.41, 'unexpected grass height ' + maxGrass);

  const birds = measurePuffins(ledge.geometry);
  assert.equal(birds.length, 3);
  const templateAspect = 2.5504 / 2.232;
  const scales = birds.map(b => b.scale);

  for (const bird of birds) {
    assert.equal(bird.count, 674);
    assert.ok(Math.abs(bird.crown - bird.expectedCrown) < 1e-4);
    assert.ok(bird.standingHeight < doorHeight, `puffin height ${bird.standingHeight.toFixed(3)} exceeds boathouse door ${doorHeight.toFixed(3)}`);
    assert.ok(bird.standingHeight > maxGrass, `puffin height ${bird.standingHeight.toFixed(3)} buried under grass ${maxGrass.toFixed(3)}`);
    assert.ok(bird.footEmbed > .04 && bird.footEmbed < .12, 'bad foot embed ' + bird.footEmbed);
    assert.ok(bird.bellyMinY > bird.crown + .05, 'sunk belly ' + (bird.bellyMinY - bird.crown));
    assert.ok(Math.abs(bird.length / bird.standingHeight - templateAspect) < 2e-3);
    assert.ok(bird.headMinY > bird.crown + .5 * bird.standingHeight);
    const effectiveSize = bird.baseSize * bird.scale;
    const expectedHingeX = bird.px + effectiveSize * .21 * Math.sin(bird.yaw);
    const expectedHingeZ = bird.pz + effectiveSize * .21 * Math.cos(bird.yaw);
    assert.ok(Math.hypot(bird.hx - expectedHingeX, bird.hz - expectedHingeZ) < 1e-3, 'unaligned head hinge');
    const headDrift = Math.hypot(bird.headMeanX - bird.hx, bird.headMeanZ - bird.hz);
    assert.ok(headDrift / bird.standingHeight < .15, 'head drift ' + (headDrift / bird.standingHeight));
    for (const turn of [-.725, .725]) {
      const ca = Math.cos(turn), sa = Math.sin(turn);
      let maxOffset = 0;
      for (const p of bird.headVerts) {
        const dx = p.x - bird.hx, dz = p.z - bird.hz;
        const rx = bird.hx + ca * dx - sa * dz;
        const rz = bird.hz + sa * dx + ca * dz;
        maxOffset = Math.max(maxOffset, Math.hypot(rx - bird.px, rz - bird.pz));
      }
      assert.ok(maxOffset < bird.standingHeight * .75);
    }
  }

  for (const s of scales) assert.ok(Math.abs(s - scales[0]) < 1e-3);
  const shadowMatch = ledge.material.fragmentShader.match(/exp2\(-([\d.]+)\*dot\(toe,toe\)\)/);
  assert.ok(shadowMatch, 'missing puffin contact shadow');
  const shadowCoeff = Number(shadowMatch[1]);
  const expectedCoeff = 1.78 / (scales[0] * scales[0]);
  assert.ok(Math.abs(shadowCoeff - expectedCoeff) < .05, `shadow coeff ${shadowCoeff} disagrees with scaled ${expectedCoeff.toFixed(3)}`);
});
