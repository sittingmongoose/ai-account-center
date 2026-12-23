import assert from 'node:assert/strict';
import test from 'node:test';
import { ClampToEdgeWrapping, Group, LinearFilter, NormalBlending } from 'three';
import { glacierLight, installIceShadows } from '../hologram/worlds/alpine-shadow.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { functionSource, program } from './glsl-float.mjs';

const {scene,frame}=foldedWorld(test,exhibit('ribbon'));
frame({x:0,y:314,z:223},-13.75,134.06,6,undefined,2.44);

const mesh=name=>scene.getObjectByName(name);
const fragment=name=>mesh(name).material.fragmentShader.replace(/\s+/g,'');
const near=(a,b)=>assert.ok(Math.abs(a-b)<1e-10,`${a} vs ${b}`);
const zAt=(x,y)=>(y+.5)/4-34-.424*((x+.5)/4-38);

test('The glacier front follows both lit channels across all rows of the real sheared map',()=>{
  const {iceShadow,iceFront}=mesh('Snowfields').material.uniforms;
  assert.ok(iceFront,'No glacier support bound');
  const map=iceShadow.value;
  assert.equal(map.minFilter,LinearFilter);
  assert.equal(map.magFilter,LinearFilter);
  assert.equal(map.wrapS,ClampToEdgeWrapping);
  assert.equal(map.wrapT,ClampToEdgeWrapping);
  const {data,width,height}=map.image;
  assert.deepEqual([width,height],[416,232]);
  let front=-Infinity;
  for(let i=0;i<width*height;i++) {
    if(data[4*i]||data[4*i+1]) front=Math.max(front,zAt(i%width,Math.floor(i/width)));
  }
  near(iceFront.value,front);
  assert.ok(front<zAt(0,height-1));
});

test('Native shadows retain isolated red or green texels and ignore caster metadata alone',t=>{
  const root=new Group();
  const kit={root,animate(){},release:dispose=>t.after(dispose)};
  const empty=glacierLight(kit);
  assert.equal(empty.iceRise.value,0);
  assert.ok(Number.isFinite(empty.iceFront?.value),'Missing inactive front');
  root.add(mesh('Alpine ridge').clone());
  t.after(()=>installIceShadows());
  installIceShadows(()=>true,()=>true);
  const blank=glacierLight(kit);
  assert.ok(Number.isFinite(blank.iceFront.value)&&blank.iceFront.value<=zAt(415,0));
  for(const [x,y,channel] of [[0,0,0],[415,0,1],[415,231,0],[2,141,1],[0,231,1]]) {
    installIceShadows(()=>true,(_,pixels)=>{
      pixels[4*(y*416+x)+channel]=1;
      pixels[4*(231*416)+2]=255;
      pixels[4*(231*416)+3]=255;
      if(x<415) pixels[4*415]=32;
      return true;
    });
    near(glacierLight(kit).iceFront.value,zAt(x,y));
  }
});

test('The shadow cutoff keeps both displaced bilinear footprints and all below-ground receivers',()=>{
  const source=fragment('Snowfields');
  const guard=source.indexOf('if(q.z>iceFront+reach.y+skew*reach.x&&q.y>=0.)returnvec2(0.);');
  assert.ok(guard>=0 && guard<source.indexOf('textureLod(iceShadow'),'Shadow reads run outside the contributing footprint');
  assert.ok(source.includes('span=vec2(104.,58.),tap=vec2(-.004,.006)'));
  assert.ok(source.includes('stretch=.009,skew=.424;'));
  assert.ok(source.includes('filterPad=2./4.;'));
  assert.ok(source.includes('reach=(abs(tap)+vec2(0.,stretch))*span+vec2(filterPad)'));
  assert.ok(source.includes('off=vec2(tap.x,tap.y+float(sampleIce.a)*stretch)'));
  assert.equal(source.split('textureLod(iceShadow').length-1,3);
  const stop=.015*58+.424*.004*104+.5*(1+.424);
  const front=zAt(191,157);
  for(const alpha of [0,.5,1]) for(const sign of [-1,0,1]) for(const dx of [-.999,.999]) for(const dy of [-.999,.999]) {
    const x=191+dx+sign*.004*416,y=157+dy-sign*(.006+.009*alpha)*232;
    const delta=zAt(x,y)-front;
    assert.ok((1-Math.abs(dx))*(1-Math.abs(dy))>0);
    assert.ok(delta<stop);
    if(sign===-1&&alpha===1&&dx<0&&dy>0) assert.ok(delta>1.3);
  }
  const emptyLevel=y=>Math.min(1,Math.max(0,(0*32-y)/1.04));
  assert.equal(emptyLevel(0),0);
  assert.ok(emptyLevel(-.1)>0);
});

