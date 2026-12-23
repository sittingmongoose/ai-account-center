import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import * as THREE from 'three';
import { alley } from '../hologram/worlds/alley.js';
import { gardenLight, lighting, pavingLight } from '../hologram/worlds/kyoto-light.js';
import { strike } from '../hologram/worlds/kyoto-rain.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';

const root=new THREE.Group();
alley({root,style:'cinematic',phase:{time:{value:0}},exhibit:{items:[]},prepareView(){}},[]);
after(()=>{
  const resources=new Set();
  for(const mesh of root.children){
    resources.add(mesh.geometry);
    resources.add(mesh.material);
    if(mesh.isInstancedMesh) resources.add(mesh);
  }
  for(const resource of resources)resource.dispose();
});
const ground=root.getObjectByName('Rain polished flagstones').material;
const shader=ground.fragmentShader;
const smoothstep=(a,b,x)=>{
  const t=Math.max(0,Math.min(1,(x-a)/(b-a)));
  return t*t*(3-2*t);
};
const {fround:f,floor}=Math;

test('Kyoto shadow gather covers the same four texels as nearest sampling, including the clamped borders',()=>{
  const shadow=ground.uniforms.shadowHeights.value;
  const {width,height}=shadow.image;
  assert.equal(shadow.generateMipmaps,false);
  assert.equal(shadow.magFilter,THREE.NearestFilter);
  assert.equal(shadow.minFilter,THREE.NearestFilter);
  assert.equal(shadow.wrapS,THREE.ClampToEdgeWrapping);
  assert.equal(shadow.wrapT,THREE.ClampToEdgeWrapping);
  assert.ok(lighting===pavingLight,'Buildings and leaves still use four separate Metal shadow samples');
  for(const name of ['Machiya and shoji','Autumn maples','Fallen and drifting momiji','Rain polished flagstones']){
    assert.ok(root.getObjectByName(name).material.fragmentShader.includes(lighting),name);
  }
  assert.ok(lighting.includes('textureGather(shadowHeights,(floor(uv-.5)+1.)/size)'));
  const order=lighting.match(/textureGather\(shadowHeights,.*\)\.([xyzw]{4})\*63\.75/)[1];
  const taps=Array.from(lighting.matchAll(/textureLod\(shadowHeights,([^;]+?),0\.\)\.r/g),m=>m[1]);
  assert.deepEqual(taps,['t','t+vec2(d.x,0.)','t+vec2(0.,d.y)','t+d']);
  assert.ok(lighting.includes('vec2 t=(floor(uv-.5)+.5)/size;'));
  assert.ok(lighting.includes('vec2 d=1./size;'));
  assert.ok(lighting.includes('vec2 size=vec2('+width+'.,'+height+'.);'));
  const clamp=(i,n)=>Math.max(0,Math.min(n-1,i));
  function offsets(n){
    const d=f(1/n);
    return Array.from({length:n+1},(_,j)=>{
      const i=j-1,t=f((i+.5)/n),center=f((i+1)/n);
      const nearest=[t,f(t+d)].map(u=>clamp(floor(u*n),n));
      const start=floor(center*n-.5);
      assert.ok(Math.abs(center*n-(i+1))<.001);
      return {nearest,block:[clamp(start,n),clamp(start+1,n)]};
    });
  }
  const cols=offsets(width),rows=offsets(height);
  for(const {nearest:[x,u],block:[a,b]} of cols)for(const {nearest:[y,v],block:[c,d]} of rows){
    const gather={x:a+width*d,y:b+width*d,z:b+width*c,w:a+width*c};
    const expected=[x+width*y,u+width*y,x+width*v,u+width*v];
    for(let i=0;i<4;i++)assert.equal(gather[order[i]],expected[i]);
  }
});

test('The shadow atlas bypass starts where the edge weight vanishes',()=>{
  const guard=lighting.match(/if\(([^)]+)\) return 1\.;/);
  assert.ok(guard && guard.index<lighting.indexOf('textureGather'),'No shadow support guard before sampling');
  assert.ok(lighting.includes('vec2 edge=min(uv,size-uv);'));
  assert.ok(lighting.includes('float border=min(edge.x,edge.y);'));
  assert.ok(lighting.includes('1.-smoothstep(0.,4.,border)*mix('));
  const bypass=Function('border','return '+guard[1]);
  for(const border of [-10,-.5,0,1e-7,.5,1,4,20]){
    assert.equal(bypass(border),smoothstep(0,4,border)===0);
  }
});

