import assert from 'node:assert/strict';
import test from 'node:test';
import { Group } from 'three';
import { plaza } from '../hologram/worlds/rain.js';

const kit = { root:new Group(), phase:{time:{value:0},closeup:0}, animate(){} };
plaza(kit,[],{});
const road = kit.root.getObjectByName('Rain garden').material;
const shader = road.fragmentShader;

function smoothstep(low,high,x) {
  const t = Math.max(0,Math.min(1,(x-low)/(high-low)));
  return t*t*(3-2*t);
}

function component(name,...args) {
  const expression = shader.match(new RegExp('(?:float|vec2) '+name+'\\s*=\\s*([^;]+);'));
  assert.ok(expression,'Missing '+name+' in the street material');
  return Function('smoothstep','mod',...args,
    'const {abs,log2,max}=Math; return '+expression[1]).bind(null,smoothstep,(x,n)=>x-n*Math.floor(x/n));
}

function radialImpact() {
  const body = shader.match(/vec3 impact\([^]*?(float life=[^]*?)\n  }/)[1]
    .replace(/vec2 gap=[^;]+;\s*float r=length\(gap\);/,'const gap=r;')
    .replaceAll('float ','const ')
    .replaceAll('return vec3(0.);','return [0,0];')
    .replace(/return (\w+\*)?vec3\((.*)\);/,(_,scale,terms)=>
      'return ['+terms+']'+(scale?'.map(value=>'+scale+'value)':''));
  return Function('smoothstep','mix','age','r','aa','pool','seed','spot',
    'const {abs,cos,exp,max,sin}=Math;'+body).bind(null,smoothstep,(a,b,t)=>a+(b-a)*t);
}

test('Both sides of each grate carry water toward it without sliding the whole road',()=>{
  assert.doesNotMatch(shader,/drainage\s*\*\s*sin\(|texture2D\(grain,[^;]+seconds/);
  const distance = component('drains','p');
  const downstream = component('downstream','drains','p','depth','seconds');
  const phase = (p,t,depth=.2)=>downstream(distance(p),p,depth,t);
  for (const center of [-16.5,1.5,28.5]) {
    assert.equal(distance(center),0);
    for (const side of [-1,1]) {
      const p = center+side*2;
      const speed = -(phase(p,4.1)-phase(p,4))/(phase(p+.1,4)-phase(p,4));
      assert.ok(-side*speed>.1 && -side*speed<1.5);
      assert.notEqual(phase(p,4),phase(p,4,.3));
      assert.notEqual(phase(p,4),phase(p+9,4));
    }
    for (const edge of [center,center+4.5]) {
      assert.ok(Math.abs(phase(edge-1e-6,4)-phase(edge+1e-6,4))<1e-7);
    }
  }
  assert.match(shader,/flow = mix\(bumps,runoff\(p,drains,depth,horizontal,softness\),drainage\)/);
  assert.match(shader,/rough \+= splash\.xy\*[.\d]+\+drainage\*flow\*[.\d]+/);
  assert.match(shader,/smoothstep\(\.49-softness,\.49\+softness,drains\)/);
});

test('The two currents join continuously and use explicit mip levels in divergent branches',()=>{
  const horizontal = component('horizontal','cross','p');
  const lod = component('lod','softness');
  for (const side of [-1,1]) {
    for (const d of [2.25,2.79,2.87,3.32]) {
      const at = offset=>horizontal(d+offset,{y:11+side*d});
      assert.equal(at(-1),0);
      assert.equal(at(1),1);
      assert.ok(Math.abs(at(0)-.5)<1e-12);
      assert.ok(Math.abs(at(1e-5)-at(-1e-5))<.0001);
    }
  }
  const body = shader.match(/vec2 runoff\([^]*?\n  }/)[0];
  assert.doesNotMatch(body,/texture2D|\btexture\(|dFdx|dFdy|fwidth|\beye\b|projected|gl_FragCoord/);
  assert.match(body,/horizontal\*textureLod\(grain,vec2\(downstream\.x,bank\.y\),lod\)/);
  assert.match(body,/\(1\.-horizontal\)\*textureLod\(grain,vec2\(bank\.x,downstream\.y\),lod\)/);
  assert.equal(lod(.004),0);
  assert.ok(lod(.3)>1);
  assert.equal(road.uniforms.seconds,kit.phase.time);
  assert.equal(shader.match(/mirrorImage\(spec,vec2\(-\.33,1\.\)\*blur\)/g).length,1);
  assert.doesNotMatch(shader,/texture2D\(planar,/);
});

test('A drop begins at rest, expands, lights its crest and leaves no jump at the next cell or clock',()=>{
  const impact = radialImpact();
  for (const z of [.01,.51,.99]) for (const aa of [.004,.018,.08,.15]) {
    const at = (age,r,pool=1)=>impact(age,r,aa,pool,{y:.8},{z});
    const lifetime = .36+.3*z;
    const crest = .75*(.085+.115*z);
    assert.deepEqual(at(0,.001),[0,0]);
    assert.deepEqual(at(lifetime,.01),[0,0]);
    assert.ok(at(.016,0,0)[1]>.5);
    assert.equal(Math.abs(at(.016,0,0)[0]),0);
    assert.ok(at(lifetime*.5,crest)[0]>.004);
    assert.ok(at(lifetime*.5,crest-.004)[1]>.005);
    for (const age of [.08,.28,.49,lifetime-1e-7]) {
      assert.ok(at(age,.205-1e-7).every(v=>Math.abs(v)<1e-8));
      assert.deepEqual(at(age,.205),[0,0]);
    }
    assert.ok(at(lifetime-1e-7,.1).every(v=>Math.abs(v)<1e-6));
  }
  assert.match(shader,/impact\(p\*1\.83[^;]+\*smoothstep\(0\.,\.12,pool\)/);
});

test('Unresolved radial waves retain a moving glint without alternating full-strength normals',()=>{
  const impact = radialImpact();
  const sweep = aa=>{
    let energy=0,light=0,peak=0;
    for (let j=1;j<100;j++) {
      const r = j*.002;
      let last=0;
      for (let k=0;k<120;k++) {
        const [slope,glint]=impact(.65*k/120,r,aa,1,{y:.82},{z:.94});
        energy+=(slope-last)**2;
        light+=r*glint;
        peak=Math.max(peak,Math.abs(slope));
        last=slope;
      }
    }
    return {energy,light,peak};
  };
  const close=sweep(.01),wide=sweep(.08);
  assert.ok(close.peak>.35 && wide.peak>.04);
  assert.ok(wide.light>close.light*.6);
  assert.ok(wide.energy<.1*close.energy);
});
