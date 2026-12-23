import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import * as THREE from 'three';
import { alley } from '../hologram/worlds/alley.js';
import { festival } from '../hologram/worlds/kyoto-court.js';
import { coveredLight, courtLight, lighting } from '../hologram/worlds/kyoto-light.js';
import { downpour, strike } from '../hologram/worlds/kyoto-rain.js';
import { artwork } from '../hologram/worlds/artwork.js';

const root=new THREE.Group();
const street=alley({root,style:'cinematic',phase:{time:{value:0}},exhibit:{items:[]},prepareView(){}},[]);
festival(street);
after(()=>{
  const resources=new Set();
  for(const mesh of root.children){
    resources.add(mesh.geometry);
    resources.add(mesh.material);
    if(mesh.isInstancedMesh) resources.add(mesh);
  }
  for(const resource of resources)resource.dispose();
});
const material=name=>root.getObjectByName(name).material;
const paving=material('Rain polished flagstones').fragmentShader;
const garden=material('Festival bridge garden').fragmentShader;
const smoothstep=(a,b,x)=>{
  const t=Math.max(0,Math.min(1,(x-a)/(b-a)));
  return t*t*(3-2*t);
};
const court=street.uniforms.court.value.image;
const texels=channel=>Array.from({length:court.width*court.height},(_,i)=>court.data[4*i+channel]/255);
const derivative=/fwidth\(|dFd[xy]\(|texture2D\(|texture\(/;
const calls=(source,name)=>source.match(new RegExp('\\b'+name+'\\(','g'))?.length??0;
const exposureBody=lighting.slice(lighting.indexOf('float exposure('));
const covered=coveredLight.match(/float coveredSky\(vec3 p,float cover\)\{([^}]*)\}/);
const coveredSky=exposure=>Function('min','exposure','p','cover',covered[1]).bind(null,Math.min,exposure);

test('Fully sheltered flagstones skip both rain strikes exactly where their weight is zero',()=>{
  const gate=paving.match(/float shelter=([^;]+);\s*if\(([^)]+)\)\{([^{}]*)\}\s*if\(p\.x>-34\./);
  assert.ok(gate,'Fully sheltered flagstones still run both rain strikes');
  const weight=Function('smoothstep','bank','return '+gate[1]).bind(null,smoothstep);
  const open=Function('shelter','return '+gate[2]);
  const block=gate[3];
  assert.equal(calls(block,'strike'),2);
  assert.equal(calls(paving,'strike'),1+calls(block,'strike'));
  assert.match(block,/hit\*=shelter;\s*$/);
  assert.ok(paving.slice(0,gate.index).includes('vec4 hit=vec4(0.),hr=vec4(0.);'));
  assert.doesNotMatch(artwork.heroRippleCalls,/\bhit\b/);
  assert.doesNotMatch(block+strike+downpour,derivative);
  let skipped=0;
  const shades=texels(0);
  for(const r of [...shades,0,.005,.0051,.1,.159999,.16,.1600001,1]){
    const w=weight({r});
    assert.equal(open(w),w>0,`bank.r=${r}`);
    for(const impact of [-2.5,0,.37,1e3]){
      const ungated=impact*(1-smoothstep(100,118,60))*w;
      assert.ok((open(w)?ungated:0)===ungated);
    }
  }
  for(const r of shades)skipped+=!open(weight({r}));
  assert.ok(skipped/shades.length>.2,`Only ${skipped} of ${shades.length} court texels skip the strikes`);
});

test('Covered flagstones and garden fetch sky exposure only where the cover leaves light',()=>{
  assert.ok(covered,'Missing coveredSky helper');
  assert.doesNotMatch(covered[1]+exposureBody,derivative);
  const cover=paving.match(/float sky=coveredSky\(point,([^;]+?)\),lift=/);
  assert.ok(cover,'Covered flagstones still fetch sky exposure');
  assert.equal(calls(paving,'exposure'),2);
  const shade=Function('smoothstep','bank','return '+cover[1]).bind(null,smoothstep);
  const obstruction=texels(1).map(g=>g*15.9375);
  let fetched=0,skipped=0;
  for(const light of [0,.31,.999,1]){
    const sky=coveredSky(()=>(fetched++,light));
    for(const g of [...texels(1),.35/15.9375,1.25/15.9375,1.2500001/15.9375,1]){
      const c=shade({g});
      const before=fetched;
      assert.ok(sky(null,c)===Math.min(light,c),`light=${light} cover=${c}`);
      assert.equal(fetched-before,c>0?1:0);
      skipped+=fetched===before;
    }
  }
  assert.ok(skipped/(4*obstruction.length)>.3,'Sheltered flagstones still fetch sky exposure');
  assert.ok(garden.includes('float sky=coveredSky(p,courtSky(p,1.)),pool=bank.a;'),'Garden still fetches sky exposure under full cover');
  assert.equal(calls(garden,'exposure'),2);
  assert.ok(garden.includes(courtLight)&&garden.includes(coveredLight));
  const reach=courtLight.match(/return (min\(sky,[^;]+);/);
  const courtSky=Function('min','smoothstep','p','sky','obstruction','return '+reach[1]).bind(null,Math.min,smoothstep);
  for(const light of [0,.42,1])for(const y of [-1,0,.2,.9,2,6])for(const o of [...obstruction,0,.35,1.25,15.9375]){
    let fetches=0;
    const exposed=coveredSky(()=>(fetches++,light))({y},courtSky({y},1,o));
    assert.ok(exposed===courtSky({y},light,o),`light=${light} y=${y} obstruction=${o}`);
    assert.equal(fetches,courtSky({y},1,o)>0?1:0);
  }
});

test('Architecture fetches sky exposure only for the surfaces whose colour reads it',()=>{
  const shader=material('Machiya and shoji').fragmentShader;
  const gate=shader.match(/float skyLight=1\.;\s*if\((.+?)\) skyLight=exposure\(p\);/);
  assert.ok(gate,'Paper, lanterns, brass and stone still fetch sky exposure');
  assert.equal(calls(shader,'exposure'),2);
  const open=Function('kind','return '+gate[1]);
  const main=shader.slice(shader.indexOf('void main(){'));
  const start=main.indexOf('if(kind<.5){'),branches=[];
  let at=start;
  while(at>=0){
    const head=main.slice(at).match(/^(?:\} else )?(?:if\(kind<([\d.]+)\))?\{/);
    let depth=1,i=at+head[0].length;
    while(depth)depth+=main[i]==='{'?1:main[i]==='}'?-1:0,i++;
    branches.push({limit:head[1]===undefined?Infinity:Number(head[1]),body:main.slice(at+head[0].length,i-1)});
    at=main.slice(i-1).startsWith('} else')?i-1:-1;
    if(at<0)assert.match(main.slice(i),/^\s*vec3 air=veil\(c,p\);/);
  }
  assert.equal(branches.length,8);
  const reads=body=>{
    if(/\bskyLight\b/.test(body))return true;
    const first=body.split(';').find(s=>/\bc\b/.test(s))??'';
    const write=first.match(/^\s*c=(?!=)(.*)$/s);
    return !write||/\bc\b/.test(write[1]);
  };
  const before=main.slice(0,start).split(/;|\{/).filter(s=>/\bskyLight\b/.test(s)).map(s=>s.trim());
  assert.deepEqual(before,['float skyLight=1.','if('+gate[1]+') skyLight=exposure(p)','if(kind<.5) skyLight*=1.-.72*temple','vec3 c=ink*(vec3(.11,.145,.225)+sky*(.14+.86*skyLight)*vec3(.59,.79,1.21))']);
  assert.doesNotMatch(main.slice(main.indexOf('vec3 air=veil(c,p);')),/\bskyLight\b/);
  const branch=kind=>branches.find(b=>kind<b.limit);
  const kinds=new Set();
  for(const mesh of root.children)if(mesh.material.fragmentShader===shader)for(const k of mesh.geometry.attributes.surface.array)kinds.add(k);
  assert.deepEqual([...kinds].sort(),[0,1,2,3,4,5,6,7]);
  const needed=[];
  for(const kind of [...kinds,...branches.flatMap(b=>Number.isFinite(b.limit)?[b.limit-1e-4,b.limit,b.limit+1e-4]:[])]){
    assert.equal(open(kind),reads(branch(kind).body),`surface ${kind}`);
    if(kinds.has(kind))needed.push(open(kind));
  }
  assert.ok(needed.includes(false)&&needed.includes(true));
  assert.doesNotMatch(exposureBody,derivative);
});
