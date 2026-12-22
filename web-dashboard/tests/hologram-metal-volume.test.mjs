import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { drawStyle, programFor } from '../../ios-app/Renderer/programs.js';
import { smallStorm, smallStormOver, stormResolver } from '../../ios-app/Renderer/volume.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { defaults } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { chartClearance, evenSteps, squallVolume } from '../hologram/worlds/squall-volume.js';
import { program } from './glsl-float.mjs';

function fixture(t) {
  const scene = new THREE.Scene();
  const {geometry,material,sightline} = squallVolume({towerHeight:{value:1.41},span:{value:20.8},eye:{value:new THREE.Vector3(1,55,140)}});
  const storm = new THREE.Mesh(geometry,material);
  storm.name='Supercell';
  storm.frustumCulled=false;
  storm.position.set(4,5,6);
  scene.add(storm);
  scene.updateMatrixWorld();
  const resolver = stormResolver(storm);
  const layouts = {};
  function layout(mesh,textures,fields) {
    let bytes=0;
    const uniforms = Object.entries(fields).map(([name,type])=>{
      const offset=bytes;
      bytes+=type==='mat4'?64:16;
      return {name,type,offset,count:1};
    });
    layouts[programFor(mesh).key]={bytes,uniforms,textures:textures.map((name,slot)=>({name,slot})),
      attributes:[{name:'position',location:0,size:3}]};
  }
  const common={modelViewMatrix:'mat4',projectionMatrix:'mat4',span:'float',eye:'vec3',towerHeight:'float',enclosed:'float'};
  layout(storm,['field','shadeMap','profile'],{...common,aacViewportHeight:'float'});
  layout(resolver,['planar'],{...common,atlasTransform:'vec3',atlasLimits:'vec4'});
  const draws = new Map();
  const packet = scenePacket(layouts,null,(kind,id,text)=>{
    if (kind===3) draws.set(id,JSON.parse(text));
    if (!kind) draws.delete(id);
  });
  t.after(()=>packet.dispose());
  function frame(width,height,rows,mirror=false) {
    const size={bufferWidth:width,bufferHeight:height};
    const passes = rows.map((h,i)=>({
      width,height:h,y:i?0:height-h,camera:new THREE.PerspectiveCamera(40+i*10,width/h,.5,500),
    }));
    packet.size(size,.25,-.125);
    packet.begin(size,passes);
    if (mirror) packet.reflect(scene,{root:scene,mirror:{planar:{},projector:{value:new THREE.Matrix4()}}},
      material.uniforms.eye.value,1);
    for (const pass of passes) packet.draw(scene,pass);
    packet.present();
    return packet.result(false).slice();
  }
  function draw(words,start) {
    const {style,index,buffers}=draws.get(words[start]);
    const layout=layouts[style.key];
    const base=(start+6+layout.textures.length+3)&~3;
    const floats=new Float32Array(words.buffer);
    const uniforms={};
    for (const {name,type,offset} of layout.uniforms) {
      const i=base+offset/4;
      uniforms[name]=type==='float'?floats[i]:Array.from(floats.slice(i,i+(type==='mat4'?16:+type.at(-1))));
    }
    return {style,index,buffers,uniforms,end:base+layout.bytes/4};
  }
  return {frame,draw,storm,resolver,sightline};
}

