import assert from 'node:assert/strict';
import test from 'node:test';
import { Mesh, PlaneGeometry, Vector3 } from 'three';
import { manipulate, poseModel } from '../hologram/choreography.js';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

function harbor(t) {
  const chart=exhibit('beams');
  const rig=assembly(chart,chart.items[0].id,'cinematic',true,(_,w,h)=>new Mesh(new PlaneGeometry(w,h)));
  t.after(()=>rig.dispose());
  rig.phase.config={mode:'duo'};
  poseModel(rig,1,1,false);
  const water=rig.root.getObjectByName('Singapore Strait').material;
  return {rig,water,sky:rig.sky};
}

test('Harbor compresses long waves toward the horizon and leaves the tug and berth coordinates intact',t=>{
  const {water,sky}=harbor(t);
  const source=water.fragmentShader;
  const [,start]=source.match(/reach = max\(0\.,depth-([\d.]+)\)/);
  const [,strength,limit]=source.match(/offshore = p\+portAxis.xy\*\(portAxis.z\*([\d.]+)\*reach\*reach\/\(([\d.]+)-depth\)/);
  const distance=depth=>depth+strength*Math.max(0,depth-start)**2/(limit-depth);
  assert.equal(distance(42/129),42/129);
  let previous=1;
  for(let i=1;i<=100;i++) {
    const rate=100*(distance(i/100)-distance((i-1)/100));
    assert.ok(rate>=previous-1e-9 && rate<8);
    previous=rate;
  }
  assert.ok(previous>4);
  assert.equal(source.match(/texture2D\(northsea,/g).length,4);
  assert.equal(source.match(/texture2D\(northsea,[^,]*?offshore/g).length,2);
  assert.equal(sky.fragmentShader.match(/texture2D\(sea,/g).length,1);
  assert.match(source,/vec2 offset = p-boat.xz/);
  assert.match(source,/vec2 berth = frame\*\(p-feeder.xz\)/);
});

test('Moving mist sits below the roofs and stops on the seaward side of the terminal',t=>{
  const {water,rig}=harbor(t);
  const mist=rig.root.getObjectByName('Drifting sea mist');
  assert.ok(mist.position.y>0 && mist.position.y<2);
  assert.equal(mist.material.uniforms.setback,water.uniforms.setback);
  assert.equal(mist.material.uniforms.portAxis,water.uniforms.portAxis);
  const [near,far,origin]=mist.material.fragmentShader.match(/banks = smoothstep\(([\d.]+),([\d.]+),([\d.]+)\+field.y-setback.y\)/).slice(1).map(Number);
  assert.equal(origin,-mist.position.z);
  assert.ok(near>=60 && far>near);
  for(const extension of [0,6,12,20]){
    const center=origin-extension;
    assert.ok(center+mist.geometry.parameters.height/2>far);
    assert.ok(center-mist.geometry.parameters.height/2<near);
  }
});

test('Folded distant hulls meet the compressed channel and reflecting sky from the same physical eye',t=>{
  const {rig,water,sky}=harbor(t);
  rig.phase.folded=true;
  for(let i=-32;i<=32;i++) {
    manipulate(rig,i*Math.PI/32,0,0,true);
    for(const viewer of [new Vector3(0,314,223),new Vector3(-98,485,245),new Vector3(80,318,159),new Vector3(0,180,490)]) {
      rig.prepareView(viewer);
      const {x,y,z,w}=water.uniforms.portAxis.value;
      assert.ok(w>0 && w<1);
      const eye=sky.uniforms.eye.value;
      const swing=sky.uniforms.swing.value;
      for(const across of [-65,0,65]) for(const depth of [.09,.365,.49,.62,.81,1]) {
        const compressed=depth-Math.max(0,depth-.365)*w;
        const local=rig.root.worldToLocal(new Vector3(across,0,rig.root.position.z-129*depth));
        const surface=new Vector3(across,0,rig.root.position.z-129*compressed);
        const edge=rig.root.worldToLocal(surface.clone());
        const along=edge.x*x+edge.z*y;
        const restore=Math.max(0,along-.365*z)*w/(1-w);
        assert.ok(edge.clone().addScaledVector(new Vector3(x,0,y),restore).distanceTo(local)<1e-8);
        if(depth<1) continue;
        const bearing=surface.sub(viewer).normalize();
        const ray=new Vector3(swing.y*bearing.x-swing.x*bearing.z,bearing.y,swing.x*bearing.x+swing.y*bearing.z);
        const travel=(z*(1-.635*w)-eye.x*x-eye.z*y)/(ray.x*x+ray.z*y);
        assert.ok(eye.clone().addScaledVector(ray,travel).distanceTo(edge)<1e-8);
      }
    }
  }
});

test('The reflected wharves and sky meet on the same waterline through a full turn and head travel',t=>{
  const {rig,water,sky}=harbor(t);
  for(const name of ['portAxis','swing','eye','clock']) assert.equal(water.uniforms[name],sky.uniforms[name]);
  for(let i=-32;i<=32;i++) {
    manipulate(rig,i*Math.PI/32,0,0,true);
    for(const viewer of [new Vector3(0,260,350),new Vector3(-70,180,490),new Vector3(70,380,240)]) {
      rig.prepareView(viewer);
      const {x,y,z}=water.uniforms.portAxis.value;
      const eye=sky.uniforms.eye.value;
      const swing=sky.uniforms.swing.value;
      for(const across of [-65,0,65]) {
        const horizon=new Vector3(across,0,rig.root.position.z-129);
        const edge=rig.root.worldToLocal(horizon.clone());
        assert.ok(Math.abs((edge.x*x+edge.z*y)/z-1)<1e-9);
        const bearing=horizon.sub(viewer).normalize();
        const ray=new Vector3(swing.y*bearing.x-swing.x*bearing.z,bearing.y,swing.x*bearing.x+swing.y*bearing.z);
        const travel=(z-eye.x*x-eye.z*y)/(ray.x*x+ray.z*y);
        assert.ok(eye.clone().addScaledVector(ray,travel).distanceTo(edge)<1e-8);
      }
    }
  }
});
