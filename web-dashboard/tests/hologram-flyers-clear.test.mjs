import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { craftSurface, frameFlockSurface, hawkSurface, solidScenery } from './fixtures/hologram-clearance.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { rooftops } from '../hologram/worlds/rooftops.js';

const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin',seat:{x:0,y:0,z:550}};
const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin',seat:{x:0,y:260,z:350}};
const views=[[0,0],[.25,0],[.5,0],[.75,0],[1,0]],turned=[[0,-90],[0,40],[0,180],[1,-60],[1,40],[1,120]];

const hull=(root,node)=>node.visible && [craftSurface(root,node)];
const mate=(root,node)=>node.geometry.instanceCount>1 && [hawkSurface(root,node,{mate:true})];
const flock=(root,node)=>frameFlockSurface(node);
const flights=[
  {kind:'skyline',name:'Night airship',lap:32,every:1,least:8,from:[...views,...turned]},
  {kind:'stack',name:'Balloon over the rim',lap:66,every:2,least:6,from:[...views,...turned]},
  {kind:'stack',name:'Sunrise balloon',lap:80,every:4,least:8,from:views},
  {kind:'stack',name:'Far balloon',lap:104,every:4,least:8,from:views},
  {kind:'stack',name:'Sunrise balloon',lap:80,every:4,least:8,from:views,config:phone},
  {kind:'stack',name:'Far balloon',lap:104,every:4,least:8,from:views,config:phone},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',lap:60,every:2,least:6,from:[...views,...turned],surface:mate},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:views,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:views,surface:flock},
];

function sky(t,{kind,name,config=laptop,surface=hull,lap,every}) {
  const {stage,passes,rig}=foldedWorld(t,exhibit(kind));
  const show=(clock,progress,turn)=>{
    const draw=()=>stage.frame(config,config.seat,1,clock,true,0,{inspect:progress>0,angle:THREE.MathUtils.degToRad(turn)});
    draw();
    stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}};
    draw();
    rig().root.updateMatrixWorld(true);
  };
  return (progress,turn)=>{
    show(40,progress,turn);
    const {root}=rig(),scenery=solidScenery(root,[name]),{unitsPerMm}=passes()[0],scale=root.getWorldScale(new THREE.Vector3()).x;
    let closest={millimetres:Infinity},shown=0;
    for (let clock=40;clock<40+lap;clock+=every) {
      show(clock,progress,turn);
      const body=surface(root,root.getObjectByName(name));
      if (!body) continue;
      shown++;
      const {distance,from}=scenery.distance(...body),millimetres=distance*scale/unitsPerMm;
      if (millimetres<closest.millimetres) closest={millimetres,from,clock};
    }
    return {...closest,shown};
  };
}

for (const flight of flights) {
  const {name,guest=name,config=laptop,least,from,lap,every}=flight;
  test(`${guest} keeps a visible gap to everything solid on the ${config===phone ? 'phone' : 'laptop'}, over its whole way and from every view`,t=>{
    const closest=sky(t,flight),gaps=from.map(([progress,turn])=>({progress,turn,...closest(progress,turn)}));
    t.diagnostic(`${guest}: ${gaps.map(({progress,turn,millimetres,from})=>`${progress}/${turn} ${millimetres.toFixed(1)} ${from}`).join(', ')}`);
    for (const {progress,turn,millimetres,from,clock,shown} of gaps) {
      assert.ok(shown>=.4*lap/every,`${guest} shows itself ${shown} times`);
      assert.ok(millimetres>=least,`${guest} comes within ${millimetres.toFixed(1)} mm of ${from} at ${clock} s, zoom ${progress}, turn ${turn}`);
    }
  });
}

for (const kind of new Set(flights.map(({kind})=>kind))) test(`The scenery of ${kind} is read at full height and in its place, however early in the entrance it is asked for`,t=>{
  const {stage,rig}=foldedWorld(t,exhibit(kind)),heights=[];
  for (const entered of [.02,.4,1,1]) {
    stage.frame(laptop,laptop.seat,entered,40,true,0,{});
    const {root,phase}=rig(),read=phase.rooftops ?? rooftops({root,fullGrown:look=>look()});
    heights.push(read.within(0));
    phase.rooftops=undefined;
  }
  const last=heights.at(-1);
  assert.ok(last.filter(height=>height>5).length>50);
  for (const early of heights) assert.ok(early.every((height,i)=>Math.abs(height-last[i])<.6),`${kind} is read ${Math.max(...early.map((height,i)=>Math.abs(height-last[i])))} off`);
});