test('the Metal storm uses the original ray marcher and resolves premultiplied light with full-resolution clearance',t=>{
  const {storm,resolver}=fixture(t);
  assert.equal(stormResolver(storm),resolver);
  assert.equal(storm.geometry,resolver.geometry);
  const source=programFor(storm), resolve=programFor(resolver);
  assert.equal(source.vertexShader,resolve.vertexShader);
  assert.ok(source.fragmentShader.includes(chartClearance) && resolve.fragmentShader.includes(chartClearance));
  assert.match(source.fragmentShader,/#ifdef AAC_METAL\s+const int steps = 20;\s+#else\s+const int steps = 16;/);
  const {frag}=shaderPair(resolve);
  assert.doesNotMatch(frag,/aacViewportHeight|aacMirror|scatter\(/);
});

const small={width:64,height:48};

function enlarger(shader) {
  let texel;
  const source=shader.replace(/^\s*(?:uniform|varying)\b[^;]*;/gm,'');
  const body=source.slice(source.indexOf('vec2 uv ='),source.lastIndexOf('gl_FragColor ='));
  const [,paint]=source.match(/gl_FragColor = ([^;]+);/);
  const {width,height}=small, half=[.5/width,.5/height];
  const {call}=program([`vec4 enlarged(vec4 gl_FragCoord) { ${body} return ${paint}; }`],{
    planar:0,visibility:1,atlasTransform:[1/width,1/height,0],atlasLimits:[...half,1-half[0],1-half[1]],
  },{
    textureSize:()=>[width,height],
    textureLod:(map,[u,v])=>{
      const across=u*width-.5, up=v*height-.5, i=Math.floor(across), j=Math.floor(up), s=across-i, t=up-j;
      return Array(4).fill([[i,j,(1-s)*(1-t)],[i+1,j,s*(1-t)],[i,j+1,(1-s)*t],[i+1,j+1,s*t]]
        .reduce((sum,[x,y,share])=>share>0 ? sum+share*texel(x,y) : sum,0));
    },
  });
  return (picture,x,y)=>{
    texel=picture;
    return call('enlarged',[[x,y,0,1]])[0];
  };
}

const enlargers=t=>[programFor(fixture(t).resolver).fragmentShader,smallStormOver().fragmentShader].map(enlarger);
const [,offsetAcross,offsetUp,offsetStart]=evenSteps.match(/float shift = ([.\d]+)\*cell\.x\+([.\d]+)\*cell\.y-([.\d]+);/).map(Number);
const stepOffset=(i,j)=>offsetAcross*(i&1)+offsetUp*(j&1)-offsetStart;

test('the enlarged storm averages out every pattern of its two-by-two step offsets and keeps smooth light in place',t=>{
  for (const enlarged of enlargers(t)) for (let k=0;k<64;k++) {
    const x=20.25+(k&7)*.375, y=30.25+(k>>3)*.375;
    for (const corner of [0,1,2,3]) {
      const pattern=(i,j)=>+((i&1)+2*(j&1)===corner);
      assert.ok(Math.abs(enlarged(pattern,x,y)-.25)<4e-6,`offset ${corner} shows at ${x},${y}`);
    }
    const ramp=(i,j)=>.3*(i+.5)-.7*(j+.5)+24;
    assert.ok(Math.abs(enlarged(ramp,x,y)-(.3*x-.7*y+24))<4e-6,`smooth light moves at ${x},${y}`);
  }
});

test('where the steps slide from pixel to pixel, as along the outline of the dust, no rings are left in the enlarged storm',t=>{
  for (const enlarged of enlargers(t)) for (const [across,up] of [[.05,0],[0,.05],[.035,.035],[.035,-.035]]) {
    let rings=0;
    for (let k=0;k<256;k++) {
      const sliding=(i,j)=>Math.cos(2*Math.PI*(across*i+up*j+stepOffset(i,j)));
      rings=Math.max(rings,Math.abs(enlarged(sliding,20.25+(k&15)*.375,12.25+(k>>4)*.375)));
    }
    assert.ok(rings<.02,`steps that slide by ${across} across and ${up} up leave rings of ${rings.toFixed(3)}`);
  }
});

test('the enlarged storm takes no light from outside its panel',t=>{
  for (const enlarged of enlargers(t)) for (const x of [.25,.75,1.25,small.width-1.25,small.width-.75,small.width-.25]) for (const y of [.25,.75,1.25,small.height-1.25,small.height-.75,small.height-.25]) {
    const inside=(i,j)=>i<0||j<0||i>=small.width||j>=small.height ? 1e6 : 1;
    assert.ok(Math.abs(enlarged(inside,x,y)-1)<4e-6,`light from outside the panel shows at ${x},${y}`);
  }
});

test('neighbouring pixels of the storm share out one whole step evenly for the length of the ray',t=>{
  const {storm}=fixture(t);
  const shader=programFor(storm).fragmentShader;
  assert.ok(shader.includes(evenSteps));
  const offsets=[0,1,2,3].map(k=>stepOffset(k&1,k>>1)).sort((a,b)=>a-b);
  assert.deepEqual(offsets,[-.375,-.125,.125,.375]);
  assert.match(shader,/float t=cursor\+sw\*\(\.5\+shift\);/);
  assert.equal(shader.match(/\bshift\b/g).length,2);
});

test('storm packet preserves the jittered mesh and isolates flat, adjacent odd and gapped panels',t=>{
  const {frame,draw}=fixture(t);
  for (const [height,rows] of [[301,[301]],[300,[151,149]],[311,[141,164]]]) {
    const words=frame(401,height,rows);
    assert.equal(words[3],1);
    let header=4;
    const atlas=Math.ceil(height/2)+1;
    for (const [i,h] of rows.entries()) {
      const [count,start,end,next]=words.slice(header+4,header+8);
      assert.equal(count,2);
      assert.equal(start,header+24);
      const source=draw(words,start), resolve=draw(words,end);
      assert.equal(source.end,end);
      assert.equal(resolve.end,next);
      assert.equal(words[end+6],0);
      assert.equal(source.style.blend,'alpha');
      assert.equal(resolve.style.blend,'premultiplied');
      assert.equal(source.style.volume,true);
      assert.equal(resolve.style.volume,true);
      assert.ok(resolve.style.depthTest && resolve.style.writesDepth===false);
      assert.equal(resolve.index,source.index);
      assert.deepEqual(resolve.buffers,source.buffers);
      const a=source.uniforms,b=resolve.uniforms;
      assert.deepEqual(a.modelViewMatrix,b.modelViewMatrix);
      assert.deepEqual(a.projectionMatrix,b.projectionMatrix);
      assert.equal(a.projectionMatrix[8],Math.fround(-.5/401));
      assert.equal(a.projectionMatrix[9],Math.fround(-.25/h));
      assert.deepEqual(a.eye,b.eye);
      assert.equal(a.towerHeight,Math.fround(1.41));
      assert.equal(b.towerHeight,a.towerHeight);
      assert.ok(-a.span>a.span+.01);
      assert.equal(a.aacViewportHeight,atlas);
      assert.equal(b.span,Math.fround(20.8));
      const n=Math.ceil(h/2), first=i?atlas-n:0, top=i?height-h:0;
      assert.deepEqual(b.atlasLimits,[.5/201,(first+.5)/atlas,1-.5/201,(first+n-.5)/atlas].map(Math.fround));
      const [sx,sy,bias]=b.atlasTransform;
      assert.equal(sx,Math.fround(1/401));
      for (const y of [0,h/2,h]) assert.ok(Math.abs(((top+y)*sy+bias)*atlas-(first+y*n/h))<.0001);
      header=next;
    }
    assert.equal(header,words.length);
  }
});

test('full quality, tiny panels and a reflection bypass the atlas without stale packet ranges',t=>{
  const {frame,draw}=fixture(t);
  const prior=globalThis.__aacFullStorm;
  t.after(()=>{if (prior===undefined) delete globalThis.__aacFullStorm; else globalThis.__aacFullStorm=prior;});
  const reduced=frame(401,300,[151,149]);
  globalThis.__aacFullStorm=true;
  const full=frame(401,300,[151,149]);
  globalThis.__aacFullStorm=false;
  const again=frame(401,300,[151,149]);
  assert.equal(again[3],1);
  for (const header of [4,reduced[11]]) {
    assert.deepEqual(again.slice(header,header+24),reduced.slice(header,header+24));
    for (const start of reduced.slice(header+5,header+7)) {
      assert.deepEqual(again.slice(start,start+7),reduced.slice(start,start+7));
      assert.deepEqual(draw(again,start),draw(reduced,start));
    }
  }
  for (const words of [full,frame(31,121,[121]),frame(401,300,[280,20]),frame(401,300,[300],true)]) {
    assert.equal(words[3],0);
    let header=4;
    for(let i=0;i<words[0];i++) {
      if (!words[header]) {
        assert.deepEqual([...words.slice(header+4,header+7)],[1,0,0]);
        const {uniforms,end}=draw(words,header+24);
        assert.equal(uniforms.span,Math.fround(20.8));
        assert.equal(uniforms.towerHeight,Math.fround(1.41));
        assert.equal(end,words[header+7]);
      }
      header=words[header+7];
    }
    assert.equal(header,words.length);
  }
});

function stormOverBorder(t) {
  const {scene,stage,passes,rig,size}=foldedWorld(t,exhibit('columns'));
  const glass=tabletop(), seat={x:0,y:260,z:350};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),grid:'dots',reference:'margin',seat};
  assert.ok(stage.frame(config,seat,1,12,true,500,{}));
  glass.update(scene,passes(),config,size,rig(),0,0);
  scene.updateMatrixWorld(true);
  const layouts={}, draws=new Map();
  const words={float:1,vec2:2,vec3:3,vec4:4,mat4:16};
  const learn=mesh=>{
    const {key,vertexShader,fragmentShader}=programFor(mesh), uniforms=[];
    const names=new Set([...(vertexShader+fragmentShader).matchAll(/uniform\s+(?:highp\s+)?(\w+)\s+([^;]+);/g)].flatMap(([,type,list])=>list.split(',').map(name=>type+' '+name.trim())));
    let bytes=0;
    for (const entry of names) {
      const [type,name]=entry.split(' ');
      const [,plain,count]=name.match(/^(\w+)(?:\[(\d+)\])?$/);
      if (!words[type]) continue;
      uniforms.push({name:plain,type,offset:bytes,count:Number(count??1)});
      bytes+=16*Math.ceil(words[type]/4)*Number(count??1);
    }
    const textures=[...names].filter(entry=>entry.startsWith('sampler')).map((entry,slot)=>({name:entry.split(' ')[1],slot}));
    layouts[key]={bytes,uniforms,textures,attributes:[{name:'position',location:0,size:3}],name:mesh.name,marches:fragmentShader.includes('for (int i=0;i<steps;i++)')};
  };
  const copies=[];
  scene.traverse(node=>{
    if (!node.material) return;
    if (!/^Supercell/.test(node.name)) node.layers.mask=0;
    else copies.push(node);
  });
  const small=smallStorm.drawn;
  t.after(()=>{ smallStorm.drawn=small; });
  for (const node of copies) for (const drawn of [false,true]) {
    smallStorm.drawn=drawn;
    learn(node);
    if (node.name==='Supercell') learn(stormResolver(node));
  }
  const packet=scenePacket(layouts,null,(kind,id,text)=>{ if (kind===3) draws.set(id,JSON.parse(text)); });
  t.after(()=>packet.dispose());
  return function frame(panes=passes(),mirror=false) {
    packet.size(size,.25,-.125);
    packet.begin(size,panes);
    if (mirror) packet.reflect(scene,{root:scene,mirror:{planar:{},projector:{value:new THREE.Matrix4()}}},new THREE.Vector3(0,55,140),1);
    for (const pane of panes) packet.draw(scene,pane);
    packet.present();
    const words=packet.result(false).slice(), floats=new Float32Array(words.buffer), found=[];
    for (let header=words[3]&2 ? 20 : 4,k=0;k<words[0];k++) {
      const kind=words[header], end=words[header+7];
      for (let at=header+24;at<end;) {
        const {style}=draws.get(words[at]), {name,marches,textures,uniforms,bytes}=layouts[style.key];
        const base=(at+6+textures.length+3)&~3, small=textures.findIndex(texture=>texture.name==='planar');
        const read=field=>{ const {offset,type}=uniforms.find(uniform=>uniform.name===field); return Array.from(floats.slice(base+offset/4,base+offset/4+Number(type.at(-1)))); };
        found.push({kind,pane:k,name,marches,blend:style.blend,volume:style.volume,source:small<0 ? null : words[at+6+small],place:small<0 ? null : [read('atlasTransform'),read('atlasLimits')]});
        at=base+bytes/4;
      }
      header=end;
    }
    return found;
  };
}

