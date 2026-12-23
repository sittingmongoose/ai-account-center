import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, LinearFilter } from 'three';
import { snowfall } from '../hologram/worlds/snowfall.js';
import { contours } from '../hologram/worlds/snow-valley.js';
import { reliefFrame } from '../hologram/worlds/alpenglow.js';

const root = new Group();
snowfall({ root, phase:{time:{value:0}}, textures:{}, tick(){}, animate(){}, prepareView(){}, release(){} });
const field = root.getObjectByName('Snowfields');
const { fragmentShader, uniforms } = field.material;
const map = uniforms.valleyRelief.value;
const { left, near, texel, width, height } = reliefFrame;
const terrace = (x,z)=>z>10 && Math.max(Math.abs(x),z)<62;

function texelAt(i,j,channel) {
  const u = Math.min(width-1,Math.max(0,i)), v = Math.min(height-1,Math.max(0,j));
  return map.image.data[4*(v*width+u)+channel]/255;
}

function bilinear(u,v) {
  const x = u*width-.5, y = v*height-.5, i = Math.floor(x), j = Math.floor(y), fx = x-i, fy = y-j;
  return [0,1,2,3].map(c=>(texelAt(i,j,c)*(1-fx)+texelAt(i+1,j,c)*fx)*(1-fy)+(texelAt(i,j+1,c)*(1-fx)+texelAt(i+1,j+1,c)*fx)*fy);
}

const decode = new Function('v','buildup','return '+fragmentShader.match(/return ([^;]*buildup);\n\s*\}/)[1].replace(/v\.([xyz])/g,(_,c)=>`v[${'xyz'.indexOf(c)}]`));

function lookup(x,z,taps=bilinear) {
  const st = [(x-left)/texel-.5,(z-near)/texel-.5];
  const cell = st.map(Math.floor), f = st.map((s,k)=>s-cell[k]);
  const inner = f.map(t=>4-6*t*t+3*t*t*t), low = f.map((t,k)=>(1-t)**3+inner[k]), high = low.map(l=>6-l);
  const size = [width,height];
  const a = cell.map((c,k)=>(c-.5+inner[k]/low[k])/size[k]), b = cell.map((c,k)=>(c+1.5+f[k]**3/high[k])/size[k]);
  const sum = [0,0,0,0];
  for (const [u,wu] of [[a[0],low[0]],[b[0],high[0]]]) for (const [v,wv] of [[a[1],low[1]],[b[1],high[1]]]) {
    taps(u,v).forEach((value,c)=>sum[c] += value*wu*wv);
  }
  return sum;
}

const strataLift = (x,z,buildup,taps=bilinear)=>decode(lookup(x,z,taps),buildup);

test('The strata relief map covers every glazed terrace with room for its bicubic footprint',()=>{
  assert.equal(map.image.width,width);
  assert.equal(map.image.height,height);
  assert.equal(map.image.data.length,4*width*height);
  assert.equal(map.magFilter,LinearFilter);
  assert.equal(map.minFilter,LinearFilter);
  assert.ok(left+2*texel<=-62 && left+(width-2)*texel>=62 && near+2*texel<=10 && near+(height-2)*texel>=62);
  assert.ok(fragmentShader.includes(`(xz-vec2(${left}.,${near}.))/${texel}-.5`));
  assert.ok(fragmentShader.includes(`vec2(${width}.,${height}.)`));
  assert.match(fragmentShader,/uniform highp sampler2D valleyRelief;/);
});

test('The strata lookup follows the snow surface and lifts with the settled snow layer',t=>{
  const ground = root.getObjectByName('Snowfields').geometry;
  const { position, layerData } = ground.attributes;
  let squared = 0, worst = 0, lifted = 0, count = 0;
  for (let k=0;k<position.count;k++) {
    const x = position.getX(k), z = position.getZ(k);
    if (!terrace(x,z) || k>=95*105) continue;
    const surface = position.getY(k), depth = layerData.getX(k);
    const drift = strataLift(x,z,0)-surface;
    squared += drift*drift;
    worst = Math.max(worst,Math.abs(drift));
    lifted = Math.max(lifted,Math.abs(strataLift(x,z,1)-strataLift(x,z,0)-depth));
    count++;
  }
  assert.ok(count>2500,String(count));
  t.diagnostic(JSON.stringify({rms:Math.sqrt(squared/count),worst,lifted,count}));
  assert.ok(Math.sqrt(squared/count)<.3,String(Math.sqrt(squared/count)));
  assert.ok(worst<1.5,String(worst));
  assert.ok(lifted<.25,String(lifted));
});

