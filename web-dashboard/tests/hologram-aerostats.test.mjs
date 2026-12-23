import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { balloons } from '../hologram/worlds/canyon-balloon.js';
import { functionSource, program } from './glsl-float.mjs';

function fleet(t) {
  const root = new THREE.Group(), ticks = [], views = [];
  const phase = {time:{value:0}};
  const shadows = balloons({
    root, phase, tick:fn=>ticks.push(fn), prepareView:fn=>views.push(fn),
  },{value:.38}).value;
  t.after(()=>{
    root.children[0].geometry.dispose();
    for (const craft of root.children) craft.material.dispose();
  });
  function frame(time,folded=false,enabled=true) {
    phase.folded = folded;
    phase.enabled = enabled;
    phase.time.value = enabled ? time : 0;
    for (const tick of ticks) tick(time);
    for (const view of views) view(new THREE.Vector3(0,260,350));
    root.updateMatrixWorld(true);
    return root.children.map((craft,i)=>{
      const {sunlight,burn} = craft.material.uniforms;
      const sun = sunlight.value.clone().applyQuaternion(craft.quaternion);
      assert.ok(sun.distanceTo(new THREE.Vector3(-.86,.46,-.55).normalize())<1e-12);
      assert.deepEqual(shadows[i].toArray(),[...craft.position.toArray(),craft.scale.x]);
      return {pose:craft.matrixWorld.toArray(),burn:burn.value};
    });
  }
  return {crafts:root.children,frame};
}

