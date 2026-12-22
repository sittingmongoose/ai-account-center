import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { afloat } from './fixtures/hologram-cutters.mjs';
import { solidScenery } from './fixtures/hologram-clearance.mjs';
import { controlsHidden, keepCalm, laptop } from './fixtures/hologram-flights.mjs';
import { exhibit } from './browser/optics/samples.js';
import { windowOpening } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';

const screens={'13 inch':[290.53,188.84],'16 inch':[345.6,223.4],'27 inch':[596.7,335.7],ultrawide:[800,335]};
const windows={'controls hidden':controlsHidden,'controls shown':{...controlsHidden,top:102,bottom:834}};
const straight=[[0,0],[.25,0],[.5,0],[.75,0],[1,0]],turned=[[0,40],[0,-75],[0,180],[.5,120],[1,-40],[1,90],[1,180]];
const boats=[0,1,2,3],lap=112,every=4,horizon=-600,deck=.8,wet=.12;
const least={sea:2,rock:2,boat:12};

function hulls({geometry:{attributes:{position,voyage}}}) {
  const directions=Array.from({length:24},(_,i)=>[Math.cos(i*Math.PI/12),Math.sin(i*Math.PI/12)]);
  return boats.map(berth=>{
    const low=Array.from({length:position.count},(_,i)=>i).filter(i=>voyage.getY(i)===berth && position.getY(i)<deck);
    const reach=([u,v])=>i=>u*position.getX(i)+v*position.getZ(i);
    return directions.map(way=>{
      const far=reach(way),tip=low.reduce((most,i)=>far(i)>far(most) ? i : most);
      return new THREE.Vector3(position.getX(tip),0,position.getZ(tip)).multiplyScalar(voyage.getZ(tip));
    });
  });
}

function inside(outline,x,z) {
  let least=Infinity,within=false;
  outline.forEach(([a,b],i)=>{
    const [c,d]=outline.at(i-1),u=c-a,v=d-b,along=THREE.MathUtils.clamp(((x-a)*u+(z-b)*v)/(u*u+v*v),0,1);
    least=Math.min(least,Math.hypot(x-a-along*u,z-b-along*v));
    if (b>z!==d>z && x<a+(z-b)/v*u) within=!within;
  });
  return within ? least : -least;
}

function lighthouse(t,config,pane) {
  const {scene,stage,passes,rig,size}=foldedWorld(t,exhibit('heat'));
  Object.assign(size,pane);
  stage.resize();
  return {scene,passes,rig,show(clock,progress,turn) {
    stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}};
    assert.ok(stage.frame(config,config.seat,1,clock,true,0,{inspect:progress>0,angle:THREE.MathUtils.degToRad(turn)}));
    scene.updateMatrixWorld(true);
  }};
}

function seaOnTheGlass(t,config,pane) {
  const {scene,passes,rig,show}=lighthouse(t,config,pane),glass=tabletop(),{uniforms:{crest,glass:frame}}=glass.overlays.find(({name})=>name==='Glass shoreline').material;
  t.after(()=>{ for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays,...glass.foreground]) { geometry.dispose(); material.dispose(); } });
  const {halfWidth}=windowOpening(config),behind=halfWidth*(config.seat.z-horizon)/config.seat.z;
  return (progress,turn)=>{
    for (let i=0;i<3;i++) show(0,progress,turn);
    glass.update(scene,passes(),config,pane,rig(),progress,0);
    const line=[[-behind,horizon]];
    for (let i=0;i<crest.value.length;i+=3) {
      const [x,,z]=crest.value.slice(i,i+3);
      if (Math.hypot(x-line.at(-1)[0],z-line.at(-1)[1])>.01) line.push([x,z]);
    }
    return {outline:[...line,[behind,horizon]],toGlass:frame.value.clone().invert()};
  };
}

