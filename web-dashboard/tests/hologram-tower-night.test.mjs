import assert from 'node:assert/strict';
import test from 'node:test';
import {Group,Raycaster,Vector3} from 'three';
import {tower} from '../hologram/worlds/towers.js';
import {part} from '../hologram/worlds/tower-structure.js';

test('Folded view exposes the glass on both sides of the lift',()=>{
  const [mesh]=tower({root:new Group(),phase:{time:{value:0}},pick(){},animate(){}},
    {item:{value:78},index:1,x:0,z:0,width:11.72,depth:9.94,height:33.55}).children;
  const eye=new Vector3(0,260,329.35);
  for(const x of [-.3,.3]) {
    let glass=0, samples=0;
    for(let y=4;y<25;y+=.25) {
      const ray=new Raycaster(eye,new Vector3(x,y,4).sub(eye).normalize());
      const [hit]=ray.intersectObject(mesh);
      if(mesh.geometry.attributes.part.getX(hit.face.a)===part.glass) glass++;
      samples++;
    }
    assert.ok(glass/samples>2/3);
  }
});
