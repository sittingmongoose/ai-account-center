import test from 'node:test';
import assert from 'node:assert/strict';
import { controlsHidden, controlsShown, flock, flockCentres, keepClearWhenStopped, mate, mateCentre, shown } from './fixtures/hologram-flights.mjs';

keepClearWhenStopped([
  {kind:'skyline',name:'Night airship',others:['Grand touring cars','Distant traffic'],stops:[70],hop:4},
  {kind:'stack',name:'Balloon over the rim',others:['Sunrise balloon','Far balloon','Red-tailed hawk'],stops:[58],hop:12},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',others:['Red-tailed hawk','Balloon over the rim'],surface:mate,spots:mateCentre,stops:[66,78],turns:[50,145,260,360],hop:12},
  {kind:'beams',name:'Hoisted container',others:['Harbor tug','Strait feeder'],meets:['Singapore Strait'],level:0,stops:[47,53],hop:55},
  {kind:'beams',name:'Harbor gulls',others:['Hoisted container','Harbor tug','Strait feeder'],surface:flock,spots:flockCentres,stops:[47],hop:20},
  {kind:'heat',name:'Breaching whale',others:['Island cutters'],meets:['Atlantic swell'],level:0,stops:[78],hop:12},
  {kind:'heat',name:'Gulls around the frame',others:['Island cutters','Breaching whale'],surface:flock,spots:flockCentres,stops:[47],hop:20},
  {kind:'ribbon',name:'Rescue helicopter',others:['Glacier lift'],stops:[50],hop:12},
]);

const numbers=value=>typeof value==='number' ? [value] : value?.elements ?? (value?.toArray ? value.toArray() : Array.isArray(value) ? value.flatMap(numbers) : []);
function travellers(root) {
  const seen=new Map();
  root.traverse(({name,userData,visible,matrixWorld,material})=>{
    if (userData.roams) seen.set(name,[Number(visible),...matrixWorld.elements,...['passage','mate'].flatMap(key=>numbers(material?.uniforms?.[key]?.value))]);
  });
  return seen;
}
for (const kind of ['ribbon','heat','columns','beams','stack','deck','ring','skyline']) test(`A moment of ${kind} drawn twice shows every traveller in exactly the same place`,t=>{
  const {rig,show,follow,restless}=shown(t,{kind}),beat=1000/60;
  function twice(how,view,watched) {
    follow(...view,watched[0]);
    const first=travellers(rig().root);
    follow(...view,watched[1]);
    const second=travellers(rig().root);
    assert.ok(first.size>0,'nobody travels');
    for (const [name,places] of first) places.forEach((value,k)=>assert.ok(Math.abs(value-second.get(name)[k])<=1e-9*Math.max(1,Math.abs(value)),`${name} moves from ${value} to ${second.get(name)[k]} ${how}, at ${view}`));
  }
  show(30,0,0);
  for (const start of [47,53,78]) {
    let clock=start;
    for (let i=-14;i<0;i++) follow(start+i/10,1,0,100);
    for (let turn=0;turn<60;turn+=3) follow(clock+=1/60,1,turn,beat);
    twice('while the world is being turned',[clock+=1/60,1,60],[beat,0]);
    for (let turn=60;turn<120;turn+=3) follow(clock,1,turn,beat);
    twice('with the clock stopped, still on its way',[clock,1,120],[beat,0]);
    for (let i=0;i<300 && restless();i++) follow(clock,1,120,beat);
    twice('with the clock stopped, at rest',[clock,1,120],[beat,beat]);
    twice('with reduced motion',[clock,0,-40],[500,500]);
  }
});

test('Container and gulls stay whole when the window changes its size in the middle of a lift',t=>{
  const {rig,show,follow,resize}=shown(t,{kind:'beams',pane:controlsShown}),lift=50;
  const lost=(name,spots)=>spots(rig().root,rig().root.getObjectByName(name)).some(place=>!place.toArray().every(Number.isFinite));
  show(lift-1,0,0);
  for (let clock=lift-.9;clock<lift;clock+=.1) follow(clock,0,0);
  follow(lift,0,0);
  resize(controlsHidden);
  for (const clock of [lift,lift+.1,lift+.2,lift+1]) {
    follow(clock,0,0);
    assert.equal(lost('Hoisted container',(root,node)=>[node.position]),false,`the container is lost at ${clock} s`);
    assert.equal(lost('Harbor gulls',flockCentres),false,`the gulls are lost at ${clock} s`);
  }
});
