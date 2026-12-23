import test from 'node:test';
import assert from 'node:assert/strict';
import { BoxGeometry, Group, Mesh, MeshBasicMaterial } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { rooftops } from '../hologram/worlds/rooftops.js';

const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin',seat:{x:0,y:0,z:550}};
const size=192;

function village() {
  const root=new Group();
  for (const [x,z,width,height,depth,turn] of [[0,0,9,14,6,.4],[-95.5,20,3,8,3,0],[60,95,2,21,4,1.1],[-94,-94,5,30,5,0],[33,-61,.4,40,.4,0],[33.6,-58,.4,38,.4,.7]]) {
    const house=new Mesh(new BoxGeometry(width,height,depth),new MeshBasicMaterial());
    house.position.set(x,height/2,z);
    house.rotation.y=turn;
    root.add(house);
  }
  return {root,fullGrown:look=>look()};
}

test('A craft of any width reads the highest roof under all of it, also at the edge of the land',()=>{
  const read=rooftops(village()),ground=read.within(0);
  assert.ok(ground.some(height=>height>=40) && ground.filter(height=>height>0).length>60);
  for (const reach of [1,2,7,13,4,20,5]) {
    const wide=read.within(reach);
    for (let j=0;j<size;j++) for (let i=0;i<size;i++) {
      let top=-Infinity;
      for (let v=Math.max(0,j-reach);v<=Math.min(size-1,j+reach);v++) for (let u=Math.max(0,i-reach);u<=Math.min(size-1,i+reach);u++) if (ground[v*size+u]>top) top=ground[v*size+u];
      if (wide[j*size+i]!==top) assert.fail(`${reach} cells around ${i}/${j} read ${wide[j*size+i]}, not ${top}`);
    }
  }
});

for (const [kind,away] of [['skyline',26],['stack',0],['beams',0],['heat',0]]) test(`${kind} knows its roofs with its first picture, before any visitor comes`,t=>{
  const {stage,rig}=foldedWorld(t,exhibit(kind));
  stage.frame(laptop,laptop.seat,.02,away,false,0,{});
  assert.ok(rig().phase.rooftops,'The first visitor would hold the picture up while the roofs are read');
});
