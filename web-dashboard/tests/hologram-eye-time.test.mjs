import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import '../../ios-app/Renderer/entry.js';

const config = {...defaults,mode:'duo',angle:126.05};
const seat = {...config,auto:true};
const tick = 1000/120;
const shown = frame => frame && frame.valid && !frame.held ? frame.time : -1;

function seatedRun({stopAt=Infinity,lostFrom=620,backAt=1500,until=1800}={}) {
  const filter=presentationEye();
  const rows=[];
  let arrived=null;
  for(let i=0;i*tick<=until;i++){
    const now=i*tick;
    if(i%2===0 && now<stopAt) {
      const back=now>=backAt;
      const face={valid:now<lostFrom||back,world:true,time:now-70,x:back?-45:26,y:back?19:54,z:back?-95:-127};
      filter.receive(face,now);
      arrived=face.valid ? face.time : null;
    }
    const frame=filter.sample(now+8,tick,seat);
    rows.push({now,arrived,eye:shown(frame),frame});
  }
  return {filter,rows};
}

test('eye time follows the sample the seated eye shows while the face is tracked, lost and confirmed back',()=>{
  const {rows}=seatedRun();
  const tracked=rows.filter(row=>row.now>=200 && row.now<600);
  assert.ok(tracked.length>40);
  for(const row of tracked) assert.equal(row.eye,row.arrived);
  const lost=rows.filter(row=>row.now>=640 && row.now<1500);
  for(const row of lost) {
    assert.equal(row.arrived,null);
    assert.equal(row.eye,-1);
  }
  const staged=rows.find(row=>row.now===1500);
  assert.equal(staged.arrived,1430);
  assert.equal(staged.eye,-1);
  assert.equal(staged.frame.valid,false);
  const confirmed=rows.filter(row=>row.now>=1520 && row.now<1700);
  assert.ok(confirmed.length>15);
  for(const row of confirmed) assert.equal(row.eye,row.arrived);
});

test('eye time drops a held or expired sample that the newest arrival would still count',()=>{
  const {rows}=seatedRun({stopAt:400,lostFrom:Infinity,until:900});
  const last=rows.filter(row=>row.now<400).at(-1).arrived;
  const steady=rows.filter(row=>row.now>=200 && row.now<400);
  for(const row of steady) assert.equal(row.eye,row.arrived);
  const held=rows.filter(row=>row.now>=560 && row.now<=900);
  assert.ok(held.length>30);
  for(const row of held) {
    assert.equal(row.arrived,last);
    assert.equal(row.eye,-1);
    assert.equal(row.frame.held || !row.frame.valid,true);
  }
});

test('a restored eye reports the same sample time as the eye it was captured from',()=>{
  const {filter}=seatedRun({until:560});
  const restored=presentationEye();
  restored.restore(JSON.parse(JSON.stringify(filter.capture())));
  for(let i=0;i<12;i++){
    const now=560+i*tick;
    if(i%2===0) {
      const face={valid:true,world:true,time:now-70,x:26,y:54,z:-127};
      filter.receive(face,now);
      restored.receive(face,now);
    }
    const a=filter.sample(now+8,tick,seat), b=restored.sample(now+8,tick,seat);
    assert.equal(shown(b),shown(a));
    assert.ok(shown(a)>0);
  }
});

test('the renderer world exposes the eye time of the frame it drew and clears it when no pose is shown',t=>{
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const lib=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
  const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
  const world=globalThis.__aacOpen(lib.layouts);
  try {
    assert.equal(world.frame(1252,1780,1878,2670,1,0,0,1,12,true,8,1000,true,1),null);
    assert.equal(world.eyeTime,-1);
    world.configure(JSON.stringify({size,config:{...seat,widthMm:110.93,heightMm:157.72,hinge:0.5}}));
    const chart=exhibit('skyline');
    world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true}));
    let sent=null;
    for(let frame=0;frame<60;frame++) {
      const now=2000+frame*tick;
      if(frame%2===0) {
        sent=now-70;
        world.pose(sent,26,54,-127,true,now);
      }
      world.frame(1252,1780,1878,2670,1,0,0,1,12+frame/120,true,tick,now+8,true,frame+1);
      if(frame>=6) assert.equal(world.eyeTime,sent);
    }
    world.frame(1252,1780,1878,2670,1,0,0,1,13,true,tick,2600,false,61);
    assert.equal(world.eyeTime,-1);
    world.pose(2540,0,0,0,false,2600);
    world.frame(1252,1780,1878,2670,1,0,0,1,13,true,tick,2610,true,62);
    assert.equal(world.eyeTime,-1);
  } finally { world.dispose(); }
});