test('the envelope, basket, rigging, burner and pilot share one draw per craft',t=>{
  const {crafts} = fleet(t);
  assert.equal(crafts.length,2);
  const {geometry} = crafts[0];
  assert.equal(geometry,crafts[1].geometry);
  assert.ok(geometry.index.count/3<=920);
  assert.equal(geometry.groups.length,0);
  for (const craft of crafts) {
    assert.ok(craft.isMesh && !craft.children.length && craft.material.isShaderMaterial);
    assert.equal(craft.material.transparent,false);
  }
  const {position,panel} = geometry.attributes;
  const bounds = Array.from({length:6},()=>new THREE.Box3());
  for (let i=0;i<position.count;i++) {
    bounds[panel.getX(i)].expandByPoint(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  const [envelope,basket,lines,flame,pilot,mount] = bounds;
  assert.ok(lines.intersectsBox(basket) && lines.intersectsBox(envelope));
  assert.ok(pilot.intersectsBox(basket) && pilot.max.y>basket.max.y);
  assert.ok(lines.intersectsBox(mount) && pilot.max.y<mount.min.y);
  assert.ok(flame.intersectsBox(mount) && flame.intersectsBox(envelope));
});

test('independent burner cycles and rolling baskets replay with a fixed canyon sun and matching shadows',t=>{
  const {frame} = fleet(t);
  for (const folded of [false,true]) {
    const first = frame(0,folded);
    const poses = Array.from({length:136},(_,time)=>frame(time,folded));
    const [near,far] = poses[1];
    assert.notEqual(near.burn-first[0].burn,far.burn-first[1].burn);
    for (const i of [0,1]) {
      assert.ok(poses.some(pair=>pair[i].pose[1]>.01));
      assert.ok(poses.some(pair=>pair[i].pose[1]<-.01));
    }
    for (const time of [97,12,134,0,71]) {
      assert.deepEqual(frame(time,folded),poses[time]);
      assert.deepEqual(frame(time,folded,false),first);
    }
  }
});

function envelope({geometry,material}) {
  const {position,normal,panel} = geometry.attributes, {sunlight,variant} = material.uniforms;
  const shader = material.fragmentShader.replace(/^\s*#include.*$/gm,'');
  const seen = {
    p:[0,0,0],n:[0,0,0],eye:[0,0,0],fabric:[0,0],radius:0,fire:0,variant:variant.value,
    sunlight:sunlight.value.toArray(),gl_FrontFacing:true,gl_FragColor:[0,0,0,0],
  };
  const paint = program([
    ...['R','S','main'].map(name=>functionSource(shader,name)),
    'void face(float span,bool front) { radius=span; gl_FrontFacing=front; }',
    'vec4 shown() { return gl_FragColor; }',
  ],seen,{
    normalize:v=>v.map(x=>Math.fround(x/Math.hypot(...v))),
    cross:(a,b)=>new THREE.Vector3(...a).cross(new THREE.Vector3(...b)).toArray().map(Math.fround),
    fwidth:()=>.02,
  });
  const put = (name,values)=>seen[name].splice(0,values.length,...values);
  const spots = [], corners = geometry.index.array;
  for (let i=0;i<corners.length;i+=3) {
    const three = [...corners.slice(i,i+3)];
    if (three.some(corner=>panel.getX(corner)!==0)) continue;
    const at = three.map(corner=>new THREE.Vector3().fromBufferAttribute(position,corner));
    const mean = value=>three.reduce((sum,corner,k)=>sum+value(corner,k)/3,0);
    const span = at.map(({x,z})=>Math.hypot(x,z));
    spots.push({
      out:new THREE.Triangle(...at).getNormal(new THREE.Vector3()),
      p:['x','y','z'].map(axis=>mean((_,k)=>at[k][axis])),
      n:['getX','getY','getZ'].map(axis=>mean(corner=>normal[axis](corner))),
      span:mean((_,k)=>span[k]),stripe:mean((corner,k)=>panel.getY(corner)*span[k]),
    });
  }
  function light(spot,eye) {
    put('p',spot.p);
    put('n',spot.n);
    put('eye',eye.toArray());
    put('fabric',[0,spot.stripe]);
    paint.call('face',[spot.span,spot.out.dot(eye)>0]);
    paint.call('main',[]);
    const [r,g,b] = paint.call('shown',[]);
    return .2126*r+.7152*g+.0722*b;
  }
  return {spots,sun:sunlight.value,light};
}

test('the cloth is bright toward the sun and dim away from it from every side',t=>{
  const {crafts,frame} = fleet(t);
  frame(0);
  const mean = values=>values.reduce((sum,value)=>sum+value,0)/values.length;
  for (const craft of crafts) {
    const {spots,sun,light} = envelope(craft);
    let compared = 0;
    for (const lift of [.15,.7]) for (let turn=0;turn<8;turn++) {
      const eye = new THREE.Vector3().setFromSphericalCoords(1,Math.PI/2-lift,turn*Math.PI/4);
      const facing = spots.filter(({out})=>out.dot(eye)>.02);
      const sunny = facing.filter(({out})=>out.dot(sun)>.6), shaded = facing.filter(({out})=>out.dot(sun)<-.2);
      if (sunny.length<8 || shaded.length<8) continue;
      const ratio = mean(sunny.map(spot=>light(spot,eye)))/mean(shaded.map(spot=>light(spot,eye)));
      assert.ok(ratio>2,`from ${turn*45} degrees round, ${lift} up, the sunny cloth has ${ratio.toFixed(2)} times the light of the shaded cloth`);
      compared++;
    }
    assert.ok(compared>=12,`${compared} views compared`);
  }
});

test('sunlit cloth keeps its light at the outline and is darker seen from inside',t=>{
  const {crafts,frame} = fleet(t);
  frame(0);
  const up = new THREE.Vector3(0,1,0);
  for (const craft of crafts) {
    const {spots,sun,light} = envelope(craft);
    for (const spot of spots.filter(({out})=>out.dot(sun)>.3)) {
      const {out} = spot, ahead = light(spot,out);
      const side = new THREE.Vector3().crossVectors(up,out).normalize(), rise = new THREE.Vector3().crossVectors(out,side);
      for (const edge of [side,side.clone().negate(),rise,rise.clone().negate()]) {
        const share = light(spot,edge.clone().addScaledVector(out,.06).normalize())/ahead;
        assert.ok(share>.8,`cloth at ${spot.p.map(x=>x.toFixed(2))} keeps ${share.toFixed(2)} of its light at the outline`);
      }
      const inside = light(spot,out.clone().negate())/ahead;
      assert.ok(inside<.8,`cloth at ${spot.p.map(x=>x.toFixed(2))} has ${inside.toFixed(2)} of its light on the inside`);
    }
  }
});