test('the storm over the border reads the small picture at the very place where the window of its panel reads it',t=>{
  const frame=stormOverBorder(t);
  const over=frame().filter(({name})=>name==='Supercell over the border');
  assert.ok(over.length>0);
  for (const {pane,marches,blend,source,place} of over) {
    assert.equal(marches,false,'the border marches its own storm beside the enlarged one');
    assert.deepEqual([blend,source],['premultiplied',0]);
    const window=frame().find(draw=>draw.name==='Supercell' && draw.pane===pane && draw.source===0);
    assert.deepEqual(place,window.place);
    assert.ok(place[0].every(Number.isFinite) && place[0][0]>0 && place[1][2]>place[1][0] && place[1][3]>place[1][1]);
  }
});

test('the storm over the border marches at full size wherever no small picture is drawn',t=>{
  const frame=stormOverBorder(t);
  const prior=globalThis.__aacFullStorm;
  t.after(()=>{ if (prior===undefined) delete globalThis.__aacFullStorm; else globalThis.__aacFullStorm=prior; });
  const over=found=>found.filter(({kind,name})=>!kind && name==='Supercell over the border');
  const whole=found=>over(found).length>0 && over(found).every(({marches,source})=>marches && source===null);
  const enlarged=found=>over(found).length>0 && over(found).every(({marches,source})=>!marches && source===0);
  assert.ok(enlarged(frame()));
  globalThis.__aacFullStorm=true;
  assert.ok(whole(frame()),'full quality');
  globalThis.__aacFullStorm=false;
  assert.ok(enlarged(frame()));
  assert.ok(whole(frame(undefined,true)),'a frame with a reflection');
  assert.ok(enlarged(frame()));
});

