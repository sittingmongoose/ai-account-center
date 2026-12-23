import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaults } from '../hologram/eye.js';
import { finish } from '../hologram/worlds/district-architecture.js';
import { district } from '../hologram/worlds/district.js';
import { scenerySource } from '../hologram/worlds/scenery.js';

function neighborhood() {
  const root=new THREE.Group();
  root.position.z=26;
  let aim, parcels;
  scenerySource({collect(name,data) {
    if (name==='district/2') parcels=new Float64Array(data.buffer);
  }});
  try {
    district({root,phase:{time:{value:0}},prepareView:fn=>aim=fn,animate() {}});
  } finally {
    scenerySource(undefined);
  }
  const [walls]=root.children;
  return {aim,walls,parcels};
}

test('Staggered lots have separate footprints, pavement contact and solid upper surfaces',()=>{
  const {walls,parcels}=neighborhood();
  const {index,attributes:{position,finish:surface}}=walls.geometry;
  const bounds=[], widths=[], offsets=[];
  const triangle=new THREE.Triangle();
  const normal=new THREE.Vector3();
  for (let i=0;i<parcels.length;i+=9) {
    const [x,z,w,,start,,end]=parcels.subarray(i,i+7);
    widths.push(w);
    if (z< -26 && Math.abs(x)<60) offsets.push(Math.abs(x-6-12*Math.round((x-6)/12)));
    const box=new THREE.Box3();
    for (let j=start;j<end;j+=3) {
      const ids=[index.getX(j),index.getX(j+1),index.getX(j+2)];
      triangle.setFromAttributeAndIndices(position,...ids);
      assert.ok(triangle.getArea()>0);
      if (surface.getX(ids[0])===finish.roof) assert.ok(triangle.getNormal(normal).y>0);
      for (const p of [triangle.a,triangle.b,triangle.c]) box.expandByPoint(p);
    }
    assert.equal(box.min.y,0);
    assert.ok(bounds.every(other=>!other.intersectsBox(box)),`Overlap near ${x},${z}`);
    bounds.push(box);
  }
  assert.equal(bounds.length,184);
  assert.ok(Math.max(...widths)>1.8*Math.min(...widths));
  assert.ok(offsets.filter(x=>x>1.5).length>=15);
});

test('The folded eye sees a planted conservatory, hotel sign, stepped gilding and folded metal in the front blocks',()=>{
  const {aim,walls}=neighborhood();
  const eye=new THREE.Vector3(defaults.eyeX,defaults.eyeY,defaults.eyeZ-26);
  aim(eye);
  const mesh=new THREE.Mesh(walls.geometry,walls.material);
  const {index,attributes:{position,finish:surface},drawRange}=mesh.geometry;
  const features=new Map([
    [finish.atrium,-55],[finish.grove,-55],[finish.enamel,-42],[finish.gilt,41],[finish.zinc,55],
  ]);
  const triangle=new THREE.Triangle(), center=new THREE.Vector3();
  for (let i=0;i<drawRange.count && features.size;i+=3) {
    const a=index.getX(i), kind=surface.getX(a);
    if (!features.has(kind)) continue;
    triangle.setFromAttributeAndIndices(position,a,index.getX(i+1),index.getX(i+2));
    triangle.getMidpoint(center);
    if (Math.abs(center.x-features.get(kind))>6 || Math.abs(center.z)>7) continue;
    const ray=new THREE.Raycaster(eye,center.sub(eye).normalize());
    const [hit]=ray.intersectObject(mesh);
    if (hit?.faceIndex===i/3) features.delete(kind);
  }
  assert.deepEqual([...features.keys()],[]);
});

test('Brick arches span broad bays and greenhouse glass follows the barrel vault on both sides',()=>{
  const {walls}=neighborhood();
  const {index,attributes:{position,uv,finish:surface}}=walls.geometry;
  const slopes=new Set();
  let arches=0;
  const triangle=new THREE.Triangle(), normal=new THREE.Vector3();
  for (let i=0;i<index.count;i+=3) {
    const a=index.getX(i), b=index.getX(i+1), kind=surface.getX(a);
    if (kind!==finish.atrium && kind!==finish.office) continue;
    triangle.setFromAttributeAndIndices(position,a,b,index.getX(i+2));
    if (kind===finish.atrium) {
      triangle.getNormal(normal);
      if (normal.y>.1) slopes.add(Math.round(normal.z*10));
    } else if (surface.getY(a)===4 && uv.getY(b)===0) {
      const span=triangle.a.distanceTo(triangle.b)/uv.getX(b);
      assert.ok(span>1.65);
      arches+=uv.getX(b);
    }
  }
  assert.ok(arches>250);
  assert.ok(slopes.size>=4);
  for (const slope of slopes) assert.ok(slopes.has(-slope));
});
