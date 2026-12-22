import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, LinearFilter, RedFormat } from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { wheat } from '../hologram/worlds/wheat.js';

function field(t,span) {
  const root = new Group(), cleanup = [];
  let tick;
  wheat({
    root, phase: {enabled:true},
    release(fn) { cleanup.push(fn); },
    tick(fn) { tick=fn; },
  },span);
  t.after(() => cleanup.forEach(fn => fn()));
  return { land:root.children[0], crop:root.children[1], grove:root.children[2], tick };
}

test('one baked field keeps the exact planting boundary as the number of accounts changes', t => {
  t.after(() => scenerySource(undefined));
  const spans = [0,5.2,10.4,15.6,20.8];
  const roots = span => field(t,span).crop.geometry.attributes.rootSeed.array;
  const { directory,bytes,result } = bakeScenery(() => spans.map(roots));
  assert.ok(directory.wheat);
  assert.notEqual(result[0].length,result[4].length);
  installScenery(directory,(start,size) => bytes.subarray(start,start+size));
  for (const [i,span] of spans.entries()) assert.deepEqual(roots(span),result[i]);
});

test('the planted slope fills the opening through the windbreak and thins past it on every page', t => {
  for (const [i,limit] of [6774,6723,6678,6633,6586].entries()) {
    const { land,crop,grove } = field(t,i*5.2);
    assert.ok(land.geometry.index.count/3<=3200);
    assert.ok(grove.geometry.index.count/3<=5852);
    assert.ok(crop.geometry.instanceCount*crop.geometry.index.count/3<=limit*4);
    const roots = crop.geometry.attributes.rootSeed;
    const bands = Array.from({ length:10 },() => ({ count:0, columns:new Set(), heights:[] }));
    for (let j=0; j<roots.count; j++) {
      const x=roots.getX(j), z=roots.getZ(j);
      if (Math.abs(x)>=24 || z<18 || z>=78) continue;
      const band = bands[Math.floor((z-18)/6)];
      band.count++;
      band.columns.add(Math.floor(x/4));
      band.heights.push(roots.getY(j));
    }
    for (const band of bands) assert.equal(band.columns.size,12);
    for (const band of bands.slice(2,8)) {
      assert.ok(band.count>200);
      assert.ok(Math.max(...band.heights)-Math.min(...band.heights)>2);
    }
    assert.ok(bands[7].count>bands[8].count && bands[8].count>bands[9].count);
  }
});

test('the wheat thins out toward its sides instead of ending in a straight line', t => {
  const roots = field(t,20.8).crop.geometry.attributes.rootSeed;
  for (const [back,front,past] of [[-7,16,30],[36,64,20]]) for (const side of [-1,1]) {
    const strips = Array(11).fill(0);
    for (let j=0; j<roots.count; j++) {
      const x=side*roots.getX(j)-past, z=roots.getZ(j);
      if (x>=0 && x<22 && z>=back && z<front) strips[Math.floor(x/2)]++;
    }
    const full = Math.max(...strips), drop = Math.max(...strips.slice(2).map((count,i) => strips[i]-count));
    assert.ok(full>1.5*(front-back) && strips.at(-1)<.2*full,'no edge of dense wheat to look at');
    assert.ok(drop<.7*full,'the wheat ends in a straight line '+(side<0 ? 'on the left ' : 'on the right ')+strips.join(' '));
  }
});

test('one stable shadow map grounds the nearest trunks and follows the sun across the grain', t => {
  const { land,crop,grove,tick } = field(t,20.8);
  const shade = land.material.uniforms.groveShade.value;
  assert.equal(shade.format,RedFormat);
  assert.equal(shade.magFilter,LinearFilter);
  assert.equal(shade.minFilter,LinearFilter);
  assert.equal(crop.material.uniforms.groveShade.value,shade);
  assert.equal(grove.material.uniforms.groveShade.value,shade);
  const { data,width,height } = shade.image;
  const { width:extent } = land.geometry.parameters;
  const at = (x,z) => data[Math.floor((x/extent+.5)*width)+width*Math.floor((z/extent+.5)*height)];
  const { root,shape } = grove.geometry.attributes;
  const near = new Map();
  for (let i=0; i<root.count; i++) {
    const x=root.getX(i), z=root.getZ(i);
    if (shape.getW(i)<0 && Math.abs(x)<22 && z>49 && z<64) near.set(x,z);
  }
  assert.ok(near.size>=4);
  for (const [x,z] of near) {
    assert.ok(at(x,z)>150);
    assert.ok(at(x+3,z+1.5)>90);
  }
  const [x,z] = [...near].find(([x]) => x>0);
  assert.ok(at(x+6,z+3)>at(x-6,z-3)+90);
  assert.equal(at(0,0),0);
  const safeCenter=38.5+.26*1.101;
  const pitch=extent/width;
  for(let j=0; j<height; j++){
    const z=(j+.5-height/2)*pitch;
    if(Math.abs(z)>=safeCenter+pitch) continue;
    for(let i=0; i<width; i++){
      const x=(i+.5-width/2)*pitch;
      if(Math.abs(x)<safeCenter+pitch) assert.equal(data[j*width+i],0);
    }
  }
  const version = shade.version;
  tick(2.7);
  assert.equal(shade.version,version);
  assert.deepEqual(field(t,0).land.material.uniforms.groveShade.value.image.data,data);
  let disposed=0;
  shade.addEventListener('dispose',() => disposed++);
  t.after(() => assert.equal(disposed,1));
});
