import test from 'node:test';
import assert from 'node:assert/strict';
import { MathUtils } from 'three';
import { foldedWorld, until } from './fixtures/hologram-fold.mjs';
import { exhibit, reel } from './browser/optics/samples.js';
import { controlsHidden, laptop } from './fixtures/hologram-flights.mjs';
import { functionSource, program } from './glsl-float.mjs';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';

const { abs, hypot, max, min }=Math,{seat}=laptop,away=seat.z,half=[laptop.widthMm/2,laptop.heightMm/2];
const heads={'the seat':[0,0],'the left':[-84,0],'the right':[84,0],above:[0,84],below:[0,-84]};
const round=Array.from({length:3601},(_,i)=>(i-1800)/10),fastest=3,leap=1.2,quarters=4,overshoot=1.4;

function cutEdge(t,kind,first) {
  const {scene,stage,passes,rig,size}=foldedWorld(t,exhibit(kind)),glass=tabletop();
  Object.assign(size,controlsHidden);
  stage.resize();
  until(t,glass,({mesh,reference,overlays,foreground})=>{ for (const {geometry,material} of [mesh,reference,...overlays,...foreground]) { geometry.dispose(); material.dispose(); } });
  const {uniforms,vertexShader}=glass.overlays.find(({name})=>name==='Glass shoreline').material;
  function draw(inspect,turn,settling=1) {
    for (let i=0;i<settling;i++) assert.ok(stage.frame(laptop,seat,1,20,true,500,{inspect,angle:MathUtils.degToRad(turn)}));
    glass.update(scene,passes(),laptop,size,rig(),Number(inspect),0);
    return Float32Array.from(uniforms.crest.value);
  }
  return {draw,line:lineOf(vertexShader,draw(false,first,3).length/3)};
}

function lineOf(vertexShader,count) {
  const crest=Array.from({length:count},()=>[0,0,0]),{call}=program([functionSource(vertexShader,'ridge')],{crest});
  const shares=Array.from({length:quarters*(count-1)+1},()=>[]);
  crest.forEach((place,k)=>{
    place[0]=1;
    for (let i=max(0,quarters*(k-2));i<=min(shares.length-1,quarters*(k+2));i++) {
      const [share]=call('ridge',[i/quarters]);
      if (share) shares[i].push([3*k,share]);
    }
    place[0]=0;
  });
  return (places,[aside,above])=>shares.map(parts=>{
    let x=0,y=0,z=0;
    for (const [k,share] of parts) { x+=share*places[k]; y+=share*places[k+1]; z+=share*places[k+2]; }
    const nearer=away/(away-z);
    return [aside+(x-aside)*nearer,above+(y-above)*nearer];
  });
}

function fromPiece([x,y],[ax,ay],[bx,by]) {
  const dx=bx-ax,dy=by-ay,along=MathUtils.clamp(((x-ax)*dx+(y-ay)*dy)/(dx*dx+dy*dy || 1),0,1);
  return hypot(x-ax-along*dx,y-ay-along*dy);
}
function strays(line,other) {
  let furthest=0;
  line.forEach((spot,i)=>{
    if (abs(spot[0])>half[0] || abs(spot[1])>half[1]) return;
    let nearest=Infinity;
    for (let r=0;r<other.length && nearest>furthest;r++) for (const k of [i-r,i+r+1]) if (k>0 && k<other.length) nearest=min(nearest,fromPiece(spot,other[k-1],other[k]));
    furthest=max(furthest,nearest);
  });
  return furthest;
}
function atMost(places,others,[aside,above]) {
  let furthest=0;
  for (let k=0;k<places.length;k+=3) {
    const [here,there]=[places,others].map(from=>away/(away-from[k+2]));
    furthest=max(furthest,hypot((places[k]-aside)*here-(others[k]-aside)*there,(places[k+1]-above)*here-(others[k+1]-above)*there));
  }
  return overshoot*furthest;
}

for (const {kind} of reel.scenes) test(`In ${kind} the cut edge travels with the land and never leaps`,async t=>{
  const {draw,line}=cutEdge(t,kind,round[0]);
  const travel=(places,others,least)=>Object.entries(heads).reduce((most,[from,head])=>{
    if (atMost(places,others,head)<=max(least,most.millimetres)) return most;
    const [a,b]=[places,others].map(crest=>line(crest,head)),millimetres=max(strays(a,b),strays(b,a));
    return millimetres>most.millimetres ? {millimetres,from} : most;
  },{millimetres:0});
  for (const [view,inspect] of [['wide',false],['close',true]]) await t.test(`all the way round, ${view}, from every seat`,t=>{
    let before=draw(inspect,round[0],3),most={millimetres:0},largest={millimetres:0};
    const fast=[];
    for (const turn of round) {
      const now=draw(inspect,turn),moved=travel(before,now,leap);
      if (moved.millimetres>most.millimetres) most={...moved,turn};
      if (moved.millimetres>leap) fast.push(turn);
      for (const end of [0,now.length-3]) {
        const reaches=now[end+1]*away/(away-now[end+2]);
        assert.ok(reaches>half[1],`turned by ${turn}, the side of the land ends ${(half[1]-reaches).toFixed(1)} mm below the top of the screen`);
      }
      before=now;
    }
    assert.ok(most.millimetres<fastest,`turned by ${most.turn}, the edge is ${most.millimetres.toFixed(1)} mm away from where it was a tenth of a degree before, seen from ${most.from}; ${fast.length} such steps of more than ${leap} mm`);
    for (const turn of fast) for (let part=1,last=draw(inspect,turn-.1);part<=10;part++) {
      const now=draw(inspect,turn-.1+part/100),moved=travel(last,now,largest.millimetres);
      if (moved.millimetres>largest.millimetres) largest={...moved,turn};
      last=now;
    }
    t.diagnostic(`${fast.length} steps of more than ${leap} mm in a tenth of a degree, the fastest ${most.millimetres.toFixed(2)} mm; in a hundredth of a degree at most ${largest.millimetres.toFixed(2)} mm`);
    assert.ok(largest.millimetres<leap,`turned by ${largest.turn}, the edge leaps by ${largest.millimetres.toFixed(1)} mm, seen from ${largest.from}`);
  });
  await t.test('wherever the scene was turned when it first appeared',t=>{
    const later=cutEdge(t,kind,137);
    for (const [view,inspect] of [['wide',false],['close',true]]) {
      const [before,after]=[draw,later.draw].map(draw=>draw(inspect,0,3)),{millimetres,from}=travel(before,after,.01);
      assert.ok(millimetres<.05,`${view}: ${millimetres} mm apart, seen from ${from}`);
    }
  });
});