test('Only the cross channel requests a second current, with derivatives of its displaced coordinates',()=>{
  const section=shader.match(/float gutter=lanes.x\+lanes.y;([^]*?)float depression=/)[1];
  const sample=Function('lanes','fleck','mix','const p={yx:0},along=0,across=0,dx={xy:0,zw:0},dy={xy:0,zw:0},frequency=0,drift=0,clock=0,chips={xy:0},vec2=()=>0;{'+
    section.replaceAll('vec2 ','let ')+'return flow;}');
  for(const y of [0,1e-7,.19,.75,1]){
    let taps=0;
    const flow=sample({y},()=>{taps++;return {rg:.84,gr:.13};},(a,b,t)=>a*(1-t)+b*t);
    assert.equal(taps,1+Number(y>0),'Unneeded cross-current sample at weight '+y);
    assert.equal(flow,.84*(1-y)+.13*y-.5);
  }
  assert.ok(shader.includes('vec2 drift=.31*chips.xy-vec2(0.,clock*1.25);'));
  const frequencies=shader.match(/vec2 frequency=vec2\(([\d.]+),([\d.]+)\);/).slice(1).map(Number);
  assert.deepEqual(frequencies,[1.14,.41]);
  assert.ok(shader.includes('vec2 along=p*frequency+drift,across=p.yx*frequency+drift;'));
  const derivatives=shader.indexOf('vec4 dx=dFdx(vec4(along,across)),dy=dFdy(vec4(along,across));');
  assert.ok(derivatives>=0&&derivatives<shader.indexOf('if(lanes.y>0.)'));
  assert.ok(shader.includes('fleck(along,dx.xy,dy.xy).rg'));
  assert.ok(shader.includes('fleck(across,dx.zw,dy.zw).gr'));
  assert.ok(shader.includes('textureGrad(relief,p/128.,dx/128.,dy/128.)'));
  const texture=ground.uniforms.relief.value;
  assert.equal(texture.generateMipmaps,true);
  assert.equal(texture.minFilter,THREE.LinearMipmapLinearFilter);
  assert.equal(texture.anisotropy,1);
  const inputs=[...frequencies.map(n=>[n,true]),[5.13,false]];
  for(const axis of [-1600,-19.125,0,13,1599.75])for(const [factor,drift] of inputs)for(const time of [0,6.2,58.75]){
    const p=(offset,displacement)=>f(f(f(axis+offset)*f(factor))+(drift?f(f(f(.31)*f(displacement))-f(time*1.25)):0));
    const quad=[p(0,-.2),p(.017,.39),p(-.039,.081),p(.001,-.21)];
    for(const [a,b] of [[0,1],[2,3],[0,2],[1,3]]){
      assert.equal(f(f(quad[b]-quad[a])/128),f(f(quad[b]/128)-f(quad[a]/128)));
    }
  }
});