test('The stripe phase is smooth per fragment: no turn where texels or mesh cells meet',t=>{
  const block = fragmentShader.match(/if \(exposed>0\.\) \{\n\s*float lift = strataLift\(p\.xz\);([\s\S]*?)\n\s*\}\n\s*mediump float veinStep = fwidth\(veinPhase\);/);
  assert.ok(block,'stripe phase lookup gated on glazed snow, derivative outside');
  assert.doesNotMatch(block[1],/p\.y|basin|flute|reliefHeight/);
  assert.doesNotMatch(fragmentShader,/reliefHeight|attribute float relief/);
  const lookup = fragmentShader.replace(/\s+/g,'');
  for (const line of ['highpvec2cell=floor(st),f=st-cell,f2=f*f,f3=f2*f,s=1.-f;',
    'highpvec2inner=4.-6.*f2+3.*f3,low=s*s*s+inner,high=6.-low;',
    'highpvec2a=(cell-.5+inner/low)/size,b=(cell+1.5+f3/high)/size;',
    'highpvec4v=(textureLod(valleyRelief,a,0.)*low.x+textureLod(valleyRelief,vec2(b.x,a.y),0.)*high.x)*low.y'
      +'+(textureLod(valleyRelief,vec2(a.x,b.y),0.)*low.x+textureLod(valleyRelief,b,0.)*high.x)*high.y;']) {
    assert.ok(lookup.includes(line),'The shader lookup must keep the cubic B-spline taps this check mirrors: '+line);
  }
  const linear = (x,z,buildup)=>decode(bilinear((x-left)/texel/width,(z-near)/texel/height).map(v=>36*v),buildup);
  const turn = (lift,x,z)=>{
    const h = 1e-5, d = 1e-4;
    const grad = px=>[8.7*(lift(px+h,z,.5)-lift(px-h,z,.5))/(2*h)+.86,8.7*(lift(px,z+h,.5)-lift(px,z-h,.5))/(2*h)-.53];
    const a = grad(x-d), b = grad(x+d);
    if (Math.min(Math.hypot(...a),Math.hypot(...b))<1) return null;
    return Math.acos(Math.min(1,(a[0]*b[0]+a[1]*b[1])/Math.hypot(...a)/Math.hypot(...b)))*180/Math.PI;
  };
  const turns = {bicubic:[],bilinear:[]};
  for (let i=Math.ceil((10-left)/texel);i*texel+left<32;i++) {
    for (let z=30.13;z<52;z+=.37) {
      const x = left+(i+.5)*texel;
      const smooth = turn(strataLift,x,z), kinked = turn(linear,x,z);
      if (smooth!==null) turns.bicubic.push(smooth);
      if (kinked!==null) turns.bilinear.push(kinked);
    }
  }
  const worst = list=>Math.max(...list), over = (list,limit)=>list.filter(v=>v>limit).length/list.length;
  assert.ok(turns.bicubic.length>2000 && turns.bilinear.length>2000);
  t.diagnostic(JSON.stringify({bicubic:worst(turns.bicubic),bilinear:worst(turns.bilinear),over2:over(turns.bilinear,2),n:turns.bicubic.length}));
  assert.ok(worst(turns.bicubic)<.1,'bicubic turn '+worst(turns.bicubic));
  assert.ok(over(turns.bilinear,2)>.05 && worst(turns.bilinear)>10,'a bilinear lookup must show its turns');
});

test('The strata relief holds the ground and its snow layer blurred over the relief blur width, so ground creases bend the stripes gradually',()=>{
  const {base,span,depth,blur} = reliefFrame;
  const ridge = (u,width)=>Math.exp(-.5*(u/width)**2);
  const blurred = (u,width)=>width/Math.hypot(width,blur)*ridge(u,Math.hypot(width,blur));
  const [x0,z0,width0,crest,rise] = [3.13,31.07,.4,2.4,.3];
  const ground = (x,z,layer)=>layer ? .1+rise*ridge(z-z0,width0) : 2+crest*ridge(x-x0,width0);
  const relief = contours(ground);
  const reach = Math.ceil(3*blur/texel);
  let heightError = 0, layerError = 0;
  for (let j=reach;j<height-reach;j++) for (let i=reach;i<width-reach;i++) {
    const k = 4*(j*width+i), data = relief.image.data;
    const x = left+(i+.5)*texel, z = near+(j+.5)*texel;
    heightError = Math.max(heightError,Math.abs(base+span*(256*data[k]+data[k+1])/65535-(2+crest*blurred(x-x0,width0))));
    layerError = Math.max(layerError,Math.abs(depth*data[k+2]/255-(.1+rise*blurred(z-z0,width0))));
  }
  assert.ok(heightError<.002,`Relief heights must be the ground blurred by ${blur}: off by ${heightError}`);
  assert.ok(layerError<depth/255,`Relief snow layers must be the ground layer blurred by ${blur}: off by ${layerError}`);
  const row = Math.floor(height/2), bump = Array.from({length:width},(_,i)=>{ const k = 4*(row*width+i); return base+span*(256*relief.image.data[k]+relief.image.data[k+1])/65535-2; });
  const mass = bump.reduce((sum,h)=>sum+h,0), spread = Math.sqrt(bump.reduce((sum,h,i)=>sum+h*(left+(i+.5)*texel-x0)**2,0)/mass);
  assert.ok(spread>1.5*width0,`A ${width0} wide ground crease must reach the stripes at least half again as wide: ${spread.toFixed(3)}`);
});