test('Skipped real snowfield receivers cannot sample contact or obstruction, even at maximum spread',()=>{
  const {geometry,material}=mesh('Snowfields');
  const {iceFront,iceScale,iceShadow,buildup}=material.uniforms;
  assert.ok(iceFront,'No receiver cutoff');
  const {position,layerData}=geometry.attributes;
  const {data,width,height}=iceShadow.value.image;
  const {x:scale,y:shift}=iceScale.value;
  const stop=iceFront.value+.015*58+.424*.004*104+.5*(1+.424);
  let skipped=0,retained=0;
  for(let i=0;i<position.count;i++) {
    const x=position.getX(i)*scale,z=(position.getZ(i)-shift)*scale;
    const u=(x+38)/104,v=(z+.424*x+34)/58;
    if(z<=stop||u<=0||v<=0||u>=1||v>=1) continue;
    if((position.getY(i)+buildup.value*layerData.getX(i))*scale<0) {
      retained++;
      continue;
    }
    skipped++;
    for(const sign of [-1,0,1]) {
      const left=Math.floor((u-sign*.004)*width-.5);
      const top=Math.floor((v+sign*.015)*height-.5);
      for(const dx of [0,1]) for(const dy of [0,1]) {
        const col=Math.max(0,Math.min(width-1,left+dx));
        const row=Math.max(0,Math.min(height-1,top+dy));
        const k=4*(row*width+col);
        assert.equal(data[k]|data[k+1],0);
      }
    }
  }
  assert.ok(skipped>0&&retained>0);
});

test('The shadow of the ice wall runs out softly far from the ice and stays crisp at its foot',()=>{
  const {fragmentShader,uniforms:{iceFront,iceShadow}}=mesh('Snowfields').material,{data,width,height}=iceShadow.value.image;
  const between=(a,b,f)=>a+(b-a)*f,texel=(x,y,c)=>data[4*(y*width+x)+c]/255;
  const textureLod=(_,[u,v])=>{
    const x=Math.min(width-1.001,Math.max(0,u*width-.5)),y=Math.min(height-1.001,Math.max(0,v*height-.5)),i=Math.floor(x),j=Math.floor(y);
    return [0,1,2,3].map(c=>between(between(texel(i,j,c),texel(i+1,j,c),x-i),between(texel(i,j+1,c),texel(i+1,j+1,c),x-i),y-j));
  };
  const shader=program([functionSource(fragmentShader,'glacierShade')],{iceFront:iceFront.value,iceRise:1,iceShadow:0},{textureLod});
  const fades={near:[],far:[]};
  for(let j=24;j<height-24;j+=4) for(let i=24;i<width-24;i+=4) {
    const [,top,,away]=[0,1,2,3].map(c=>texel(i,j,c)),group=away>.05&&away<.1 ? 'near' : away>.75&&away<.99 ? 'far' : '';
    if(!group||top*32<2) continue;
    const shadeAt=y=>shader.call('glacierShade',[[(i+.5)/4-38,y,zAt(i,j)]])[1];
    const full=shadeAt(0),reaches=share=>{ let low=0,high=33; for(let k=0;k<11;k++) { const y=(low+high)/2; if(shadeAt(y)>share*full) low=y; else high=y; } return high; };
    if(full>.99) fades[group].push(reaches(.1)-reaches(.9));
  }
  const {near:foot,far:end}=Object.fromEntries(Object.entries(fades).map(([group,values])=>[group,values.sort((a,b)=>a-b)]));
  assert.ok(foot.length>20&&end.length>20,`${foot.length} and ${end.length} places`);
  assert.ok(end[0]>3,`Far from the ice the shadow ends within ${end[0].toFixed(2)} units of height`);
  assert.ok(foot[0]<1.3,`At its foot the shadow needs ${foot[0].toFixed(2)} units of height`);
});

