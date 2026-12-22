import test from 'node:test';
import assert from 'node:assert/strict';
import { Vector3 } from 'three';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const panel={widthMm:110.93,heightMm:157.72};
const dt=1000/120;
const ease=t=>.5-.5*Math.cos(Math.PI*Math.max(0,Math.min(1,t)));

function physicalGlass(opening) {
  const angle=opening*Math.PI/180;
  const halfArc=3.1;
  const halfTurn=(Math.PI-angle)/2;
  const radius=halfArc/halfTurn;
  const tangent=radius*Math.tan(halfTurn);
  return ([u,v])=>{
    const x=(u-.5)*panel.widthMm;
    const distance=(.5-v)*panel.heightMm;
    if (Math.abs(distance)<halfArc) {
      const a=(distance+halfArc)/radius;
      return new Vector3(x,radius*(1-Math.cos(a)),tangent-radius*Math.sin(a));
    }
    if (distance<0) return new Vector3(x,0,tangent-distance-halfArc);
    const side=distance-halfArc+tangent;
    return new Vector3(x,side*Math.sin(angle),side*Math.cos(angle));
  };
}

function metric(world,glass,viewer,eye,reference,angle) {
  world.frame(eye,0,angle,0,reference);
  const observed=point=>{
    const surface=glass(world.display(point));
    const along=(point.y-surface.y)/(viewer.y-surface.y);
    return surface.lerp(viewer,along);
  };
  const bins=world.scene.getObjectsByProperty('name','Galvanized bin');
  assert.ok(bins.length>=3);
  let pitch=0;
  for (const bin of bins) {
    const bottom=bin.localToWorld(new Vector3());
    const roof=bin.localToWorld(new Vector3(0,27.47,0));
    assert.ok(roof.y-bottom.y>12);
    assert.ok(Math.hypot(roof.x-bottom.x,roof.z-bottom.z)<1e-6);
    const error=observed(roof).z-observed(bottom).z;
    pitch=Math.max(pitch,Math.abs(error));
  }
  return pitch;
}

function trial(world,angle,seat,hz) {
  const reference=new Vector3(0,seat.y,seat.z);
  const glass=physicalGlass(angle);
  const cfg={mode:'duo',angle,auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350,gentle:true};
  const filter=presentationEye();
  const lag=hz===60?48:63;
  const position=t=>{
    const motion=ease((t-1500)/460)-ease((t-2440)/430);
    return seat.clone().add(new Vector3(0,-3*motion,22*motion));
  };
  let n=0,peak=0,hold=0,home=0,still=0;
  for (let f=0;f<=420;f++) {
    const now=f*dt;
    while(n*1000/hz+lag<=now+1e-7) {
      const time=n*1000/hz;
      const p=position(time);
      filter.receive({time,x:p.x,y:p.y-cfg.eyeY,z:p.z-cfg.eyeZ,valid:true,world:true},now,cfg);
      n++;
    }
    const pose=filter.sample(now,dt,cfg);
    if (now<1350) continue;
    assert.equal(pose.valid,true);
    const viewer=position(now);
    const error=metric(world,glass,viewer,pose.eye,reference,angle);
    if (now<1500) still=Math.max(still,error);
    if (now>=2220 && now<2440) hold=Math.max(hold,error);
    if (now>=3340) home=Math.max(home,error);
    if (f%24===0) assert.ok(metric(world,glass,viewer,viewer,reference,angle)<1e-4);
    peak=Math.max(peak,error);
  }
  return {hz,angle,peak,hold,home,still};
}

for (const hz of [60,30]) test('The silo roof stays above its foot as the viewer moves away and back at '+hz+' Hz',t=>{
  const world=foldedWorld(t,exhibit('columns'),0,'cinematic',panel);
  for(const [angle,seat] of [[130.851,new Vector3(17.143,228.392,138.96)],[126.02,new Vector3(-12,247,182)]]) {
    const result=trial(world,angle,seat,hz);
    t.diagnostic(JSON.stringify(result));
    assert.ok(result.still<.001 && result.home<.001);
    assert.ok(result.hold<.75,'Roof displacement above the held seat was '+result.hold.toFixed(3)+' mm');
    assert.ok(result.peak<(hz===60?1.18:1.4),'Moving roof displacement was '+result.peak.toFixed(3)+' mm');
  }
});
