import * as THREE from 'three';
import test from 'node:test';
import assert from 'node:assert/strict';
import { installFlightNormals,flock } from '../hologram/worlds/canyon-swifts.js';

function setup(prepare){
  installFlightNormals(undefined,undefined,prepare);
  const root=new THREE.Group();
  let run;
  flock(THREE,{root,tick(fn){run=fn;}});
  const body=root.children[0].geometry;
  assert.equal(root.children[1].geometry,body);
  return {run,...body.attributes};
}

test('one preparation per flock, position and normal updates, fallback and recovery',()=>{
  let prepared=0,applied=0;
  const control=setup(), first=setup((points,faces,stride,instances)=>{
    assert.ok(points.length>0 && faces.length>0);
    assert.equal(points.length/4*3*instances,control.position.array.length);
    assert.ok(faces.every(v=>v<control.position.array.length/3));
    assert.equal(stride,19);
    assert.equal(instances,7);
    prepared++;
    return (pose,p,n)=>{
      assert.equal(pose.length,stride*instances);
      applied++;
      if(applied%3===2){p.fill(123);return false;}
      p.set(control.position.array);
      n.set(control.normal.array);
      return true;
    };
  });
  for(const time of [0,7.083,7.4,8.1,22.5,67.3,110,4.3]){
    control.run(time);
    first.run(time);
    for(const k of ['position','normal']){
      assert.equal(control[k].version,first[k].version);
      assert.deepEqual(control[k].array,first[k].array);
    }
  }
  assert.equal(prepared,1);
  assert.equal(applied,8);
  const second=setup(()=>undefined);
  for(const time of [0,12,33]){
    control.run(time);
    second.run(time);
    assert.deepEqual(control.position.array,second.position.array);
    assert.deepEqual(control.normal.array,second.normal.array);
  }
  installFlightNormals();
});
