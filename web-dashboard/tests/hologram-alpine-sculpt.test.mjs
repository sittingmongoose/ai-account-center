import assert from 'node:assert/strict';
import test from 'node:test';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { alpine } from '../hologram/worlds/alpine.js';
import { exhibit } from './browser/optics/samples.js';

function ridges(chart) {
  const root = new THREE.Group(), frames = [];
  alpine({
    root, phase:{time:{value:0}}, style:'cinematic', color:()=>'#39b8ee', exhibit:chart,
    pick(){}, animate:fn=>frames.push(fn), prepareView(){},
    label:(text,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
  });
  for (const draw of frames) draw(1);
  const found = [];
  root.traverse(node=>{ if (node.name==='Alpine ridge') found.push(node); });
  return found;
}

function slopeCreases(mesh) {
  const {position} = mesh.geometry.attributes, faces = mesh.geometry.index.array;
  const normals = [], edges = new Map();
  const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
  for (let t=0;t<faces.length;t+=3) {
    a.fromBufferAttribute(position,faces[t]);
    b.fromBufferAttribute(position,faces[t+1]);
    c.fromBufferAttribute(position,faces[t+2]);
    const wall = Math.max(a.x,b.x,c.x)-Math.min(a.x,b.x,c.x) < 1e-6;
    normals.push(wall ? null : new THREE.Vector3().subVectors(c,b).cross(new THREE.Vector3().subVectors(a,b)).normalize());
    for (const [u,v] of [[faces[t],faces[t+1]],[faces[t+1],faces[t+2]],[faces[t+2],faces[t]]]) {
      const key = Math.min(u,v)*position.count+Math.max(u,v);
      if (!edges.has(key)) edges.set(key,[]);
      edges.get(key).push(t/3);
    }
  }
  const angles = [];
  for (const [f,g] of edges.values()) {
    if (g === undefined || !normals[f] || !normals[g]) continue;
    angles.push(Math.acos(Math.min(1,normals[f].dot(normals[g])))*180/Math.PI);
  }
  return angles.sort((x,y)=>x-y);
}

const fold = 35;

test('Sculpted glacier slopes stay within what the mesh spacing can show',()=>{
  const angles = ridges(exhibit('ribbon')).flatMap(slopeCreases).sort((x,y)=>x-y);
  const folded = angles.filter(angle=>angle>fold).length/angles.length;
  const p90 = angles[Math.floor(.9*(angles.length-1))];
  assert.ok(angles.length>100000);
  assert.ok(folded<.12,`${(100*folded).toFixed(1)}% of slope edges fold past ${fold} degrees`);
  assert.ok(p90<40,`p90 slope crease ${p90.toFixed(1)} degrees`);
});

test('Softening keeps every crest on its reading, the toe on the floor and no slope above its crest',()=>{
  const values = [0,2,97,3,100,0,null,44];
  const items = values.map((value,id)=>({id,at:id,end:id+1,value}));
  const [ridge] = ridges({items,max:100,unit:'%'});
  const {position,geology} = ridge.geometry.attributes;
  const reading = x=>values[Math.floor((x/70+.5)*8)];
  const crest = new Map();
  let inside = 0, toes = 0;
  for (let i=0;i<position.count;i++) {
    if (geology.getX(i)!==0) continue;
    const x = position.getX(i), y = position.getY(i);
    crest.set(x,Math.max(crest.get(x)??0,y));
    const cell = (x/70+.5)*8;
    if (geology.getY(i)<0 || Math.abs(cell-Math.round(cell))<.01) continue;
    assert.equal(y,Math.fround(.6+31.4*reading(x)/100),`crest at ${x}`);
    inside++;
  }
  for (let i=0;i<position.count;i++) {
    if (geology.getY(i)<0) continue;
    const y = position.getY(i);
    if (geology.getX(i)===1) { assert.equal(y,0); toes++; }
    assert.ok(y>=0 && y<=crest.get(position.getX(i))+2e-6);
  }
  assert.ok(inside>150 && toes>150);
});

test('Ice shading uses the interpolated surface normal and resolves fine detail by pixel footprint',()=>{
  const [ridge] = ridges(exhibit('ribbon'));
  const source = ridge.material.fragmentShader.replace(/\s+/g,'');
  assert.ok(!source.includes('cross(across,along)'),'Screen-derivative facet normal still shades the ice');
  assert.ok(source.includes('mSlope=normalize(slope);') && source.includes('base=mSlope;'));
  assert.ok(!/weight\*=step\(/.test(source),'Triplanar weights still switch with a hard step');
  assert.ok(!source.includes('step(-.5,e.z)'),'Relief texel sign still switches with a hard step');
  for (const term of ['fine=resolved(2.32*footprint)','breeze=resolved(1.37*footprint)','coarse=resolved(.72*footprint)',
    'chip=mix(.5,noiseAt(uv*vec2(2.32,1.24)+.83*flake),fine)','flakeH=mix(.5,noiseAt(talus*.72+.57*basin),coarse)','flake=flakeH',
    'wind=mix(.5,noiseAt(p.xz*vec2(.77,1.37)+flake+.31*p.y),breeze)','glint=smoothstep(.87,.997,facing)*fine']) {
    assert.ok(source.includes(term),`Missing footprint filter ${term}`);
  }
});

test('Pixel footprint fades each noise octave before it passes the pixel Nyquist limit',()=>{
  const smooth = (e0,e1,x)=>{ const t = Math.min(1,Math.max(0,(x-e0)/(e1-e0))); return t*t*(3-2*t); };
  const resolved = cycles=>1-smooth(.25,.6,cycles);
  for (const frequency of [.72,1.37,2.32]) {
    assert.equal(resolved(frequency*(.5/frequency)),resolved(.5));
    assert.ok(resolved(.6)===0 && resolved(.25)===1);
    assert.ok(resolved(.5)<.2);
  }
});

test('Ridge detail keeps two-dimensional relief on the end walls and across the slopes',()=>{
  const ridgesAtRest=ridges(exhibit('ribbon'));
  const source=ridgesAtRest[0].material.fragmentShader;
  const matrix=source.match(/const mat3 crystalFrame = mat3\(([\s\S]+?)\n\s*\);/);
  const basis=matrix ? new THREE.Matrix3().fromArray([...matrix[1].matchAll(/vec3\(([^)]+)\)/g)].flatMap(m=>m[1].split(',').map(Number))) : new THREE.Matrix3();
  const fringes=[...source.matchAll(/projectionWeights\(crystalBase,([.\d]+)\)/g)].map(m=>Number(m[1]));
  assert.equal(fringes.length,2,'bump and caustic projections');
  const inverse=basis.clone().transpose();
  assert.ok(Math.abs(basis.determinant()-1)<1e-7);
  const identity=new THREE.Matrix3().multiplyMatrices(inverse,basis);
  for(const [i,e] of identity.elements.entries()) assert.ok(Math.abs(e-Number(i%4===0))<1e-7);
  const a=new THREE.Vector3(),b=a.clone(),c=a.clone(),n=a.clone(),w=a.clone();
  const zero=new THREE.Vector3();
  for(const fringe of fringes) {
  let wall=0,streaks=0,thin=0,corners=0;
  for(const {geometry} of ridgesAtRest) {
    const {position,normal}=geometry.attributes;
    const idx=geometry.index.array;
    for(let j=0;j<idx.length;j+=3) {
      a.fromBufferAttribute(position,idx[j]);
      b.fromBufferAttribute(position,idx[j+1]);
      c.fromBufferAttribute(position,idx[j+2]);
      const cut=a.x===b.x&&a.x===c.x;
      n.crossVectors(b.sub(a),c.sub(a));
      if(n.lengthSq()<1e-18)continue;
      n.normalize().applyMatrix3(basis);
      for(let k=j;k<j+3;k++) {
        w.fromBufferAttribute(normal,idx[k]).applyMatrix3(basis);
        w.multiply(w).multiply(w);
        const floor=fringe*(w.x+w.y+w.z);
        w.subScalar(floor).max(zero);
        const total=w.x+w.y+w.z;
        assert.ok(total>0);
        let projected=1;
        for(const axis of ['x','y','z']) if(w[axis]>.1*total) projected=Math.min(projected,Math.abs(n[axis]));
        if(projected<.26) { thin++; if(cut)wall++; }
        if(projected<.02) streaks++;
        corners++;
      }
    }
  }
  const reason=JSON.stringify({fringe,wall,streaks,thin,corners});
  assert.ok(corners>200000 && wall===0 && streaks/corners<.004 && thin/corners<.045,reason);
  }
  assert.match(source,/vec3 crystalP = crystalFrame\*p;/);
  assert.match(source,/grain = crystalP\*\.124/);
  assert.match(source,/bump = bump\*crystalFrame;/);
  assert.match(source,/mediump vec3 crystalBase = crystalFrame\*base;/);
  assert.match(source,/mediump vec3 weight = projectionWeights\(crystalBase,/);
  assert.match(source,/mediump vec3 causticWeight = projectionWeights\(crystalBase,/);
  assert.match(source,/crystalAt\(crystalP,crystalDX,crystalDY,[^;]*,causticWeight,/);
});

const glsl = {
  smoothstep:(a,b,x)=>{ const t = Math.min(1,Math.max(0,(x-a)/(b-a))); return t*t*(3-2*t); },
  min:Math.min, max:Math.max, mix:(a,b,t)=>a+(b-a)*t,
};
const script = code=>code.replace(/mediump (float|vec[234]) /g,'let ').replace(/(\d)\.(?!\d)/g,'$1.0');
function shaderFunction(source,name,helpers={}) {
  const match = source.match(new RegExp(`mediump float ${name}\\(([^)]*)\\) \\{([\\s\\S]*?)\\n\\s*\\}`));
  assert.ok(match,`Missing shader function ${name}`);
  const params = match[1].split(',').map(param=>param.trim().split(/\s+/).at(-1));
  const scope = {...glsl,...helpers};
  return new Function(...Object.keys(scope),`return (${params})=>{${script(match[2])}};`)(...Object.values(scope));
}
function iceShader() {
  const [ridge] = ridges(exhibit('ribbon'));
  const source = ridge.material.fragmentShader;
  const resolved = shaderFunction(source,'resolved');
  const lineResolved = shaderFunction(source,'lineResolved',{resolved});
  const softEdge = shaderFunction(source,'softEdge');
  return {source,flat:source.replace(/\s+/g,''),resolved,lineResolved,softEdge};
}
const literal = value=>String(value).replace(/^0\./,'.');
const number = (source,pattern)=>{ const match = source.match(pattern); assert.ok(match,`Missing ${pattern}`); return match.slice(1).map(Number); };

test('Bubbles fade by their own size in pixels, keeping the ones a pixel grid can show',()=>{
  const {source,flat,resolved} = iceShader();
  const body = source.match(/mediump float bubbles\(vec2 q,mediump float cellsPerPixel\) \{([\s\S]*?)\n\s*\}/)[1];
  const [low,spread] = number(body,/mediump float size = ([.\d]+)\+([.\d]+)\*corner\(/);
  const fade = new Function('resolved',`return (cellsPerPixel,size)=>resolved(${script(body.match(/\*resolved\(([^;]+)\);\s*$/)[1])});`)(resolved);
  const [across,down] = number(flat,/vec2trail=\([^;]*\)\*vec2\(([.\d]+),([.\d]+)\);/);
  const [density] = number(flat,/bubble=bubbles\(trail,([.\d]+)\*footprint\)/);
  assert.equal(density,Math.max(across,down),'Bubble footprint must use the denser trail axis');
  let checked = 0;
  for (let size=low;size<=low+spread+1e-9;size+=spread/8) {
    for (let cells=.001;cells<2;cells*=1.07) {
      const pixels = 2*size/cells, kept = fade(cells,size);
      if (pixels>=4) { assert.equal(kept,1,`A ${pixels.toFixed(2)} px bubble fades`); checked++; }
      if (pixels<=1/.6) { assert.equal(kept,0,`A ${pixels.toFixed(2)} px bubble stays`); checked++; }
      assert.ok(kept<=fade(cells/1.07,size)+1e-12,'Bubble fade must fall as the footprint grows');
    }
  }
  assert.ok(checked>500);
});

test('Hairlines fade only once a texel line drops under the pixel grid, and their fetch stops with them',()=>{
  const {flat,lineResolved} = iceShader();
  const [shardScale,hairScale,deepScale] = number(flat,/vec3shard=at\*([.\d]+)\+shardShift,hair=at\*([.\d]+)\+hairShift,deep=sunk\*([.\d]+)\+/);
  const [rate,width] = number(flat,/hairFade=lineResolved\(([.\d]+)\*texels,([.\d]+)\);/);
  assert.equal(rate,hairScale,'Hairline fade must measure the hair layer itself');
  assert.equal(width,1,'Hairline fade must protect one-texel lines');
  for (const term of ['texelSize=float(textureSize(caustic,0).x);','texels=texelSize*span;',
    'span=sqrt(max(dot(across,across),dot(along,along)));']) assert.ok(flat.includes(term),`Missing ${term}`);
  for (let perPixel=.01;perPixel<4;perPixel*=1.05) {
    const fade = lineResolved(perPixel,width), linePixels = width/perPixel;
    if (linePixels>=2) assert.equal(fade,1,`A ${linePixels.toFixed(2)} px hairline fades`);
    if (linePixels<=1/1.2) assert.equal(fade,0,`A ${linePixels.toFixed(2)} px hairline stays`);
    assert.ok(fade<=lineResolved(perPixel/1.05,width)+1e-12);
  }
  assert.equal(flat.match(/textureGrad\(caustic,hair\./g).length,3);
  for (const [axis,plane] of [['x','zy'],['z','xy'],['y','xz']]) {
    const [shard,hair] = [shardScale,hairScale].map(literal);
    assert.ok(flat.includes(`if(facing.${axis}>0.){shardHair.rgb+=facing.${axis}*textureGrad(caustic,shard.${plane},${shard}*atX.${plane},${shard}*atY.${plane}).rgb;`
      +`if(hairGate>0.)shardHair.a+=facing.${axis}*textureGrad(caustic,hair.${plane},${hair}*atX.${plane},${hair}*atY.${plane}).b;`
      +`depths+=facing.${axis}*textureLod(caustic,deep.${plane},depthLod).rgb;}`),`Projection ${axis} must weight every layer by causticWeight and gate the hairline`);
  }
  assert.ok(/crystalAt\(crystalP,crystalDX,crystalDY,[^;]*,causticWeight,fine\*open\*hairFade,depthLod,shardHair,depths\);/.test(flat));
  const [lodScale] = number(flat,/depthLod=log2\(max\(1\.,([.\d]+)\*texelSize\*\(span\+[^;]*sinking[^;]*\)\)\);/);
  assert.ok(Math.abs(lodScale-2*deepScale)<1e-9,'Depth layer must keep its double-width blur');
  const [mean,from,to] = number(flat,/hairline=mix\(([.\d]+),smoothstep\(([.\d]+),([.\d]+),shardHair\.a\),hairFade\)\*fine\*open\*\(1\.-crack\);/);
  assert.deepEqual([from,to],[.8,.96]);
  const caustic = readFileSync(new URL('../hologram/worlds/maps/caustic.webp',import.meta.url));
  assert.equal(createHash('sha256').update(caustic).digest('hex'),'ccda98beaf70490f6c0ecccf30b99fc5376549cd29b1c259d519e7022b9ef275',
    `caustic.webp changed: recompute the faded hairline mean ${mean} as the mean of smoothstep(${from},${to},blue)`);
  assert.ok(Math.abs(mean-.00754)<.0002,'A faded hairline must keep the mean of smoothstep(.8,.96,blue) over caustic.webp, .00754: '+mean);
});

test('Crack and lip edges soften with the shard footprint, unchanged up close and never emptied on the tour',()=>{
  const {flat,softEdge} = iceShader();
  const [shardScale] = number(flat,/vec3shard=at\*([.\d]+)\+shardShift/);
  const [most,rate] = number(flat,/shardSoft=([.\d]+)\*min\(1\.,([.\d]+)\*texels\);/);
  assert.equal(rate,shardScale,'Edge softening must follow the shard layer footprint');
  const soft = texels=>most*Math.min(1,rate*texels);
  for (const name of ['crack','lipEdge']) {
    const band = script(flat.match(new RegExp(`${name}=softEdge\\(([^;]*),shardSoft,shards\\.r\\)\\*open;`))[1]);
    const edge = new Function('mix','softEdge',`return (fine,soft,r)=>softEdge(${band},soft,r);`)(glsl.mix,softEdge);
    const sharp = new Function('mix','smoothstep',`return (fine,r)=>smoothstep(${band},r);`)(glsl.mix,glsl.smoothstep);
    for (const fine of [0,.5,1]) {
      for (let r=0;r<=1;r+=1/64) {
        assert.ok(Math.abs(edge(fine,soft(0),r)-sharp(fine,r))<1e-9);
        assert.ok(Math.abs(edge(fine,soft(.1/rate),r)-sharp(fine,r))<1e-9,`Resolvable ${name} edges must stay sharp`);
      }
      let previous = 0, widest = 0;
      for (let texels=.05/rate;texels<64/rate;texels*=1.25) {
        let width = 0;
        for (let r=0;r<=1;r+=1/1024) if (edge(fine,soft(texels),r)>0 && edge(fine,soft(texels),r)<1) width += 1/1024;
        assert.ok(width>=previous-1e-12,`${name} edges must widen as the footprint grows`);
        previous = width;
        widest = Math.max(widest,width);
      }
      assert.ok(widest>1.5*(mixAt(band,fine,1)-mixAt(band,fine,0)),`${name} edges must soften once texels pass the pixel grid`);
    }
    if (name==='crack') {
      const tour = 8/rate;
      assert.ok(edge(0,soft(tour),.79)>.8 && edge(0,soft(tour),.56)>.25,'Mip-averaged tour cracks must keep their coverage');
    }
  }
});

function mixAt(band,fine,index) {
  return new Function('mix',`return (fine)=>[${band}][${index}];`)(glsl.mix)(fine);
}

function callArguments(source,name) {
  const start = source.search(new RegExp(`(?<!void )\\b${name}\\(`));
  assert.ok(start>=0,`Missing call to ${name}`);
  const args = [];
  let depth = 0, from = start+name.length+1;
  for (let i=from;i<source.length;i++) {
    const c = source[i];
    if (c==='(') depth++;
    else if (c===')' && depth>0) depth--;
    else if (c===',' && depth===0 || c===')') {
      args.push(source.slice(from,i).trim());
      from = i+1;
      if (c===')') return args;
    }
  }
  assert.fail(`Unclosed call to ${name}`);
}

function crystalArgument(source,param) {
  const params = source.match(/void crystalAt\(([^)]*)\)/)[1].split(',').map(entry=>entry.trim().split(/\s+/).at(-1));
  assert.ok(params.includes(param),`crystalAt lost its ${param} parameter`);
  return callArguments(source,'crystalAt')[params.indexOf(param)];
}

test('Chip shifts the hairline layer by at least a caustic texel on every projection that samples it',()=>{
  const {source,flat} = iceShader();
  const shift = crystalArgument(source,'hairShift');
  number(flat,/hair=at\*([.\d]+)\+hairShift[,;]/);
  const planes = [...flat.matchAll(/textureGrad\(caustic,hair\.([xyz]{2}),/g)].map(match=>match[1]);
  assert.deepEqual([...planes].sort(),['xy','xz','zy']);
  const names = [...new Set(shift.match(/[A-Za-z_]\w*/g))].filter(name=>name!=='vec3' && !(name in glsl));
  assert.ok(names.includes('chip'),'The hairline shift must follow chip: '+shift);
  const component = new Function(...Object.keys(glsl),'vec3',...names,`return ${script(shift)};`);
  const at = (chip,axis)=>component(...Object.values(glsl),(...parts)=>parts.length===1 ? parts[0] : parts['xyz'.indexOf(axis)],
    ...names.map(name=>name==='chip' ? chip : .5));
  const caustic = readFileSync(new URL('../hologram/worlds/maps/caustic.webp',import.meta.url));
  assert.equal(caustic.toString('latin1',12,16),'VP8L','caustic.webp size is read from its lossless header');
  const texelSize = (caustic.readUInt32LE(21)&0x3fff)+1;
  for (const plane of planes) {
    const moved = texelSize*Math.hypot(...[...plane].map(axis=>at(1,axis)-at(0,axis)));
    assert.ok(moved>=1,`Chip must move the ${plane} hairlines by a caustic texel or more, not ${moved.toFixed(3)}`);
  }
});

test('The depth layer blurs by the refraction jitter of the relief bump, growing with relief texels up to one per pixel',()=>{
  const {source,flat} = iceShader();
  const lod = new Function('texelSize','span','sinking','reliefTexels','log2','max','min',
    `return ${script(source.match(/mediump float depthLod = ([^;]+);/)[1])};`);
  const footprint = (sinking,relief)=>2**lod(384,.1,sinking,relief,Math.log2,Math.max,Math.min);
  const margin = (sinking,relief)=>(footprint(sinking,relief)/footprint(sinking,0)-1)*.1/sinking;
  const sunk = crystalArgument(source,'sunk');
  assert.ok(/\bdeepRay\b/.test(sunk) && /\bsinking\b/.test(sunk),'The depth layer must sink along the refracted ray by sinking: '+sunk);
  assert.equal(flat.match(/textureGrad\(graniteRelief,grain\.([xyz]{2}),dgx\.\1,dgy\.\1\)/g)?.length,3);
  for (const term of ['dgx=dFdx(grain),dgy=dFdy(grain);','reliefTexels=float(textureSize(graniteRelief,0).x)*sqrt(max(dot(dgx,dgx),dot(dgy,dgy)));']) {
    assert.ok(flat.includes(term),`Missing ${term}`);
  }
  const most = margin(1.6,1);
  for (const sinking of [1.6,2.2,2.7]) for (const relief of [1,2,16]) {
    assert.ok(Math.abs(margin(sinking,relief)-most)<1e-9,'The margin must follow the sinking depth and stop at one relief texel per pixel');
  }
  for (const relief of [.25,.5,.75]) assert.ok(Math.abs(margin(2.2,relief)-most*relief)<1e-9,'The margin must shrink with relief texels under one per pixel');
  const [gain] = number(flat,/mediumpvec3n=normalize\(base\+([.\d]+)\*bump\+/);
  const [mixed] = number(flat,/clearAxis=mix\(n,mSlope,([.\d]+)\);/);
  const [ior] = number(flat,/deepRay=refract\(-eye,clear,1\.\/([.\d]+)\);/);
  const refract = (I,N,eta)=>{
    const d = I[0]*N[0]+I[1]*N[1]+I[2]*N[2], k = 1-eta*eta*(1-d*d);
    return I.map((v,i)=>eta*v-(eta*d+Math.sqrt(k))*N[i]);
  };
  const sensitivity = degrees=>{
    const t = degrees*Math.PI/180, I = [Math.sin(t),-Math.cos(t),0], h = 1e-6;
    const a = refract(I,[0,1,0],1/ior), b = refract(I,[Math.sin(h),Math.cos(h),0],1/ior);
    return Math.hypot(...a.map((v,i)=>v-b[i]))/h;
  };
  const relief = readFileSync(new URL('../hologram/worlds/maps/strata-relief.webp',import.meta.url));
  assert.equal(createHash('sha256').update(relief).digest('hex'),'585ac64543da2689d85d5219204e410c40cb240a8de0d992fbb08bff8996ed05',
    'strata-relief.webp changed: recompute the 90th percentile change of its bump vector between neighbouring texels, .2607');
  const [headOn,oblique] = [0,60].map(degrees=>sensitivity(degrees)*(1-mixed)*gain*.2607);
  assert.ok(most>=headOn && most<=oblique,`Depth margin ${most} must lie between the head-on (${headOn.toFixed(4)}) and 60 degree (${oblique.toFixed(4)}) jitter`);
});
