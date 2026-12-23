import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { headland } from '../hologram/worlds/headland.js';

const root=new THREE.Group();
const maps=new Map([['strata',new THREE.Texture()],['strata-relief',new THREE.Texture()]]);
headland({root,phase:{time:{value:0}},release(){},textures:{acquire:name=>maps.get(name)}},{daylight:{value:0}});
const island=root.getObjectByName('Weathered headland');
const grass=root.getObjectByName('Sea grass');
const trail=root.getObjectByName('Keeper trail');

function cast(mesh,origin,direction=[0,-1,0]) {
  const ray=new THREE.Raycaster(new THREE.Vector3(...origin),new THREE.Vector3(...direction));
  const hits=[];
  THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
  return hits.sort((a,b)=>a.distance-b.distance);
}

function height(mesh,x,z) {
  return cast(mesh,[x,20,z])[0]?.point.y ?? -Infinity;
}

test('the planted ridge and leaning stack rise above broken shoreline rubble within the original cape',()=>{
  const box=new THREE.Box3().setFromObject(root);
  assert.ok(box.min.x>=-30.828 && box.max.x<=13.059);
  assert.ok(box.min.z>=-21.952 && box.max.z<=2.654);
  assert.ok(box.min.y>=-1.412 && box.max.y<=14.431);
  const tooth=cast(island,[-29.83,20,-2.11]);
  assert.ok(tooth[0].point.y>6 && tooth[1].point.y>4 && tooth[0].point.y-tooth[1].point.y>1);
  for (const [x,z,min] of [[-28.14,-4.84,8],[-26.83,-5.22,10],[-23.83,-5.65,11],[-22.41,-7.34,12]]) {
    const y=height(island,x,z);
    assert.ok(y>min && height(grass,x,z)>y+.1);
  }
  for (const [x,z] of [[-29.24,-1.07],[-17.4,1.55],[-12.4,1.71],[-7.25,1.6],[-2.15,1.45],[6.45,-1.94],[9.16,-2.52]]) {
    const y=height(island,x,z);
    assert.ok(y>.75 && y<2.5);
  }
  const {granite,graniteRelief}=island.material.uniforms;
  assert.equal(granite.value,maps.get('strata'));
  assert.equal(graniteRelief.value,maps.get('strata-relief'));
});

test('the lookout meets the tower walk, rests on rock and has three rails on both edges',()=>{
  const finish=trail.geometry.attributes.finish;
  const deck=(x,z)=>cast(trail,[x,20,z]).find(hit=>finish.getX(hit.face.a)===3)?.point.y;
  for (const side of [-1,1]) {
    const x=-5+4.35*(1.125*Math.sin(1.43)+side*.192*Math.sin(1.315));
    const z=-9+4.35*(1.125*Math.cos(1.43)+side*.192*Math.cos(1.315));
    assert.ok(Math.abs(deck(x,z)-(7+.047*4.35/1.36))<.02);
  }
  for (const [x,z] of [[2.13,-7.06],[3.76,-6.69],[5.42,-6.73],[5.38,-8.54],[3.74,-8.61],[2.14,-8.99]]) {
    assert.ok(height(island,x,z)>3.78 && deck(x,z)>7.1);
  }
  for (const x of [1.38,2.98,4.51]) {
    assert.ok(Math.abs(height(trail,x,-7.8)-7.15)<.01);
    for (const y of [7.512,7.829,8.216]) {
      const rail=cast(trail,[x,y,-2],[0,0,-1]).filter(hit=>finish.getX(hit.face.a)===5);
      assert.ok(rail.length>=4 && rail[0].point.z-rail.at(-1).point.z>1.65);
    }
  }
});

test('the lookout lamp has glass above the handrail and a matching night halo',()=>{
  const lamp=trail.material.uniforms.lookout.value;
  assert.ok(lamp.x>1 && lamp.x<4 && lamp.y>9 && lamp.z< -6);
  const hits=cast(trail,[lamp.x,lamp.y,0],[0,0,-1]);
  const glass=hits.filter(hit=>trail.geometry.attributes.finish.getX(hit.face.a)===6);
  assert.ok(glass[0].point.z>lamp.z && glass.at(-1).point.z<lamp.z);
  const halos=root.getObjectByName('Lantern halos').geometry.attributes.position;
  const center=new THREE.Vector3();
  for (let i=halos.count-4;i<halos.count;i++) center.add(new THREE.Vector3().fromBufferAttribute(halos,i));
  assert.ok(center.multiplyScalar(.25).distanceTo(lamp)<.00001);
});
