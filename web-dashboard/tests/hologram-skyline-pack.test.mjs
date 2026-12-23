import test from 'node:test';
import assert from 'node:assert/strict';
import {inflateRawSync} from 'node:zlib';
import {Group} from 'three';
import {installScenery} from '../../ios-app/Renderer/scenery.js';
import {bakeScenery} from '../../scripts/hologram/metal/scenery.mjs';
import {scenerySource} from '../hologram/worlds/scenery.js';
import {prepareSkyline,tower} from '../hologram/worlds/towers.js';
import {footings} from '../hologram/worlds/tower-footings.js';

function district(first,count,observation) {
  const kit={root:new Group(),phase:{time:{value:0}},animate:f=>f(1),pick(){}};
  const row=Array.from({length:count},(_,slot)=>tower(kit,{
    item:{id:String(slot+first),value:slot===1?null:first*9},index:slot+first,x:slot*18.7,z:0,
    height:33.55,width:slot===1?11.72:11.22,depth:9.94,
  }));
  if(observation) for(const site of row) {
    const position=site.children[0].geometry.attributes.position;
    const get=position.getY.bind(position);
    position.getY=i=>{observation.reads++;return get(i);};
  }
  const u=footings(kit,row);
  const result={contacts:u.footings.value.image.data,landings:u.landings.value.map(a=>a.toArray()),models:row.map(tower=>{
    const {geometry}=tower.children[0];
    const arrays=Object.fromEntries(Object.entries(geometry.attributes).map(([name,a])=>[name,a.array]));
    return {arrays,indices:geometry.index.array,box:geometry.boundingBox,reading:tower.userData};
  })};
  u.footings.value.dispose();
  for(const tower of row) {
    tower.children[0].geometry.dispose();
    tower.children[0].material.dispose();
  }
  return result;
}

function load({directory,bytes}) {
  installScenery(directory,(start,count,packed)=>{
    const slice=bytes.subarray(start,start+(packed||count));
    return new Uint8Array(packed?inflateRawSync(slice):slice);
  });
}

test('Skyline can load a prepared street without reading every wall to place its shadows',t=>{
  t.after(()=>scenerySource());
  const bundle=bakeScenery(()=>district(0,3),{packed:true});
  load(bundle);
  const watch={reads:0};
  const actual=district(0,3,watch);
  assert.deepEqual(actual,bundle.result);
  assert.equal(watch.reads,0);
});

test('All street pages and short final rows match the original towers with a complete or older pack',t=>{
  t.after(()=>scenerySource());
  const shapes=[[0,3],[3,3],[6,3],[9,3],[12,1],[15,2]];
  const direct=shapes.map(([start,count])=>district(start,count));
  const bundle=bakeScenery(prepareSkyline,{packed:true});
  assert.equal(Object.keys(bundle.directory).filter(k=>k.startsWith('skyline/')&&bundle.directory[k].attributes).length,8);
  assert.ok(bundle.bytes.length<1200*1024);
  load(bundle);
  const watch={reads:0};
  for(const [i,[start,count]] of shapes.entries()) assert.deepEqual(district(start,count,watch),direct[i]);
  assert.equal(watch.reads,0);
  load({directory:{},bytes:new Uint8Array()});
  for(const [i,[start,count]] of shapes.entries()) assert.deepEqual(district(start,count),direct[i]);
});
