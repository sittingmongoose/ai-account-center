import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { vertexProgram } from './fixtures/hologram-vertex.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults, windowOpening } from '../hologram/projection.js';
import { layers } from '../hologram/worlds/crossing.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { hold, spans } from '../../ios-app/Renderer/front-edge.js';

const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin'};
const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin'};
const size={width:1280,height:832,bufferWidth:2560,bufferHeight:1664};
const seat={x:0,y:0,z:550},half=[laptop.widthMm/2,laptop.heightMm/2];
const flakes={columns:150,ribbon:250,ring:45,deck:99,stack:87},kinds=Object.keys(flakes),clear=['skyline','beams','heat'];
const full=150;
const mostBorderCovered=.1;
const nearest={closest:140,farthest:250};

function setting(t,kind) {
  const {scene,stage,passes,rig}=foldedWorld(t,exhibit(kind)),glass=tabletop();
  t.after(()=>{ for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays,...glass.foreground]) { geometry.dispose(); material.dispose(); } });
  const show=(config,eye,{spread=0,effects=true,clock=10}={})=>{
    assert.ok(stage.frame({...config,seat:config===phone ? eye : seat},eye,1,clock,effects,500,{spread}));
    glass.update(scene,passes(),config,size,rig(),stage.inspected,spread);
    return passes()[0];
  };
  return {glass,rig,show};
}

function flight({glass:{foreground:[,air]}}) {
  const {seed,place}=air.geometry.attributes,uniforms=air.material.uniforms,program=vertexProgram(air.material.vertexShader);
  const row=(attribute,i)=>[0,1,2,3].map(k=>attribute.getComponent(i,k));
  const motes=Array.from({length:air.geometry.instanceCount},(_,i)=>({position:[0,0,0],normal:[0,0,1],uv:[0,0],seed:row(seed,i),place:row(place,i)}));
  return (head,time,sill=-1e4)=>{
    const {value}=uniforms.species;
    program.share({species:Array.from({length:value.length/4},(_,i)=>[...value.slice(4*i,4*i+4)]),habit:uniforms.habit.value.toArray(),
      frame:uniforms.frame.value.toArray(),eye:head,time:[time],sill:[sill],opening:uniforms.opening.value.toArray()});
    return motes.map(mote=>{
      const {spot,tint,make,pose,gl_Position:[x,y,z]}=program.vertex(mote);
      const hidden=x===2 && y===2 || tint[3]<.02;
      return {x:spot[0],y:spot[1],lead:z,hidden,form:make[1],reach:make[2]*head[2]/(head[2]-z),slim:pose[2],
        onScreen:!hidden && Math.abs(spot[0])<half[0] && Math.abs(spot[1])<half[1]};
    });
  };
}

const heads=[[0,0,550],[42,0,550],[-42,0,550],[0,42,550],[0,-42,550],[0,0,400]];

for (const kind of kinds) test('In '+kind+' the near things pass in front of the cut front edge and keep their place in the picture',t=>{
  const world=setting(t,kind);
  world.show(laptop,seat);
  const {uniforms}=world.glass.foreground[1].material,edge=world.glass.overlays.find(({name})=>name==='Glass shoreline').material.uniforms;
  const front=[...edge.crest.value].slice(3*(spans.side+spans.corner),3*(spans.side+spans.corner+spans.front+1)),lead=front.filter((_,i)=>i%3===2);
  const middle=lead.reduce((sum,v)=>sum+v,0)/lead.length,at=flight(world);
  assert.ok(uniforms.sill.value<-82 && uniforms.sill.value>-94.5,`${uniforms.sill.value} mm`);
  let passed=0,kept=0,blocked=0;
  for (const head of heads) {
    world.show(laptop,{x:head[0],y:head[1],z:head[2]});
    const sill=uniforms.sill.value;
    for (const time of [7.3,31,64,200,1234.5]) {
      const free=at(head,time),drawn=at(head,time,sill);
      drawn.forEach((mote,i)=>{
        assert.ok(Math.abs(mote.x-free[i].x)<1e-6 && Math.abs(mote.y-free[i].y)<1e-6);
        if (mote.hidden || Math.abs(mote.y-sill)<8) return;
        const face=head[2]-(head[2]-middle)*(1-hold);
        if (mote.y>sill) { kept++; assert.equal(mote.lead,free[i].lead); }
        else if (free[i].lead>middle+3) { passed++; if (free[i].lead<face) blocked++; assert.ok(mote.lead>face,`${mote.lead} behind ${face}`); }
        else if (free[i].lead<middle-6) assert.ok(mote.lead<face);
      });
    }
  }
  assert.ok((kind==='ribbon' ? !passed : passed>=1 && blocked>passed/2) && kept>500*flakes[kind]/full,`${passed} passed, ${blocked} blocked without it, ${kept} kept`);
});