test('the storm adds its cover to the picture in the window and over the border, small and at full size, so no edge behind it is shaded through it',t=>{
  const frame=stormOverBorder(t);
  const prior=globalThis.__aacFullStorm;
  t.after(()=>{ if (prior===undefined) delete globalThis.__aacFullStorm; else globalThis.__aacFullStorm=prior; });
  for (const full of [false,true]) {
    globalThis.__aacFullStorm=full;
    const found=frame();
    assert.deepEqual([...new Set(found.map(({name})=>name))].sort(),['Supercell','Supercell over the border']);
    for (const {name,volume} of found) assert.equal(volume,true,`${name} covers without saying so`);
  }
  for (const glow of [THREE.NormalBlending,THREE.AdditiveBlending]) {
    const lamp=new THREE.Mesh(new THREE.PlaneGeometry(),new THREE.ShaderMaterial({transparent:true,blending:glow,depthWrite:false}));
    assert.equal(drawStyle(lamp,{attributes:[]}).volume,undefined);
    lamp.geometry.dispose();
    lamp.material.dispose();
  }
});

test('the finish is told of the storm only while a storm is drawn',t=>{
  const seen=kind=>{
    const {frame,rig,presented}=foldedWorld(t,exhibit(kind));
    const drawn=()=>{ frame({x:0,y:260,z:350}); return presented().at(-1); };
    return {drawn,rig};
  };
  const prairie=seen('columns');
  assert.equal(prairie.drawn(),true);
  prairie.rig().root.getObjectByName('Supercell').visible=false;
  assert.equal(prairie.drawn(),false);
  for (const kind of ['heat','ring']) assert.equal(seen(kind).drawn(),false,kind);
});