function fleetAtSea(t,config,pane) {
  const ends=seaOnTheGlass(t,config,pane),{scene,passes,rig,show}=lighthouse(t,config,pane),{halfHeight}=windowOpening(config);
  show(0,0,0);
  const {root}=rig(),boat=scene.getObjectByName('Island cutters'),shapes=hulls(boat),rocks=solidScenery(root,[],wet),flat=new THREE.Vector3();
  return (progress,turn)=>{
    const {outline,toGlass}=ends(progress,turn),worst={sea:{gap:Infinity},rock:{gap:Infinity},boat:{gap:Infinity},foot:-Infinity};
    function note(kind,gap,clock,berth,from) {
      assert.ok(Number.isFinite(gap),`${kind} at ${clock} s`);
      if (gap<worst[kind].gap) worst[kind]={gap,clock,berth,from};
    }
    show(0,progress,turn);
    const scale=root.getWorldScale(new THREE.Vector3()).x/passes()[0].unitsPerMm;
    for (let clock=0;clock<lap;clock+=every) {
      show(clock,progress,turn);
      const lines=shapes.map((shape,berth)=>shape.map(point=>afloat(boat,berth)(point))),local=lines.map(line=>line.map(point=>root.worldToLocal(point.clone())));
      lines.forEach((line,berth)=>{
        let foot=Infinity;
        for (const point of line) {
          flat.copy(point).applyMatrix4(toGlass);
          note('sea',inside(outline,flat.x,flat.z),clock,berth);
          foot=Math.min(foot,flat.y*config.seat.z/(config.seat.z-flat.z)-halfHeight);
        }
        worst.foot=Math.max(worst.foot,foot);
        const {distance,from}=rocks.distance(local[berth].flatMap(point=>point.toArray()));
        note('rock',distance*scale,clock,berth,from);
        for (const other of local.slice(berth+1)) for (const a of local[berth]) for (const b of other) note('boat',a.distanceTo(b)*scale,clock,berth);
      });
    }
    return worst;
  };
}

for (const [screen,[widthMm,heightMm]] of Object.entries(screens)) for (const [bars,pane] of Object.entries(windows)) {
  test(`On a ${screen} screen, ${bars}, every hull stays on the sea, off the rocks and away from the other boats`,t=>{
    const look=fleetAtSea(t,{...laptop,widthMm,heightMm},pane),seen=[...straight,...turned].map(([progress,turn])=>({view:`zoom ${progress}, turn ${turn}`,turn,...look(progress,turn)}));
    t.diagnostic(seen.map(({view,sea,rock,boat,foot})=>`${view}: ${[sea,rock,boat].map(({gap})=>gap.toFixed(1)).join(' / ')}, upper frame ${foot.toFixed(1)}`).join('; '));
    for (const {view,turn,foot,...gaps} of seen) {
      for (const [kind,wanted] of Object.entries(least)) {
        const {gap,clock,berth,from=kind}=gaps[kind];
        assert.ok(gap>=wanted,`boat ${berth} is ${gap.toFixed(1)} mm from the ${kind==='sea' ? 'end of the sea' : from} at ${clock} s, ${view}`);
      }
      if (!turn) assert.ok(foot<-3,`a whole hull goes behind the upper frame, ${view}`);
    }
  });
}

test('The red boat is heard from as far away as it sails',t=>{
  const {scene,rig,show}=lighthouse(t,laptop,controlsHidden);
  show(0,0,0);
  const {root,phase}=rig(),red=afloat(scene.getObjectByName('Island cutters'),2),earshot=51,origin=new THREE.Vector3();
  for (const [progress,turn] of [[0,0],[1,0],[0,40],[1,-120]]) for (let clock=0;clock<lap;clock+=14) {
    show(clock,progress,turn);
    const {z}=red(new THREE.Vector3()).sub(origin.setFromMatrixPosition(root.matrixWorld)).divideScalar(root.getWorldScale(new THREE.Vector3()).x*earshot);
    assert.ok(Math.abs(phase.soundLevels[2]-Math.max(-1,z))<1e-6 && z<-.3,`${phase.soundLevels[2]} and ${z} at ${clock} s, zoom ${progress}, turn ${turn}`);
  }
});

const fleet=(root,node)=>node.material.uniforms.fleet.value.map(({x,y:z})=>root.localToWorld(new THREE.Vector3(x,0,z)));
keepCalm([{kind:'heat',name:'Island cutters',guest:'fleet of the lighthouse',starts:[42,55,68,81],spots:fleet,jolt:3,pane:controlsHidden}]);