for (const kind of kinds) test('In '+kind+' things float between the glass and the viewer, over all four sides of the frame and at every height',t=>{
  const world=setting(t,kind);
  world.show(laptop,seat);
  const [mirror,air]=world.glass.foreground,at=flight(world);
  assert.ok(air.visible && mirror.visible);
  assert.ok(air.renderOrder<layers.glass && air.material.depthTest && !air.material.depthWrite);
  assert.ok(mirror.renderOrder>layers.shoreline && mirror.renderOrder<layers.crossing);
  const {halfWidth,halfHeight}=windowOpening(laptop),border=4*(half[0]*half[1]-halfWidth*halfHeight);
  const totals={left:0,right:0,top:0,bottom:0};
  for (const head of heads) for (const time of [0,7.3,31,64,200,1234.5]) {
    const seen=at(head,time).filter(({onScreen})=>onScreen);
    const far=seen.filter(({lead})=>lead>nearest.closest-8),share=flakes[kind]/full;
    assert.ok(seen.length>=60*share && (kind==='ribbon' ? !far.length : far.length>=6*share),`${seen.length} motes, ${far.length} near`);
    assert.ok(seen.every(({lead})=>lead>0 && lead<nearest.farthest));
    const above=seen.filter(({y})=>y>0).length/seen.length,chance=.2*Math.max(1,Math.sqrt(60/seen.length));
    assert.ok(Math.abs(above-.5)<chance,`${above} of ${seen.length} above the middle`);
    const over=seen.filter(({x,y})=>Math.abs(x)>halfWidth || Math.abs(y)>halfHeight);
    totals.left+=over.filter(({x})=>x<-halfWidth).length;
    totals.right+=over.filter(({x})=>x>halfWidth).length;
    totals.top+=over.filter(({y})=>y>halfHeight).length;
    totals.bottom+=over.filter(({y})=>y<-halfHeight).length;
    const cover=over.reduce((sum,{reach,slim})=>sum+Math.PI*reach*reach*slim,0)/border;
    assert.ok(cover<mostBorderCovered,`${cover} of the border`);
  }
  for (const [side,count] of Object.entries(totals)) assert.ok(count>=2*heads.length*6*flakes[kind]/full,side+' '+count);
});

test('Things in the air never jump, whether time passes, the head moves or the viewer leans',t=>{
  for (const kind of ['columns','ring','ribbon']) {
    const world=setting(t,kind);
    world.show(laptop,seat);
    const at=flight(world);
    const paths={
      time:i=>[[0,0,550],40+i/60],
      head:i=>[[i-75,.4*i-30,550],12],
      lean:i=>[[10,5,650-1.6*i],12],
    };
    for (const [name,step] of Object.entries(paths)) {
      let before=at(...step(0));
      for (let i=1;i<=150;i++) {
        const now=at(...step(i));
        now.forEach((mote,k)=>{
          const was=before[k];
          if (!mote.onScreen && !was.onScreen) return;
          const move=Math.hypot(mote.x-was.x,mote.y-was.y);
          assert.ok(move<6 || mote.hidden || was.hidden || !mote.onScreen || !was.onScreen,`${kind} ${name} ${i} mote ${k} moved ${move}`);
        });
        before=now;
      }
    }
  }
});

test('A mote keeps its place in the room when the head moves, so a near one slides further across the glass than a far one',t=>{
  const world=setting(t,'ribbon');
  world.show(laptop,seat);
  const at=flight(world),straight=at([0,0,550],20),aside=at([30,0,550],20);
  let compared=0;
  straight.forEach((mote,i)=>{
    const now=aside[i];
    if (!mote.onScreen || !now.onScreen || Math.abs(now.x-mote.x)>60) return;
    compared++;
    assert.ok(Math.abs(now.x-mote.x+30*mote.lead/(550-mote.lead))<.02 && Math.abs(now.y-mote.y)<.02);
  });
  assert.ok(compared>50);
});

