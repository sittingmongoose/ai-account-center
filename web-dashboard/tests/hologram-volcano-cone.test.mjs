import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { fitScale } from '../hologram/projection.js';
import { volcanoCone } from '../hologram/worlds/volcano-cone.js';

const eye = new THREE.Vector3(0,22,75);
const light = { eye: { value: eye }, seconds: { value: 0 }, flare: { value: 0 },
  flash: { value: 0 }, reveal: { value: 1 } };
const maps = new Map(['basalt','basalt-relief'].map(name=>[name,new THREE.Texture()]));
function scene(){
  const root = new THREE.Group();
  volcanoCone({ root, textures: { acquire: name=>maps.get(name) } },light);
  return root;
}
const root = scene();
const mesh = root.children[0];
const { geometry, material } = mesh;
const { position, channel } = geometry.attributes;

test('one static terrain draw shares the stage clock and leaves picks untouched',()=>{
  assert.equal(root.children.length,1);
  assert.equal(mesh.userData.light,true);
  assert.ok(geometry.index.count/3<=60000);
  assert.equal(geometry.groups.length,0);
  for (const [key,value] of Object.entries(light)) assert.equal(material.uniforms[key],value);
  assert.equal(material.uniforms.basalt.value,maps.get('basalt'));
  assert.equal(material.uniforms.relief.value,maps.get('basalt-relief'));
  assert.deepEqual(new THREE.Raycaster(eye,new THREE.Vector3(8,0,-27).sub(eye).normalize()).intersectObject(root),[]);
  const other = scene().children[0].geometry;
  for (const [key,value] of Object.entries(geometry.attributes)) {
    assert.ok(value.array.every(Number.isFinite));
    assert.deepEqual(value.array,other.attributes[key].array);
  }
  assert.deepEqual(geometry.index.array,other.index.array);
});

test('the broken rim encloses a recessed vent and every terrain triangle faces up',()=>{
  let rim = 0, front = -Infinity, low = Infinity, high = -Infinity;
  const a = new THREE.Vector3(), b = a.clone(), c = a.clone();
  for (let i=0;i<position.count;i++){
    a.fromBufferAttribute(position,i);
    if (a.y>=0) front=Math.max(front,a.z);
    if (channel.getZ(i)===0){
      assert.ok(Math.abs(Math.hypot(a.x+20,a.z+88)-4.4)<.00001);
      low=Math.min(low,a.y);
      high=Math.max(high,a.y);
      rim++;
    }
    if (a.x===-20 && a.z===-88) assert.ok(a.y<39);
  }
  assert.ok(rim>180 && low>=41 && high<=43 && high-low>1.5);
  assert.ok(front>=-30 && front<=-23);
  for (let i=0;i<geometry.index.count;i+=3){
    a.fromBufferAttribute(position,geometry.index.getX(i));
    b.fromBufferAttribute(position,geometry.index.getX(i+1));
    c.fromBufferAttribute(position,geometry.index.getX(i+2));
    assert.ok(b.sub(a).cross(c.sub(a)).y>0,'folded terrain at triangle '+i/3);
  }
});

for (const [power,x,z] of [[1,8,-27],[.62,-40,-37]]) {
  test('the lava bed descends to a visible water contact at '+x+', '+z,()=>{
    const points = [];
    for (let i=0;i<channel.count;i++) {
      if (channel.getX(i)===0 && channel.getY(i)===Math.fround(power) && channel.getZ(i)>=0) {
        const p = new THREE.Vector3().fromBufferAttribute(position,i);
        points.push(p);
        if (p.y<=.00001) break;
      }
    }
    assert.ok(points.length>50);
    assert.ok(points[0].y>=41);
    for (let i=1;i<points.length;i++) assert.ok(points[i].y<points[i-1].y);
    const end = new THREE.Vector3(x,0,z);
    assert.ok(end.distanceTo(points.at(-1))<.00001);
    const hits = [];
    const ray = new THREE.Raycaster(eye,end.clone().sub(eye).normalize());
    THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
    assert.ok(hits.length>0);
    assert.ok(Math.abs(Math.min(...hits.map(hit=>hit.distance))-eye.distanceTo(end))<.001);
    if (power===1) {
      const coast = new THREE.Vector3(-20+7*28,26,-88+7*61);
      for (let i=1;i<points.length;i+=3) {
        hits.length=0;
        ray.set(coast,points[i].clone().sub(coast).normalize());
        ray.far=coast.distanceTo(points[i])-.02;
        THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
        assert.equal(hits.length,0,'the bank obscures the river at sample '+i);
      }
    }
  });
}