test('Walk and ski curves only run in range and the walk envelope leaves the entire corridor intact',()=>{
  const source=fragment('Snowfields');
  assert.ok(source.includes('if(w>-.8&&w<17.2&&abs(cb.x-pathSlope*w)<=width+pathSway+pathBend){vec3curve=walkCurve(w);'),'Walk curve evaluated before its domain');
  assert.ok(source.includes('pathSlope=-.91,pathSway=1.43,pathBend=3.82;'));
  assert.ok(source.includes('width=2.2;') && source.includes('if(abs(dx)<width)'));
  assert.ok(source.includes('if(u>-.2&&u<9.4){floatds=cb.x-2.-.22*u-.72*sin(.29*u);'),'Ski sine evaluated before its domain');
  for(let j=0;j<=1800;j++) {
    const w=-.8+j*.01;
    const center=-.91*w+1.43*Math.sin(.48*w)+3.82*Math.exp(-.079*(w-7.86)**2);
    for(const dx of [-2.2,2.2]) assert.ok(Math.abs(center+dx+.91*w)<2.2+1.43+3.82);
  }
});

test('The two short paths lie strictly on separate sides of their selection line',()=>{
  const source=fragment('Snowfields');
  assert.ok(source.includes('high=cb.y>.5*(upper.y+lower.y);'),'Both remote paths tested at every unmarked point');
  assert.ok(source.includes('r=cb-(high?upper:lower),f=high?vec2(.59,.807):vec2(-.985,.17)'));
  assert.ok(source.includes('upper=vec2(-5.18,12.1),lower=vec2(1.78,4.1)'));
  assert.ok(source.includes('if(abs(a)<.42&&l>-.12&&l<1.38)'));
  for(const [cy,fx,fy] of [[12.1,.59,.807],[4.1,-.985,.17]]) {
    for(const l of [-.12,1.38]) for(const a of [-.42,.42]) {
      const y=cy+(l*fy-a*fx)/(fx*fx+fy*fy);
      assert.equal(y>(12.1+4.1)/2,cy===12.1);
    }
  }
});

test('Spruce noise reuses the exact off-diagonal seeds, including negative grid coordinates',()=>{
  const source=fragment('Spruce grove');
  assert.ok(source.includes('interpolateNoise(floor(q),smoothstep(0.,1.,fract(q)))'),'Four separate seeds per spruce lookup');
  assert.ok(source.includes('a=seedAt(i),b=seedAt(i+1.)'));
  assert.ok(source.includes('mix(mix(corner(a),corner(vec3(b.x,a.y,b.z)),f.x),mix(corner(vec3(a.x,b.y,a.z)),corner(b),f.x),f.y)'));
  const fract=x=>x-Math.floor(x);
  const seed=(x,y)=>[fract(x*.1031),fract(y*.103),fract(x*.0973)];
  for(let x=-30;x<=30;x++) for(let y=-20;y<=50;y++) {
    const a=seed(x,y),b=seed(x+1,y+1);
    assert.deepEqual([b[0],a[1],b[2]],seed(x+1,y));
    assert.deepEqual([a[0],b[1],a[2]],seed(x,y+1));
  }
});

test('Filtered needles keep coarse noise and fine detail up to the zero-weight boundary',()=>{
  const source=fragment('Spruce grove');
  assert.ok(source.includes('sg=.5,fine=0.;if(fd>0.){sg=mix(.5,val('),'Fine spruce noise runs at zero weight');
  assert.ok(source.includes('fine=sin(68.*(u-.46*sw)+4.5*cl+br);}'));
  assert.ok(source.includes('nd=.5+.5*fd*fine;'));
  assert.ok(source.includes('fd=1.-smoothstep(.03,.24,fw);'));
  assert.ok(source.indexOf('fwidth(')>=0&&source.indexOf('fwidth(')<source.indexOf('if(fd>0.)'));
  assert.ok(source.indexOf('discard;')>=0&&source.indexOf('discard;')<source.indexOf('V=normalize(view);'));
  for(const fw of [.03,.239,.24,.25]) {
    const t=Math.min(1,Math.max(0,(fw-.03)/(.24-.03))),fd=1-t*t*(3-2*t);
    let sg=.5,fine=0;
    if(fd>0) {
      sg=.5*(1-fd)+.81*fd;
      fine=Math.sin(1.7);
    }
    assert.equal(sg,.5*(1-fd)+.81*fd);
    assert.equal(.5+.5*fd*fine,.5+.5*fd*Math.sin(1.7));
    assert.equal(sg>.5,fw<.24);
  }
});

