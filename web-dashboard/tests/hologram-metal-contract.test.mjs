import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { markChanged } from '../hologram/worlds/changed-range.js';
import { assets } from '../../ios-app/Renderer/assets.js';
import '../../ios-app/Renderer/entry.js';

const {layouts} = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:104,bottom:748};
const scenes=['skyline','heat','columns','stack','deck','ribbon','ring','beams'];
const modes=[
  {name:'tabletop moving closeup',tabletop:true,tracking:true,effects:true},
  {name:'flat moving closeup',tabletop:false,tracking:true,effects:true},
  {name:'tabletop reduced motion',tabletop:true,tracking:false,effects:false},
];

function flightCopies() {
  const sent=new Map();
  const tally={whole:0,partial:0,undeclared:0};
  function bind(kind,id,metadata,bytes) {
    if(kind===0) { sent.delete(id); return; }
    if(kind!==1) return;
    const view=new Uint8Array(bytes.buffer,bytes.byteOffset,bytes.byteLength);
    const prior=sent.get(id);
    const extent=Number(metadata)||0;
    if(prior?.length===view.length && extent!==0 && Math.abs(extent)<view.length) {
      tally.partial++;
      const [low,high]=extent>0 ? [0,extent] : [view.length+extent,view.length];
      if(view.some((byte,i)=>(i<low||i>=high) && byte!==prior[i])) tally.undeclared++;
    } else tally.whole++;
    sent.set(id,view.slice());
  }
  return {bind,tally};
}

function uploader(t,bind) {
  const storage=assets(layouts,bind);
  t.after(()=>storage.dispose());
  return attribute=>{
    storage.next();
    storage.attribute(attribute);
  };
}

const hooks=(...places)=>[...new Set(places.flatMap(place=>{
  const at=new URL('../../'+place,import.meta.url);
  const files=place.endsWith('/') ? readdirSync(at,{recursive:true}).filter(name=>/\.(js|swift)$/.test(name)).map(name=>new URL(name.replaceAll('\\','/'),at)) : [at];
  return files.flatMap(file=>readFileSync(file,'utf8').match(/__aac\w+/g) ?? []);
}))].sort();

test('the scene scripts and the app that runs them know the same hooks, so neither keeps a path that nobody takes',()=>{
  const app=hooks('ios-app/AAC/','scripts/hologram/metal/pack.mjs');
  assert.ok(app.includes('__aacKernelStep'));
  assert.deepEqual(hooks('ios-app/Renderer/','web-dashboard/hologram/'),app);
});

test('an upload consumes the declared range so a later undeclared change sends every byte',t=>{
  const copies=flightCopies();
  const upload=uploader(t,copies.bind);
  const pendingAfterUpload=[];
  const updated=new THREE.BufferAttribute(new Float32Array(16).fill(1),4);
  upload(updated);
  updated.array[0]=2;
  markChanged(updated,0,4);
  upload(updated);
  pendingAfterUpload.push(updated.updateRanges.length);
  updated.array[15]=9;
  updated.needsUpdate=true;
  upload(updated);
  const fresh=new THREE.BufferAttribute(new Float32Array(16).fill(1),4);
  markChanged(fresh,0,4);
  upload(fresh);
  pendingAfterUpload.push(fresh.updateRanges.length);
  fresh.array[15]=7;
  fresh.needsUpdate=true;
  upload(fresh);
  assert.deepEqual(copies.tally,{whole:4,partial:1,undeclared:0});
  assert.deepEqual(pendingAfterUpload,[0,0]);
});

test('the flight copy check reports bytes changed outside the declared range',t=>{
  const copies=flightCopies();
  const upload=uploader(t,copies.bind);
  const attribute=new THREE.BufferAttribute(new Float32Array(16).fill(1),4);
  upload(attribute);
  attribute.array[0]=3;
  markChanged(attribute,0,4);
  upload(attribute);
  assert.deepEqual(copies.tally,{whole:1,partial:1,undeclared:0});
  attribute.array[0]=4;
  attribute.array[15]=5;
  markChanged(attribute,0,4);
  upload(attribute);
  assert.deepEqual(copies.tally,{whole:1,partial:2,undeclared:1});
});

test('every scene declares each partial upload exactly across tabletop, flat, tracking, closeup, spread, entrance, selection and reduced motion',t=>{
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const partial={};
  for(const scene of scenes) {
    partial[scene]=0;
    for(const mode of modes) {
      const copies=flightCopies();
      globalThis.__aacBind=copies.bind;
      const world=globalThis.__aacOpen(layouts);
      world.configure(JSON.stringify({size,config:{...defaults,mode:'duo',widthMm:110.93,heightMm:157.72,angle:134.06,
        hinge:0.5,tabletop:mode.tabletop,halfBendMm:3.1,auto:true}}));
      const chart=exhibit(scene);
      world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true}));
      for(let frame=0;frame<180;frame++) {
        const now=2000+frame*1000/120;
        if(frame===60) world.control(JSON.stringify({inspect:true}));
        if(frame===95) world.control(JSON.stringify({inspect:false,angle:0.55,lift:0.25}));
        if(frame===120) world.control(JSON.stringify({spread:0.6}));
        if(frame===145) world.control(JSON.stringify({}));
        if(frame===150) world.set(JSON.stringify({selected:chart.items[Math.min(1,chart.items.length-1)].id,reason:'selection',direction:1}));
        if(mode.tracking) {
          const turn=frame*0.17;
          world.pose(now-16,95*Math.sin(turn),55*Math.cos(turn*0.7)-30,80*Math.sin(turn*0.5)-60,true,now);
        }
        world.frame(1252,1780,1878,2670,0.76,0,0,frame<40 ? frame/39 : 1,12+frame/120,mode.effects,
          mode.effects ? 1000/120 : 500,now,mode.tracking,frame+1);
      }
      world.dispose();
      assert.equal(copies.tally.undeclared,0,scene+' '+mode.name);
      partial[scene]+=copies.tally.partial;
    }
  }
  assert.ok(partial.skyline>0 && partial.beams>0,JSON.stringify(partial));
});
