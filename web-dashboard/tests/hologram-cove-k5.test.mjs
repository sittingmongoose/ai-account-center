import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { lagoonWater } from '../hologram/worlds/cove-water.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { withK5Settings } from '../hologram/k5.js';

function pool(switches) {
  return withK5Settings(switches, () => {
    const root = new THREE.Group();
    lagoonWater({root, textures: {acquire: name => name}}, {});
    return {bed: root.getObjectByName('Cove shallows'), water: root.getObjectByName('Cove surface')};
  });
}

const source = mesh => mesh.material.vertexShader + '\n' + mesh.material.fragmentShader;
const offSwitches = {COVEBED: false, COVESEA: false};

function once(text, from, to) {
  assert.equal(text.split(from).length, 2, 'expected one ' + from);
  return text.replace(from, () => to);
}

test('K5 cove switches pick each lagoon program when the material is built, default off', () => {
  const off = pool(offSwitches);
  const on = pool({COVEBED: true, COVESEA: true});
  for (const mesh of [off.bed,off.water]) assert.doesNotMatch(source(mesh), /opaqueBed|subgroupAny|aacPaneSize/);
  const plain = Object.keys(off.bed.material.uniforms);
  assert.deepEqual(Object.keys(off.water.material.uniforms), plain);
  for (const [switches, bed, sea] of [
    [undefined,false,false], [{},false,false],
    [{COVEBED: true},true,false],
    [{COVESEA: true},false,true],
    [{COVEBED: true, COVESEA: false},true,false],
    [{COVEBED: false, COVESEA: true},false,true],
  ]) {
    const result = pool(switches);
    assert.equal(source(result.bed), source((bed ? on : off).bed));
    assert.equal(source(result.water), source((sea ? on : off).water));
    assert.deepEqual(Object.keys(result.bed.material.uniforms), bed ? [...plain,'aacPaneSize'] : plain);
    assert.deepEqual(Object.keys(result.water.material.uniforms), plain);
    assert.equal(result.bed.geometry.hasAttribute('foldedBounds'), bed);
  }
  assert.notEqual(source(on.bed), source(off.bed));
  assert.notEqual(source(on.water), source(off.water));
});

test('K5 cove on programs differ from the off programs only by the piece edits', () => {
  const off = pool(offSwitches);
  const on = pool({COVEBED: true, COVESEA: true});
  const {vertexShader: bed, fragmentShader: sand} = on.bed.material;
  const reference = off.bed.material.vertexShader;
  const helpers = bed.slice(bed.indexOf('uniform vec2 aacPaneSize;'), bed.indexOf('vec3 shoal()'));
  assert.match(helpers, /^uniform vec2 aacPaneSize;\nattribute vec4 foldedBounds;/);
  assert.match(helpers,/shift<h && max\(crossing,foldedBounds.w\)\+shift\*s\/\(h-shift\)<=-61\.03125/);
  const originalBurial = reference.slice(reference.indexOf('  float span='), reference.indexOf('  vec2 p=localPlace.xz;'));
  assert.match(originalBurial,/buriedFloor=float\(horizon>\.3/);
  const vertex = once(once(bed, helpers, ''), '  buriedFloor=opaqueBed(eye);\n', originalBurial);
  assert.equal(vertex, reference);
  assert.equal(sand, off.bed.material.fragmentShader);
  assert.equal(on.water.material.vertexShader, off.water.material.vertexShader);
  const guard = '#ifdef AAC_METAL\n  if(subgroupAny(horizonLine>0. || openSky>.5))\n#endif\n';
  assert.equal(once(on.water.material.fragmentShader, guard, ''), off.water.material.fragmentShader);
});

test('Cove seabed bounds cover every corner for every provoking vertex', () => {
  let packed, bed;
  scenerySource({collect(key,value) { if(key==='lagoon') packed=value; }});
  try {
    ({bed} = pool({COVEBED: true, COVESEA: false}));
  } finally {
    scenerySource(undefined);
  }
  assert.equal(packed.hasAttribute('foldedBounds'),false);
  assert.equal(bed.geometry.attributes.position,packed.attributes.position);
  assert.equal(bed.geometry.attributes.foldedPlace,packed.attributes.foldedPlace);
  assert.equal(bed.geometry.index,packed.index);
  const {index, attributes: {foldedBounds, foldedPlace}} = bed.geometry;
  assert.equal(foldedBounds.count, foldedPlace.count);
  assert.ok(foldedBounds.array.every(Number.isFinite));
  const point = new THREE.Vector3();
  let active = 0, near = 0;
  for (let i=0; i<index.count; i+=3) {
    const triangle=[index.getX(i),index.getX(i+1),index.getX(i+2)];
    for(const vertex of triangle) {
      const [left,back,right,front]=[
        foldedBounds.getX(vertex),foldedBounds.getY(vertex),foldedBounds.getZ(vertex),foldedBounds.getW(vertex),
      ];
      for(const corner of triangle) {
        point.fromBufferAttribute(foldedPlace,corner);
        assert.ok(point.x>=left && point.x<=right && point.z>=back && point.z<=front, 'unbounded corner '+corner);
        if(front < -78) {
          assert.equal(point.y,Math.fround(-2.12));
          active++;
        } else {
          near++;
        }
      }
    }
  }
  assert.ok(active > 0 && near > active);
});

test('Cove seabed web viewport follows the draw that uses it', () => {
  const {bed, water} = pool({COVEBED: true, COVESEA: false});
  for (const height of [1108,1475,2622]) {
    bed.material.uniformsNeedUpdate=false;
    bed.onBeforeRender({getCurrentViewport: out => out.set(0,117,1878,height)});
    assert.deepEqual(bed.material.uniforms.aacPaneSize.value.toArray(),[1878,height]);
    assert.equal(bed.material.uniformsNeedUpdate,true);
    assert.equal(water.material.uniforms.aacPaneSize,undefined);
  }
});
