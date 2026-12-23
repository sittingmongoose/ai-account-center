import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import {alley} from '../hologram/worlds/alley.js';

function lane(t) {
  const root=new THREE.Group();
  const time={value:0},lights=[new THREE.Vector3(0,1.4,1)];
  alley({root,style:'cinematic',phase:{time},exhibit:{items:lights},prepareView(){}},lights);
  t.after(()=>{
    const resources=new Set();
    for(const m of root.children) {
      resources.add(m.geometry);
      resources.add(m.material);
      if(m.isInstancedMesh) resources.add(m);
    }
    for(const r of resources) r.dispose();
  });
  return root.getObjectByName('Rain polished flagstones').material;
}

function smoothstep(a,b,x) {
  const f=Math.min(1,Math.max(0,(x-a)/(b-a)));
  return f*f*(3-2*f);
}

function channel(source,name,...args) {
  const rhs=source.match(new RegExp('float '+name+'\\s*=\\s*([^;]+)'))[1].replace('dot(local,tile.xz-.5)','(local[0]*(tile.x-.5)+local[1]*(tile.z-.5))');
  return Function('smoothstep','exp','max',...args,'return '+rhs).bind(null,smoothstep,Math.exp,Math.max);
}

test('Granite and wetness meet across a course even when the neighboring stone changes size',t=>{
  const s=lane(t).fragmentShader;
  const level=channel(s,'level','depression','tile','local','bevel','gutter','slab');
  const wet=channel(s,'water','aa','level');
  for(const aa of [.014,.06,.19,.43]) {
    const left={x:.8,y:.92,z:.07},right={x:.3,y:.22,z:.35};
    const seam=(sample,tile)=>wet(aa,level(-.154,tile,sample,1,0,0));
    assert.ok(Math.abs(seam([2,1.585],left)-seam([-1.5,-1.585],right))<1e-5,'Wetness jumps across the filled joint');
    assert.ok(wet(aa,level(.5,right,[1,.2],0,0,1))>.98);
    assert.equal(wet(aa,level(-.5,left,[1,.2],0,0,1)),0);
    assert.ok(level(0,left,[0,0],0,0,1)>level(0,right,[0,0],0,0,1));
  }
  assert.ok(s.includes('texture2D(stone,p*.031)'));
});

test('The first reflected front grows from the impact instead of flashing on the preceding frame',t=>{
  const s=lane(t).fragmentShader;
  const envelope=channel(s,'env','behind','wl','k','water','m','age');
  for(const life of [.34,.46,.68]) {
    const energy=age=>envelope(0,.075,1-age/life,1,1,age);
    assert.ok(energy(0)<1e-6,'Instantaneous water normal at time zero');
    assert.ok(energy(.0001)<.001);
    assert.ok(energy(.05)>.18);
    assert.equal(energy(life),0);
  }
  assert.match(s,/1\.-smoothstep\([\d.]+,88\.,range\)/);
  assert.match(s,/1\.-smoothstep\([\d.]+,118\.,range\)/);
});

test('A puddle ends in a soft waterline, at least half a millimeter wide on the folding phone',t=>{
  const {fragmentShader:s,uniforms}=lane(t);
  const {data,width,height}=uniforms.relief.value.image;
  assert.ok(new Set(data).size>100,'The stone relief is missing');
  const fleck=(x,y)=>{
    const u=x-.5,v=y-.5,i=Math.floor(u),j=Math.floor(v),fx=u-i,fy=v-j;
    const texel=(a,b,c)=>data[4*(((b%height+height)%height)*width+(a%width+width)%width)+c]/255;
    const [r,g,b]=[0,1,2].map(c=>(texel(i,j,c)*(1-fx)+texel(i+1,j,c)*fx)*(1-fy)+(texel(i,j+1,c)*(1-fx)+texel(i+1,j+1,c)*fx)*fy-.5);
    return {x:r,y:g,z:b};
  };
  const scale=name=>Number(s.match(new RegExp('vec4 '+name+'=fleck\\(p\\*([\\d.]+)'))[1]);
  const dust=Number(s.match(/vec2 dust=p\*([\d.]+)/)[1]);
  const depression=channel(s,'depression','swale','chips','sand','grit'),wet=channel(s,'water','aa','level');
  const water=(x,y)=>{
    const swale=fleck(x*scale('swale'),y*scale('swale'));
    const chips=fleck(x*scale('chips')+.43*swale.x,y*scale('chips')+.43*swale.y);
    return wet(.014,depression(swale,chips,fleck(x*dust,y*dust),{x:0}));
  };
  const pixel=1/24,least=10,steps=[];
  let puddles=0,count=0;
  for(let row=0;row<60;row++) for(let i=0,last=water(-28,row);i<1344;i++) {
    const next=water(-28+(i+1)*pixel,row*.93-20);
    if(i) steps.push(Math.abs(next-last));
    puddles+=next>.95;
    count++;
    last=next;
  }
  steps.sort((a,b)=>a-b);
  const sharpest=steps[Math.floor(.999*steps.length)];
  t.diagnostic(`sharpest waterline ${(1/sharpest).toFixed(1)} pixels, ${(100*puddles/count).toFixed(1)}% standing water`);
  assert.ok(puddles>.05*count,'The street has dried');
  assert.ok(sharpest<1/least,`The waterline is only ${(1/sharpest).toFixed(1)} pixels wide`);
});
