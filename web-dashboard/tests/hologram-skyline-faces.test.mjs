import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { district } from '../hologram/worlds/district.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { reflections } from '../hologram/worlds/mirror.js';

function skylineDistrict() {
  const root=new THREE.Group(), phase={time:{value:0},floorExtent:70,config:{tabletop:true},closeup:0};
  root.position.z=26;
  let aim;
  const cache=new Map();
  try {
    scenerySource({collect:(key,value)=>cache.set(key,value)});
    district({root,phase,prepareView:fn=>aim=fn,animate:fn=>fn(1)});
  } finally {
    scenerySource();
  }
  const lot=new Float64Array(cache.get('district/2').buffer);
  const original=cache.get('district/0');
  const triangles=[];
  for(let i=0;i<lot.length;i+=9) {
    for(let j=lot[i+4];j<lot[i+5];j+=3) triangles.push(original.index.array.subarray(j,j+3));
  }
  const [walls]=root.children;
  const camera=new THREE.PerspectiveCamera();
  function submit(mirror) {
    camera.layers.set(mirror?reflections:0);
    walls.onBeforeRender(null,null,camera);
    const {start,count}=walls.geometry.drawRange;
    return walls.geometry.index.array.subarray(start,start+count);
  }
  return {root,phase,aim,submit,walls,triangles};
}

test('Skyline omits only back faces from the wet reflection and the two folded views throughout a full turn',()=>{
  const {root,aim,submit,walls,triangles}=skylineDistrict();
  const {position,lotSite}=walls.geometry.attributes;
  const points=Array.from({length:position.count},()=>new THREE.Vector3());
  const keys=new Uint8Array(position.count);
  const a=new THREE.Vector3(),b=new THREE.Vector3(),v=new THREE.Vector3();
  let submitted=0,total=0;
  for(let step=0;step<16;step++) {
    root.rotation.y=step*Math.PI/8;
    const dx=Math.sin(root.rotation.y), dz=-Math.cos(root.rotation.y);
    for(const [i,p] of points.entries()) {
      p.fromBufferAttribute(position,i);
      const factor=1/(1+.0134*Math.max(0,lotSite.getX(i)*dx+lotSite.getY(i)*dz-47));
      p.x=47*dx+(p.x-47*dx)*factor;
      p.z=47*dz+(p.z-47*dz)*factor;
      p.y*=factor;
    }
    for(const [x,y,z] of [[0,314,223],[-90,190,462],[110,402,157]]) {
      const eye=root.worldToLocal(new THREE.Vector3(x,y,z));
      aim(eye);
      const version=walls.geometry.index.version;
      for(const offset of [0,2.9]) {
        const current=eye.clone();
        current.x+=offset;
        aim(current);
        assert.equal(walls.geometry.index.version,version);
        for(const mirror of [false,true]) {
          const stream=submit(mirror);
          keys.fill(0);
          for(let i=0;i<stream.length;i+=3) keys[stream[i+2]]=1;
          if(mirror) current.y*=-1;
          for(const [i,j,k] of triangles) {
            if(keys[k]) continue;
            const origin=points[i];
            const side=a.subVectors(points[j],origin).cross(b.subVectors(points[k],origin)).dot(v.subVectors(current,origin));
            if(side>1e-6) assert.fail(JSON.stringify({step,x,y,z,offset,mirror,i,j,k,origin,side}));
          }
          submitted+=stream.length/3;
          total+=triangles.length;
        }
      }
    }
  }
  assert.ok(submitted<.79*total);
});

test('A street inspection restores hidden building details, then returns to the same two draw ranges',()=>{
  const {root,phase,aim,submit}=skylineDistrict();
  const eye=root.worldToLocal(new THREE.Vector3(0,314,223));
  const frame=closeup=>{
    phase.closeup=closeup;
    aim(eye);
    return [submit(false).slice(),submit(true).slice()];
  };
  const original=frame(0);
  const [detail,reflected]=frame(1);
  assert.deepEqual(detail,reflected);
  assert.notEqual(original[0].length,detail.length);
  assert.deepEqual(frame(0),original);
});