test('the storm covers the eye inside the cloud once per panel and returns to exterior culling',t=>{
  const {frame,draw,storm,sightline}=fixture(t);
  const initial=globalThis.__aacFullStorm;
  t.after(()=>{if (initial===undefined) delete globalThis.__aacFullStorm; else globalThis.__aacFullStorm=initial;});
  for(const full of [true,false]) {
    globalThis.__aacFullStorm=full;
    for (const [x,y,z,inside] of [[0,55,140,0],[-24.698,57.006,-12.013,1],[25,6,-32,1],[0,84,-32,1],[0,55,140,0]]) {
      const eye=new THREE.Vector3(x,y,z);
      sightline(eye,2);
      assert.equal(storm.material.side,inside?THREE.BackSide:THREE.FrontSide);
      const words=frame(401,301,[151,150]);
      let header=4;
      for(let pane=0;pane<2;pane++) {
        assert.equal(words[header+4],full?1:2);
        let at=header+24;
        while(at<words[header+7]) {
          assert.equal(words[at+4],1+inside);
          const {uniforms,end}=draw(words,at);
          assert.equal(uniforms.enclosed,inside);
          assert.deepEqual(uniforms.eye,eye.toArray().map(Math.fround));
          at=end;
        }
        header=at;
      }
      assert.equal(header,words.length);
    }
  }
});