test('Full paving fog exits color work only after all implicit gradients and before lighting, leaving depth and alpha intact',()=>{
  const gate=shader.match(/if\(([^)]+)\) return fog;/);
  assert.ok(gate,'Full fog still runs wet paving and lantern lighting');
  const guard=gate.index,skip=Function('haze','return '+gate[1]);
  const paving=shader.slice(shader.indexOf('vec3 wetPaving('),guard);
  assert.ok(paving.includes('float haze=smoothstep(49.,182.,range);'));
  assert.ok(paving.includes('vec4 swale=fleck(p*.091)-.5;'));
  assert.ok(paving.includes('vec3 fog=mix(vec3(.119,.158,.264),vec3(.184,.206,.302),.5+.32*swale.y);'));
  assert.ok(paving.includes('texture2D(stone,p*.031)'));
  const near=shader.slice(guard,shader.indexOf('void main()'));
  assert.doesNotMatch(near,/fwidth\(|dFd[xy]\(|texture2D\(/);
  assert.deepEqual(near.match(/fleck\([^)]+\)/g),['fleck(dust,dustX,dustY)','fleck(along,dx.xy,dy.xy)','fleck(across,dx.zw,dy.zw)']);
  assert.ok(paving.includes('vec2 dust=p*5.13,dustX=dFdx(dust),dustY=dFdy(dust);'));
  assert.ok(paving.includes('vec4 dx=dFdx(vec4(along,across)),dy=dFdy(vec4(along,across));'));
  assert.ok(paving.includes('texture2D(grain,p*.046)'));
  assert.ok(near.includes('vec4 bank=textureLod(court,courtUV(p),0.);'));
  const {map}=gardenLight();
  try{
    assert.equal(map.generateMipmaps,false);
    assert.equal(map.minFilter,THREE.LinearFilter);
    assert.equal(map.magFilter,THREE.LinearFilter);
  }finally{
    map.dispose();
  }
  assert.ok(near.includes('lights[i]')&&near.includes('return mix(c,fog,haze);'));
  assert.ok(shader.includes('gl_FragColor=vec4(c,1.-smoothstep(440.,860.,reach));'));
  assert.doesNotMatch(shader,/discard|gl_FragDepth/);
  assert.equal(ground.transparent,true);
  assert.equal(ground.depthWrite,true);
  for(const range of [0,49,181.9,182,183,1600]){
    const h=smoothstep(49,182,range),lit=13.5,fog=.219;
    assert.equal(skip(h)?fog:lit*(1-h)+fog*h,lit*(1-h)+fog*h);
    assert.equal(skip(h),range>=182);
  }
});

test('The single-level projector bypasses exactly zero weight without moving any HDR tap',()=>{
  const guard=shader.match(/if\(([^)]+)\) image=mirrorImage\(/);
  assert.ok(guard,'Out-of-projector fragments still sample all four mirror taps');
  const gate=guard.index,taps=Function('valid','return '+guard[1]);
  assert.ok(shader.slice(0,gate).includes('vec4 image=vec4(0.);'));
  assert.ok(shader.slice(0,gate).includes('q+=normal*vec2(.55,1.29);'));
  assert.ok(shader.includes('float valid=smoothstep(.001,.057,.5-max(abs(q.x-.5),abs(q.y-.5)))*step(.01,projected.w);'));
  const sample=shader.slice(gate,shader.indexOf('float grazing='));
  assert.ok(sample.includes('image=mirrorImage(q,vec2(.0036,.014)*(1.32-1.18*water));'));
  assert.ok(shader.includes('twilight*(1.-image.a*valid)+image.rgb*valid'));
  const {frag}=shaderPair(ground);
  assert.match(frag,/#ifdef AAC_METAL\s+uv\.y=1\.-uv\.y;\s+#endif/);
  assert.equal(frag.match(/textureLod\(planar,uv,0\.\)/g)?.length,1);
  assert.doesNotMatch(frag,/aacMirror\(/);
  for(const edge of [-.1,0,.001,.001001,.03,.057,.3])for(const w of [-1,.0099,.01,1]){
    const valid=smoothstep(.001,.057,edge)*Number(w>=.01);
    const combine=(rgb,a)=>.17*(1-a*valid)+rgb*valid;
    assert.equal(taps(valid)?combine(8,.47):combine(0,0),combine(8,.47));
    assert.equal(taps(valid),w>=.01&&edge>.001);
  }
});

test('A rain front outside support skips the oscillation but keeps its separate wake',()=>{
  const gate=strike.match(/if\((behind[^)]+)\)\{\s*float env=/);
  assert.ok(gate,'Zero wave envelope still computes exp, sin and cos');
  const oscillates=Function('behind','wl','return '+gate[1]);
  assert.ok(strike.includes('smoothstep(-wl*.45,wl*.12,behind)'));
  assert.match(strike,/wave=env[^;]*;\s*}\s*}\s*if\(wake>0\. && age<\.34\)/);
  for(const aa of [.014*.46,.014*.97,.43*.46,.43*.97]){
    const wl=.056+.9*aa;
    for(const behind of [-1,-wl*.45-1e-8,-wl*.45,-wl*.45+1e-8,0,.4]){
      const env=Math.exp(-Math.max(0,behind)/(wl*1.4))*smoothstep(-wl*.45,wl*.12,behind);
      assert.equal(oscillates(behind,wl),env>0);
    }
  }
});