test('The lift skips unused timber and roof shadows without changing the material of any triangle',()=>{
  const source=fragment('Glacier lift');
  assert.ok(source.includes('boolterminal=k>.5&&k<1.5;')&&source.includes('boolshingles=terminal&&n.y>.35&&y>.5;'),'Terminal and roof not selected before grain noise');
  assert.ok(source.includes('boolstationDetail=k>3.5,nonTimberDetail=k>5.5;'));
  assert.ok(source.includes('if((terminal||stationDetail)&&!shingles){if(!nonTimberDetail){floatwy=y*3.1;timber=cedar*'));
  assert.ok(source.includes('elseif(stationDetail){albedo=timber;'));
  assert.ok(source.includes('elseif(nonTimberDetail){emission='));
  assert.ok(source.includes('if(y>.075){if(shingles){'));
  for(const axis of ['x','y']) {
    const d=source.indexOf('dFd'+axis+'(valley)');
    assert.ok(d>=0&&d<source.indexOf('boolterminal'));
  }
  const {attributes:{component},index}=mesh('Glacier lift').geometry;
  const kinds=new Set();
  for(let i=0;i<index.count;i+=3) {
    const k=component.getW(index.getX(i));
    assert.equal(k,component.getW(index.getX(i+1)));
    assert.equal(k,component.getW(index.getX(i+2)));
    kinds.add(k);
    for(const [ny,y] of [[.35,.6],[.36,.5],[.36,.51],[-.9,1],[.95,-4.32]]) {
      const station=k>.5&&k<1.5,roof=station&&ny>.35&&y>.5;
      const shadow=(station||k>3.5)&&!roof;
      const covered=k===1&&y>.075&&ny>.35&&y>.5;
      assert.equal(shadow&&k<=5.5,[1,4,5].includes(k)&&!covered);
      assert.equal(shadow,(k===1||k>=4)&&!covered);
    }
  }
  assert.ok([0,1,2,3,4,5,6,7,8,9].every(k=>kinds.has(k)));
});

test('Cabin shade is evaluated only for terminal surfaces, with the full window and platform factors',()=>{
  const source=fragment('Glacier lift');
  assert.ok(source.includes('if(terminal)cabinShade=1.-.68*ramp(2.,1.1,length(belowCar.xz))*ramp(1.3,.4,abs(belowCar.y+.9));'),'Cabin shade also runs on station details');
  const station=source.slice(source.indexOf('elseif(terminal){'),source.indexOf('elseif(k>1.5&&k<2.5)'));
  assert.equal(station.split('cabinShade').length-1,4);
  assert.equal(source.split('cabinShade').length-1,6);
});

test('Only fully transparent instanced billboards leave the clip volume',()=>{
  const {material,geometry}=mesh('Spindrift');
  assert.equal(material.depthWrite,false);
  assert.equal(material.transparent,true);
  assert.equal(material.blending,NormalBlending);
  assert.equal(material.premultipliedAlpha,false);
  for(const name of ['origin','motion','descent','flex']) assert.ok(geometry.attributes[name].isInstancedBufferAttribute);
  const vertex=material.vertexShader.replace(/\s+/g,'');
  assert.ok(vertex.includes('vapor=vec4(color,opacity*reveal);if(vapor.a==0.){gl_Position=vec4(2.,2.,2.,1.);return;}'),'Zero-alpha quads still rasterized');
  const tail=.22*Math.sin(3.14159);
  assert.ok(tail>0&&tail<1e-6);
  assert.equal(.22*Math.sin(0),0);
});

test('Haze corners skip both grain lookups while the interior keeps the full density',()=>{
  const source=fragment('Spindrift');
  assert.ok(source.includes('fade=1.-smoothstep(.06,1.,r);floatdensity=0.;'),'Missing zero-density corner');
  assert.ok(source.includes('elseif(fade>0.){vec2p=coord*vec2(3.4,2.8)'));
  assert.ok(source.includes('density=.33+.58*noiseAt(p)+.23*noiseAt(p*2.8);'));
  assert.ok(source.includes('vapor.a*density*fade'));
  for(const r of [.06,.999,1,1.001,2]) {
    const t=Math.min(1,Math.max(0,(r-.06)/.94)),fade=1-t*t*(3-2*t);
    const density=.33+.58*.9+.23*.6;
    assert.equal((fade>0?density:0)*fade,density*fade);
    assert.equal(fade>0,r<1);
  }
});
