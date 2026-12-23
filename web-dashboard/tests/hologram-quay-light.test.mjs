import assert from 'node:assert/strict';
import test from 'node:test';
import {Matrix4,Mesh,PlaneGeometry} from 'three';
import {assembly} from '../hologram/stage.js';
import {exhibit} from './browser/optics/samples.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

function quay(t) {
  const chart=exhibit('beams');
  const rig=assembly(chart,chart.items[0].id,'cinematic',true,(_,w,h)=>new Mesh(new PlaneGeometry(w,h)));
  t.after(()=>rig.dispose());
  const posts=terminal(rig.root);
  const m=new Matrix4();
  const lamps=[];
  for(let i=0;i<posts.count;i++) {
    posts.getMatrixAt(i,m);
    const [width,,,,,height,,,,,depth,,x,y,z]=m.elements;
    if(Math.abs(width-.21)<.001 && Math.abs(height-.22)<.001 && Math.abs(depth-.23)<.001 && Math.abs(y-.89)<.001)
      lamps.push([x,z]);
  }
  assert.deepEqual(lamps.map(l=>l[0]),Array.from({length:13},(_,i)=>6*(i-6)));
  const shader=rig.root.getObjectByName('Singapore Strait').material.fragmentShader;
  const pattern=shader.match(/vec2 quay = vec2\(mod\(p.x\+[\d.]+,([\d.]+)\)-[\d.]+,p.y\+([\d.]+)\+setback.y\)\+slope\*([\d.]+);/);
  const bounded=shader.match(/float quayX = clamp\(floor\(quaySample.x\/([\d.]+)\+\.5\),-([\d.]+),\2\)\*\1;/);
  const footprint=shader.match(/1\.-smoothstep\(\.0,([\d.]+),length\(quay\*vec2\(([\d.]+),1\.\)\)\)/);
  const setup=shader.match(/vec2 quaySample = vec2\(p.x,p.y\+([\d.]+)\+setback.y\)\+slope\*([\d.]+);/);
  assert.ok(footprint && (pattern || (bounded && setup && shader.includes('vec2 quay = quaySample-vec2(quayX,0.);'))));
  const pitch=Number((pattern??bounded)[1]);
  const limit=pattern?Infinity:Number(bounded[2]);
  const offset=Number(pattern?pattern[2]:setup[1]);
  const shift=Number(pattern?pattern[3]:setup[2]);
  function weight(x,z,lean=0,setback=0) {
    const sample=x+shift*lean;
    const column=Math.max(-limit,Math.min(limit,Math.floor((pattern?x:sample)/pitch+.5)));
    const r=Math.min(1,Math.hypot((sample-column*pitch)*Number(footprint[2]),z+offset+setback)/Number(footprint[1]));
    return 1-r*r*(3-2*r);
  }
  return {lamps,weight};
}

test('Both terminal edges stop reflecting after the last sodium fitting',t=>{
  const {lamps,weight}=quay(t);
  for(const side of [-1,1]) for(const z of [0,12]) {
    const last=side<0?lamps[0]:lamps.at(-1);
    for(let step=1;step<=8;step++)
      assert.equal(weight(last[0]+6*step*side,last[1]+.25-z,0,z),0,'No lamp beyond pier at x = '+(last[0]+6*step*side));
  }
});

test('All thirteen quay fittings light the water with the crane yard set back or near',t=>{
  const {lamps,weight}=quay(t);
  for(const setback of [0,12]) for(const [x,z] of lamps) for(const wave of [-.18,0,.18]) {
    const center=x-1.83*wave;
    assert.ok(weight(center,z+.1-setback,wave,setback)>.98);
    assert.equal(weight(center+2,z-setback,wave,setback),0);
  }
});