test('the optional rear coast keeps every distant peak behind the spinning crater',()=>{
  const root = new THREE.Group();
  const foothills = new THREE.Group();
  volcanoCone({root,foothills,textures:{acquire:name=>maps.get(name)}},light);
  assert.equal(root.children.length,1);
  assert.equal(foothills.children.length,1);
  const [cone] = root.children;
  const [range] = foothills.children;
  assert.equal(range.material,cone.material);
  assert.equal(range.userData.light,true);
  assert.equal(cone.geometry.index.count+range.geometry.index.count,geometry.index.count);
  for (const [key,attribute] of Object.entries(geometry.attributes)) {
    const foreground = cone.geometry.attributes[key].array;
    const background = range.geometry.attributes[key].array;
    assert.deepEqual(foreground,attribute.array.subarray(0,foreground.length));
    assert.deepEqual(background,attribute.array.subarray(foreground.length));
  }
  const rear = range.geometry.attributes;
  const front = cone.geometry.attributes.channel;
  for (let i=0;i<front.count;i++) assert.ok(front.getZ(i)<80);
  const point = new THREE.Vector3();
  const up = new THREE.Vector3(0,1,0);
  const center = new THREE.Vector3(-20,0,-88);
  for (let i=0;i<rear.position.count;i++) {
    assert.equal(rear.channel.getY(i),0);
    assert.ok(rear.channel.getZ(i)>=80);
    point.fromBufferAttribute(rear.position,i).sub(center).applyAxisAngle(up,-.43035);
    assert.ok(point.z<0);
  }
  const index = range.geometry.index;
  const below = new Set();
  const adjacent = Array.from({length:rear.position.count},()=>[]);
  for (let i=0;i<index.count;i+=3) {
    const a=index.getX(i), b=index.getX(i+1), c=index.getX(i+2);
    adjacent[a].push(b,c);
    adjacent[b].push(a,c);
    adjacent[c].push(a,b);
    if (rear.position.getY(a)<0) below.add(a);
  }
  for (const vertex of below) for (const neighbor of adjacent[vertex]) below.add(neighbor);
  assert.equal(below.size,rear.position.count);
});

test('rough sunlit spurs and sheltered ravines flank a broad main river bed',()=>{
  const rows = new Map();
  const { sunlight } = geometry.attributes;
  let shaded = 0, exposed = 0;
  for (let i=0;i<position.count;i++) {
    const s = channel.getZ(i);
    if (s<15 || s>50) continue;
    if (sunlight.getX(i)<.1 && channel.getW(i)<.5) shaded++;
    if (sunlight.getX(i)>.9 && channel.getW(i)>.9) exposed++;
    if (channel.getY(i)!==1) continue;
    if (!rows.has(s)) rows.set(s,[]);
    rows.get(s).push([channel.getX(i),position.getY(i)]);
  }
  assert.ok(shaded>500 && exposed>500);
  assert.ok(rows.size>35);
  let crags=0;
  for (const row of rows.values()) {
    const center = row.find(([d])=>d===0)[1];
    const bed = row.filter(([d])=>Math.abs(d)<=1.2);
    assert.ok(bed[0][0]<-.6 && bed.at(-1)[0]>.6);
    assert.ok(bed.every(([,y])=>Math.abs(y-center)<.1));
    if (row.some(([d,y])=>Math.abs(d)<5 && y>center+2.5)) crags++;
  }
  assert.ok(crags>rows.size*.6);
});

test('the rear massifs cast shadows across sun-facing rock and have exposed high ledges',()=>{
  const { sunlight, normal } = geometry.attributes;
  let cast = 0, ledges = 0;
  for (let i=0;i<position.count;i++) {
    if (channel.getZ(i)<80 || position.getY(i)<=5) continue;
    const incidence = normal.getX(i)+.43*normal.getY(i);
    if (sunlight.getX(i)<.1 && incidence>.4) cast++;
    if (sunlight.getX(i)>.9 && channel.getW(i)>.9) ledges++;
  }
  assert.ok(cast>50 && ledges>500);
});

test('both upper tributaries descend and remain visible from the flat and folded viewpoints',()=>{
  const streams = new Map([[.52,[]],[.46,[]]]);
  for (let i=0;i<channel.count;i++) {
    const s = channel.getZ(i);
    if (channel.getX(i)!==0 || s<0 || s>38) continue;
    for (const [power,points] of streams) {
      if (channel.getY(i)===Math.fround(power)) points.push(new THREE.Vector3().fromBufferAttribute(position,i));
    }
  }
  const flat = new THREE.Vector3(2/2.13,(11+72*Math.sin(.378))/1.24,(86+72*Math.cos(.378))/.413);
  const folded = new THREE.Vector3(2.2/.735,260/fitScale()/.874,(350/fitScale()+4.6)/.167);
  for (const origin of [flat,folded]) {
    origin.applyAxisAngle(new THREE.Vector3(0,1,0),.43035).sub(new THREE.Vector3(20,0,88));
    for (const [power,points] of streams) {
      assert.ok(points.length>40 && points[0].y>41);
      for (let i=1;i<points.length;i++) assert.ok(points[i].y<points[i-1].y);
      let visible = 0;
      for (let i=2;i<points.length;i+=3) {
        const dir = points[i].clone().sub(origin);
        const ray = new THREE.Raycaster(origin,dir.clone().normalize(),0,dir.length()-.02);
        const hits = [];
        THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
        if (!hits.length) visible++;
      }
      assert.ok(visible>=9,'visible samples for '+power+': '+visible);
    }
  }
});