test('The air belongs to the upright window: not to a folded phone, the opened chart or a still picture',t=>{
  const world=setting(t,'deck'),shown=()=>world.glass.foreground.map(({visible})=>visible);
  world.show(laptop,seat);
  assert.deepEqual(shown(),[true,true]);
  world.show(laptop,seat,{spread:1});
  assert.deepEqual(shown(),[false,false]);
  world.show(laptop,seat,{effects:false});
  assert.deepEqual(shown(),[false,false]);
  world.show({...laptop,reference:undefined},seat);
  assert.deepEqual(shown(),[false,false]);
  world.show(phone,{x:0,y:260,z:350});
  assert.deepEqual(shown(),[false,false]);
  world.show(laptop,seat);
  assert.deepEqual(shown(),[true,true]);
});

for (const kind of kinds) test('In '+kind+' the frame mirrors near things where it is bare, and what stands before it hides them',t=>{
  const world=setting(t,kind);
  world.show(laptop,seat);
  const [mirror]=world.glass.foreground,shore=mirror.material.uniforms.opening.value.w,at=flight({glass:{foreground:[,mirror]}});
  assert.equal(mirror.material.depthTest,true);
  let bare=0,low=0;
  for (const time of [7.3,31,64,120,200,333,700,1234.5]) for (const {onScreen,y,lead,reach} of at(heads[0],time)) {
    if (!onScreen) continue;
    if (y-reach>shore) { bare++; assert.ok(lead>0 && lead<2,`${lead} mm before the frame`); }
    else if (y<shore) { low++; assert.ok(lead>200,`${lead} mm before the strip below the land`); }
  }
  const least=10*Math.min(1,flakes[kind]/full);
  assert.ok(bare>least && low>least,`${bare} above the shore at ${shore} mm, ${low} below it`);
});

test('A lamp of the world shines on the frame from where it is seen, and only on the upright window',t=>{
  const world=setting(t,'deck'),{lamps}=world.glass.reference.material.uniforms;
  for (const eye of [seat,{x:42,y:20,z:470}]) {
    const {camera,glassDistance,unitsPerMm}=world.show(laptop,eye),sources=world.rig().phase.lamps;
    assert.ok(sources.length>=5);
    sources.slice(0,5).forEach(({node},i)=>{
      const [x,y,lead,,...light]=lamps.value.slice(8*i,8*i+7);
      const picture=new THREE.Vector3().setFromMatrixPosition(node.matrixWorld).project(camera),reach=glassDistance/unitsPerMm;
      const seen=[x,y].map((v,k)=>[eye.x,eye.y][k]+(v-[eye.x,eye.y][k])*reach/(reach-lead));
      assert.ok(Math.abs(seen[0]-picture.x*half[0])<.01 && Math.abs(seen[1]-picture.y*half[1])<.01,String(seen));
      assert.ok(light[0]>light[1] && light[1]>light[2] && light[2]>0);
    });
  }
  world.show(phone,{x:0,y:260,z:350});
  assert.ok(lamps.value.every(v=>v===0));
});

test('Only what the wind carries flies before the window: snow, leaves, ash and straw, no round glowing things, and nothing over the city, the harbor and the lighthouse',t=>{
  for (const kind of [...kinds,...clear]) {
    const world=setting(t,kind);
    world.show(laptop,seat);
    const [mirror,air]=world.glass.foreground;
    assert.deepEqual([mirror.visible,air.visible],Array(2).fill(kinds.includes(kind)),kind);
    if (clear.includes(kind)) continue;
    assert.equal(air.geometry.instanceCount,flakes[kind],kind);
    const round=flight(world)(heads[0],20).filter(({form,slim,hidden})=>!hidden && form<.5 && slim>.5);
    if (kind!=='ribbon') assert.equal(round.length,0,`${round.length} round things in ${kind}`);
    else assert.ok(round.length>200 && Math.max(...round.map(({reach})=>reach))<3,'snowflakes stay small');
  }
});
