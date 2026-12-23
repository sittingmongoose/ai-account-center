import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Triangle, Vector3, Vector4 } from 'three';
import { snowfall } from '../hologram/worlds/snowfall.js';
import { snowfield } from '../hologram/worlds/snow-valley.js';
import { boughMotion } from '../hologram/worlds/powder-wind.js';

const root = new Group();
let advance;
snowfall({root,phase:{time:{value:0}},tick:fn=>advance=fn,animate(){}});
const [field,trees,,weather,powder] = root.children[0].children;
const ground = snowfield({vertex(){},triangle(){}});
const grove = trees.geometry.attributes;
const drops = powder.geometry.attributes;
const flakes = weather.geometry.attributes;

test('Branch powder slides on real crest-to-tip edges and deposits on the rising terrain',()=>{
  assert.ok(powder.isPoints);
  assert.ok(drops.position.count>1500 && drops.position.count<=2200);
  const edges = new Map();
  const key = (attr,i)=>new Vector3().fromBufferAttribute(attr,i).toArray().join();
  const index = trees.geometry.index;
  for (let i=0;i<index.count;i++) {
    const a = index.getX(i), b = index.getX(i%3===2 ? i-2 : i+1);
    if (!grove.flex.getW(a)) continue;
    const u = key(grove.position,a), v = key(grove.position,b);
    edges.set(u+'/'+v,[a,b]);
    edges.set(v+'/'+u,[b,a]);
  }
  for (let i=0;i<drops.position.count;i++) {
    const [a,b] = edges.get(key(drops.position,i)+'/'+key(drops.tip,i));
    assert.equal(drops.layers.getX(i),grove.layerData.getX(a));
    assert.equal(drops.layers.getY(i),grove.layerData.getX(b));
    assert.equal(drops.tipFlex.getX(i),grove.flex.getY(b));
    assert.equal(drops.tipFlex.getY(i),grove.flex.getZ(b));
    assert.equal(drops.flex.getX(i),grove.flex.getX(b));
    assert.equal(drops.flex.getY(i),grove.flex.getY(a));
    assert.equal(drops.flex.getZ(i),grove.flex.getZ(a));
    assert.equal(drops.flex.getW(i),1);
    contact(drops.bed,i);
  }
  for (let i=0;i<flakes.motion.count;i++) {
    if (flakes.motion.getX(i)!==3) continue;
    contact(flakes.origin,i);
    contact(flakes.descent,i);
  }
});

function contact(attr,i) {
  const x = attr.getX(i), z = attr.getZ(i);
  assert.ok(Math.abs(attr.getY(i)-ground(x,z))<.00002);
  assert.ok(Math.abs(attr.getW(i)-ground(x,z,true))<.00002);
}

test('Falling flakes interpolate the bend of all three receiver vertices, including shedding tips',()=>{
  const receivers = new Map();
  const index = trees.geometry.index;
  for (let i=0;i<index.count;i+=3) {
    const ids = [index.getX(i),index.getX(i+1),index.getX(i+2)];
    const phase = grove.flex.getX(ids[0]);
    if (!receivers.has(phase)) receivers.set(phase,[]);
    receivers.get(phase).push(ids);
  }
  let loaded = 0;
  for (let i=85;i<560;i++) {
    const point = new Vector3().fromBufferAttribute(flakes.origin,i);
    const flex = new Vector4().fromBufferAttribute(flakes.flex,i);
    if (flex.w) loaded++;
    const matches = receivers.get(flex.x).some(ids=>{
      const tri = new Triangle(...ids.map(id=>new Vector3().fromBufferAttribute(grove.position,id)));
      const near = tri.closestPointToPoint(point,new Vector3());
      if (near.distanceTo(point)>.00001) return false;
      const weights = tri.getBarycoord(near,new Vector3()).toArray();
      const expected = new Vector4(0,0,0,0);
      ids.forEach((id,k)=>expected.addScaledVector(new Vector4().fromBufferAttribute(grove.flex,id),weights[k]));
      return expected.sub(flex).length()<.00005;
    });
    assert.ok(matches,'flake '+i);
  }
  assert.ok(loaded>20);
});

test('Fixed trunks, shared gust clock and immutable particle buffers survive pause and rewind',()=>{
  let roots = 0;
  for (let i=0;i<grove.position.count;i++) {
    if (grove.pigment.getX(i)<grove.pigment.getY(i)) continue;
    assert.equal(new Vector4().fromBufferAttribute(grove.flex,i).length(),0);
    roots++;
  }
  assert.ok(roots>500);
  for (const mesh of [trees,weather,powder]) {
    assert.ok(mesh.material.vertexShader.includes(boughMotion));
    assert.equal(mesh.material.uniforms.clock,field.material.uniforms.clock);
    assert.equal(mesh.material.uniforms.buildup,field.material.uniforms.buildup);
  }
  const snapshot = drops.position.array.slice();
  for (const t of [0,8.6,8.6,67,0]) {
    advance(t);
    assert.equal(powder.material.uniforms.clock.value,t);
    assert.deepEqual(drops.position.array,snapshot);
  }
});

test('Lee hollows collect more powder than windward slopes and steep rock',()=>{
  const {position,layerData} = field.geometry.attributes;
  const lee = [], exposed = [], steep = [];
  for (let i=0;i<position.count;i++) {
    const x = position.getX(i), z = position.getZ(i);
    if (Math.abs(x)>80 || z< -90 || z>45 || Math.abs(x)<42 && z>-24 && z<14) continue;
    const dx = ground(x+.5,z)-ground(x-.5,z), dz = ground(x,z+.5)-ground(x,z-.5);
    const slope = Math.hypot(dx,dz), depth = layerData.getX(i);
    if (slope>1.4) steep.push(depth);
    else if (slope<.55 && dx-.21*dz<-.14) lee.push(depth);
    else if (slope<.55 && dx-.21*dz>.14) exposed.push(depth);
  }
  const mean = a=>a.reduce((sum,v)=>sum+v,0)/a.length;
  assert.ok(Math.min(lee.length,exposed.length,steep.length)>100);
  assert.ok(mean(lee)>mean(exposed)*1.4);
  assert.ok(mean(exposed)>mean(steep)*1.6);
});
