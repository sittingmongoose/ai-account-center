import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { streetscape, automobile, streetLamps } from '../hologram/worlds/boulevard-art.js';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { plaza, rain } from '../hologram/worlds/rain.js';

function kit() {
  const root = new THREE.Group(), phase = {time:{value:0},enabled:true,closeup:0};
  return {root, phase, tick(){}, detail(){}, animate(){}, prepareView(){}};
}

test('Each lantern throws one wet glint pool centred under its glass and no stacked pools',() => {
  const spills = [], pools = [];
  streetscape(() => {},(id,kind,color,points,uv) => {
    if (kind === 9) spills.push({points,uv,color});
    if (kind === 4) pools.push(points);
  },() => {});
  const lamps = streetLamps();
  assert.equal(spills.length,lamps.length);
  for (const [i,{x,z}] of lamps.entries()) {
    const {points,uv,color} = spills[i];
    assert.ok(points.every(p => p[1] === .025));
    const center = points.reduce((s,p) => [s[0]+p[0]/4,s[1]+p[2]/4],[0,0]);
    assert.ok(Math.hypot(center[0]-x,center[1]-z) < 1e-9);
    points.forEach((p,k) => {
      assert.ok(Math.abs(p[0]-x-uv[k][0]) < 1e-9 && Math.abs(p[2]-z-uv[k][1]) < 1e-9);
    });
    assert.ok(color[0] > color[1] && color[1] > color[2]);
    assert.ok(!pools.some(points => Math.hypot(points[0][0]-x-4.45,points[0][2]-z-4.45) < 1e-6));
  }
});

test('Every sedan carries one forward beam and one tail wash anchored at its lamp lines on every heading',() => {
  for (const [dx,dz] of [[1,0],[-1,0],[0,1],[0,-1]]) {
    const quads = [];
    automobile((id,kind,color,points,uv) => quads.push({id,kind,color,points,uv}),() => {},3,{dx,dz});
    const front = quads.filter(q => q.kind === 8), back = quads.filter(q => q.kind === 10);
    assert.equal(front.length,1);
    assert.equal(back.length,1);
    assert.equal(quads.filter(q => q.kind === 4).length,0);
    assert.equal(quads.filter(q => q.kind === 5).length,4);
    for (const [quad,lampLine,sign] of [[front[0],1.83,1],[back[0],-1.89,-1]]) {
      assert.equal(quad.id,3);
      quad.points.forEach((p,k) => {
        const along = p[0]*dx+p[2]*dz, across = -p[0]*dz+p[2]*dx;
        assert.ok(Math.abs(quad.uv[k][0]-sign*(along-lampLine)) < 1e-9);
        assert.ok(Math.abs(quad.uv[k][1]-sign*across) < 1e-9);
        assert.ok(quad.uv[k][0] > 0 && p[1] === .025);
      });
    }
    assert.ok(front[0].color.every(c => c > .18));
    assert.ok(back[0].color[0] > 20*back[0].color[1]);
  }
});

test('Only the additive mist compiles lamp optics and hidden cars collapse before raster',() => {
  const k = kit();
  const {uniforms} = boulevard(k);
  plaza(k,[],uniforms);
  rain(k);
  const mist = k.root.getObjectByName('Boulevard mist').material;
  const shade = k.root.getObjectByName('Boulevard shadows').material;
  const street = k.root.getObjectByName('Boulevard').material;
  assert.equal(mist.blending,THREE.AdditiveBlending);
  assert.match(mist.fragmentShader,/float sheen\(/);
  assert.match(mist.fragmentShader,/headlamps\(coord,v,step\(9\.5,kind\),wet\)/);
  assert.match(mist.fragmentShader,/smoothstep\(1\.,28\.,clock\)/);
  for (const other of [shade,street]) {
    assert.doesNotMatch(other.fragmentShader,/sheen|headlamps/);
    assert.doesNotMatch(other.vertexShader,/cameraPosition/);
  }
  for (const material of [mist,shade,street]) {
    assert.match(material.vertexShader,/kind != 7\. && fade <= 0\. \? vec4\(2\.,2\.,2\.,1\.\)/);
  }
  assert.match(mist.vertexShader,/sign\(dot\(position\.xz,velocity\[int\(part\.x\)\]\)\)/);
});

test('Synchronised ripples keep the drop landing hash while a finer puddle layer adds scale',() => {
  const k = kit();
  const {uniforms} = boulevard(k);
  plaza(k,[],uniforms);
  rain(k);
  const ground = k.root.getObjectByName('Rain garden').material.fragmentShader;
  const drops = k.root.getObjectByName('Cloudburst').material.vertexShader;
  const large = k.root.getObjectByName('Large raindrops').material.vertexShader;
  for (const shader of [drops,large]) {
    assert.match(shader,/hash\(site\+27\.73\)/);
    assert.match(shader,/vec2 dropTarget\(vec2 site,float visit\) \{ return \(site\+\(hash\(site\+visit\*1\.75\)\.xy-\.5\)\*\.59\+\.5\)\/0\.72; \}/);
  }
  assert.match(drops,/float clock = dropPhase\(site\.xy\);\s*vec2 target = dropTarget\(site\.xy,floor\(clock\)\+1\.\+site\.z\);/);
  assert.match(large,/phase=dropPhase\(site\.xy\),turn=fract\(phase\),storey=max\(0\.,-site\.z\);/);
  assert.match(large,/falling=1\.-step\(\.5,site\.z\);\s*float visit=floor\(phase\)\+falling\*\(1\.\+storey\);[\s\S]*dropTarget\(site\.xy,visit\)/);
  assert.match(ground,/vec3 seed=hash\(cell\+salt\)/);
  assert.match(ground,/hash\(cell\+floor\(clock\)\*1\.75\+salt-27\.73\)/);
  assert.match(ground,/vec2 gap=fract\(p\)-\(\(spot\.xy-\.5\)\*\.59\+\.5\)/);
  assert.match(ground,/impact\(p\*\.72,seconds,27\.73,softness\*\.72,pool\)/);
  assert.match(ground,/if \(pool>0\.\) splash \+= \.8\*impact\(p\*1\.83/);
  assert.match(ground,/\(\.085\+\.115\*spot\.z\)/);
});

test('the submitted light geometry contains a forward beam and tail wash for each car',()=>{
  const k=kit();
  const {uniforms}=boulevard(k);
  const {part}=k.root.getObjectByName('Boulevard mist').geometry.attributes;
  const count=uniforms.traffic.value.length;
  assert.ok(count>1);
  for(let car=1;car<count;car++) {
    const kinds=[];
    for(let i=0;i<part.count;i++) if(part.getX(i)===car) kinds.push(part.getY(i));
    for(const kind of [8,10]) assert.equal(kinds.filter(x=>x===kind).length,4);
  }
});
