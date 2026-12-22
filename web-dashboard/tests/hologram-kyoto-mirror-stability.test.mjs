import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import * as THREE from 'three';
import { alley } from '../hologram/worlds/alley.js';
import { plaza } from '../hologram/worlds/rain.js';
import { mirrorSampler } from '../hologram/worlds/mirror.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';

const kyotoRoot=new THREE.Group();
alley({root:kyotoRoot,style:'cinematic',phase:{time:{value:0}},exhibit:{items:[]},prepareView(){}},[]);
const skylineKit={root:new THREE.Group(),phase:{time:{value:0},closeup:0},animate(){}};
plaza(skylineKit,[],{});
after(()=>{
  const resources=new Set();
  for(const root of [kyotoRoot,skylineKit.root])for(const mesh of root.children){
    resources.add(mesh.geometry);
    resources.add(mesh.material);
    if(mesh.isInstancedMesh) resources.add(mesh);
  }
  for(const resource of resources)resource?.dispose?.();
});
const kyoto=kyotoRoot.getObjectByName('Rain polished flagstones').material;
const skyline=skylineKit.root.getObjectByName('Rain garden').material;
const targets=[[384,240],[640,400]];

const shape=mirrorSampler.match(/vec2 texel=1\.\/vec2\(textureSize\(planar,0\)\),side=step\(0\.,spread\)\*2\.-1\.;\s*vec2 rough=side\*\(max\(abs\(spread\),texel\)-\.5\*texel\),core=side\*vec2\(\.5,-\.5\)\*texel;\s*return \.25\*\(mirrorTap\(uv\+rough\)\+mirrorTap\(uv-rough\)\+mirrorTap\(uv\+core\)\+mirrorTap\(uv-core\)\);/);
assert.ok(shape,'The mirror is no longer reconstructed by one rough pair and one half-texel core pair');
const taps=(spread,size)=>{
  const side=spread.map(s=>s>=0?1:-1);
  const rough=spread.map((s,c)=>side[c]*(Math.max(Math.abs(s),1/size[c])-.5/size[c])*size[c]);
  const core=[.5*side[0],-.5*side[1]];
  return [rough,rough.map(v=>-v),core,core.map(v=>-v)];
};
function vec2Expression(source,...names){
  return Function(...names,'return c=>'+source
    .replace(/vec2\(([^(),]+),([^(),]+)\)/g,'[$1,$2][c]')
    .replace(/\babs\(/g,'Math.abs('));
}
const kyotoCall=kyoto.fragmentShader.match(/if\(valid>0\.\) image=mirrorImage\(q,([^;]+)\);/);
assert.ok(kyotoCall,'Wet paving no longer reads the mirror through the shared sampler');
const kyotoSpread=water=>{const at=vec2Expression(kyotoCall[1],'water')(water);return [at(0),at(1)];};
const skylineCall=skyline.fragmentShader.match(/vec4 picture = mirrorImage\(spec,([^;]+)\);/);
const skylineBlur=skyline.fragmentShader.match(/float blur = ([^;]+);/);
assert.ok(skylineCall&&skylineBlur,'The rain garden no longer reads the mirror through the shared sampler');
const skylineSpread=(water,bump)=>{
  const blur=Function('water','bumps','return '+skylineBlur[1].replace(/\babs\(/g,'Math.abs('))(water,{y:bump});
  const at=vec2Expression(skylineCall[1],'blur')(blur);
  return [at(0),at(1)];
};

function bilinear(row,x){
  const t=Math.min(row.length-1,Math.max(0,x-.5)),i=Math.floor(t),f=t-i;
  return row[i]*(1-f)+row[Math.min(row.length-1,i+1)]*f;
}
const reconstruct=(row,x,c,points)=>.25*points.reduce((sum,p)=>sum+bilinear(row,x+p[c]),0);
function lit(texels,left,width){
  const row=new Float64Array(texels);
  for(let i=0;i<texels;i++) row[i]=Math.max(0,Math.min(i+1,left+width)-Math.max(i,left));
  return row;
}
const ripple=(j,phase,amplitude)=>amplitude*Math.sin(.37*j+phase)*Math.cos(.11*j-.5*phase);
function reflection({c,size,points,height,shift,phase,amplitude,magnify}){
  const row=lit(size[c],40+shift,height);
  const out=[];
  for(let j=0;j<Math.ceil(24*magnify);j++) out.push(reconstruct(row,34+j/magnify+ripple(j,phase,amplitude),c,points));
  return out;
}
function largestPop(frames){
  let pop=0;
  for(let k=1;k<frames.length;k++) for(let j=0;j<frames[k].length;j++) pop=Math.max(pop,Math.abs(frames[k][j]-frames[k-1][j]));
  return pop;
}
const surfaces=[
  ['Kyoto',[.6,.8,.87,.95,1].map(water=>[water,kyotoSpread(water)])],
  ['Skyline',[.6,.8,1].flatMap(water=>[0,.25,.5].map(bump=>[water,skylineSpread(water,bump)]))],
];

test('A sub-texel head move never pops a reflected window edge by more than half its light, at 60% and 100% mirror quality',()=>{
  for(const [name,cases] of surfaces)for(const size of targets)for(const [water,spread] of cases){
    const points=taps(spread,size);
    for(const c of [0,1])for(const height of [1,1.6,3.2,7])for(const magnify of [1,3])for(const amplitude of [0,1.5]){
      const pop=largestPop(Array.from({length:129},(_,k)=>reflection({c,size,points,height,magnify,amplitude,shift:k/64,phase:.8})));
      assert.ok(pop<=.5+1e-9,`${name} camera pop ${pop.toFixed(3)} at water ${water}, axis ${c}, target ${size}, window ${height} texels`);
    }
  }
});

test('Frozen camera with moving rain slides the reflection continuously',()=>{
  for(const [name,cases] of surfaces)for(const size of targets)for(const [water,spread] of cases){
    const points=taps(spread,size);
    for(const c of [0,1])for(const height of [1,3.2]){
      const pop=largestPop(Array.from({length:257},(_,k)=>reflection({c,size,points,height,magnify:3,amplitude:1.5,shift:.3,phase:k*Math.PI/128})));
      assert.ok(pop<.06,`${name} time-only pop ${pop.toFixed(3)} at water ${water}`);
    }
  }
});

test('A lit window narrower than a mirror texel keeps one peak and one energy wherever it falls between texels',()=>{
  const sharp=[['Kyoto',[.87,.95,1].map(water=>[water,kyotoSpread(water)])],['Skyline',[.8,1].flatMap(water=>[0,.25].map(bump=>[water,skylineSpread(water,bump)]))]];
  let checked=0;
  for(const [name,cases] of sharp)for(const size of [targets[0]])for(const [water,spread] of cases){
    const points=taps(spread,size);
    for(const c of [0,1])for(const width of [.1,.25,.35,.5,.7,1]){
      let low=Infinity,high=0,least=Infinity,most=0;
      for(let k=0;k<=128;k++){
        const row=lit(40,18.2+k/64,width);
        let peak=0,energy=0;
        for(let x=12;x<=28;x+=1/32){const v=reconstruct(row,x,c,points);peak=Math.max(peak,v);energy+=v/32;}
        low=Math.min(low,peak);high=Math.max(high,peak);least=Math.min(least,energy);most=Math.max(most,energy);
      }
      assert.ok(high-low<=1e-9*high,`${name} peak breathes ${((1-low/high)*100).toFixed(1)}% at water ${water}, axis ${c}, window ${width} texels`);
      assert.ok(Math.abs(high-width/2)<=1e-9,`${name} peak ${high} is not half the window coverage`);
      assert.ok(most-least<=1e-9&&Math.abs(most-width)<=1e-9,`${name} reflected energy ${least}..${most} differs from window ${width}`);
      checked++;
    }
  }
  assert.equal(checked,2*(3+4)*6);
});

test('Tap spread is at least one mirror texel on both axes and keeps the original roughness wherever that already reached a texel',()=>{
  for(const size of targets)for(const c of [0,1])for(let w=0;w<=100;w++){
    const water=w/100,spread=kyotoSpread(water),points=taps(spread,size);
    const pair=Math.abs(points[0][c]-points[1][c]),core=Math.abs(points[2][c]-points[3][c]);
    assert.equal(core,1);
    assert.ok(pair>=1-1e-12,`rough pair ${pair.toFixed(3)} texels at water ${water}`);
    const original=[.0036,.014][c]*(1.32-1.18*water)*size[c];
    if(original>=1) assert.ok(Math.abs(pair+1-2*original)<1e-9,`rough pair ${pair} no longer spans the original ${original} texel spacing`);
  }
  const wet=kyotoSpread(1),dry=kyotoSpread(0);
  for(const c of [0,1]) assert.ok(Math.abs(dry[c])>Math.abs(wet[c]));
  const slant=skylineSpread(1,.25);
  assert.ok(slant[0]<0&&slant[1]>0,'The rain garden blur lost its original slant');
});

test('Reflections are never blurrier than the earlier tent at the same spacing, wet stays crisper than dry, and a lit window keeps its full brightness',()=>{
  const rise=(points,texels,c)=>{
    const row=lit(texels,40,texels);
    let lo=0,hi=0;
    for(let x=30;x<50;x+=1/256){
      const v=reconstruct(row,x,c,points);
      if(v<.1) lo=x;
      if(v<.9) hi=x;
    }
    return hi-lo;
  };
  const tentRise=(texels,b)=>{
    const row=lit(texels,40,texels);
    let lo=0,hi=0;
    for(let x=30;x<50;x+=1/256){
      const v=.5*bilinear(row,x)+.25*(bilinear(row,x+b)+bilinear(row,x-b));
      if(v<.1) lo=x;
      if(v<.9) hi=x;
    }
    return hi-lo;
  };
  for(const size of targets)for(const c of [0,1]){
    for(let w=0;w<=20;w++){
      const water=w/20,b=Math.max(kyotoSpread(water)[c]*size[c],1);
      assert.ok(rise(taps(kyotoSpread(water),size),size[c],c)<=tentRise(size[c],b)+1e-9,`water ${water} edge is blurrier than the earlier tent`);
    }
    assert.ok(rise(taps(kyotoSpread(1),size),size[c],c)<rise(taps(kyotoSpread(0),size),size[c],c),'wet puddle edge is softer than dry stone');
    for(const [water,spread] of [...surfaces[0][1],...surfaces[1][1]]){
      const points=taps(spread,size),row=lit(size[c],40,8);
      assert.ok(Math.abs(reconstruct(row,44,c,points)-1)<=1e-12,`${water} dims a lit window`);
    }
  }
});

test('Both wet surfaces share one mirror sampler that flips only the Metal render target',()=>{
  for(const material of [kyoto,skyline]){
    assert.equal(material.fragmentShader.match(/vec4 mirrorImage\(/g)?.length,1);
    assert.equal(material.fragmentShader.match(/mirrorImage\(/g)?.length,2);
    assert.doesNotMatch(material.fragmentShader,/texture2D\(planar,|texture\(planar,/);
    const {frag}=shaderPair(material);
    assert.match(frag,/#ifdef AAC_METAL\s+uv\.y=1\.-uv\.y;\s+#endif/);
    assert.equal(frag.match(/textureLod\(planar,uv,0\.\)/g)?.length,1);
    assert.doesNotMatch(frag,/aacMirror\(/);
  }
});
