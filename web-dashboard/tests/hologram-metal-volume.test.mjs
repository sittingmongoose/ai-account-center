import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { stormResolver } from '../../ios-app/Renderer/volume.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { chartClearance, squallVolume } from '../hologram/worlds/squall-volume.js';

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
  assert.match(source.fragmentShader,/#ifdef AAC_METAL\s+const int steps = 24;\s+#else\s+const int steps = 16;/);
  const {frag}=shaderPair(resolve);
  assert.doesNotMatch(frag,/aacViewportHeight|aacMirror|scatter\(/);
  assert.equal(frag.match(/textureLod\(planar,/g)?.length,2);
  assert.match(frag,/textureLod\(planar,clamp\(uv-blend,atlasLimits\.xy,atlasLimits\.zw\),0\.\)/);
  assert.match(frag,/textureLod\(planar,clamp\(uv\+blend,atlasLimits\.xy,atlasLimits\.zw\),0\.\)/);
  assert.match(frag,/\(a\+b\)\*\(\.5\*visibility\)/);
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
      assert.ok(resolve.style.depthTest && !resolve.style.depthWrite);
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
