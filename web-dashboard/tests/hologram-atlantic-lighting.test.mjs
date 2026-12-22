import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { ocean, headland as coast } from '../hologram/worlds/beacon-optics.js';
import { headland } from '../hologram/worlds/headland.js';
import { convoy } from '../hologram/worlds/cutters.js';
import { routes, courseAt } from '../hologram/worlds/coast-clock.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { surfaceMap } from '../hologram/worlds/textures.js';
import { coastProfile, breakersSky } from '../hologram/worlds/outer-coast.js';
import { functionSource, program } from './glsl-float.mjs';

const {vertexShader:vertex,fragmentShader:sea}=ocean;
const stone=coast.fragmentShader;
const smooth=(a,b,t)=>THREE.MathUtils.smoothstep(t,a,b);

test('the folded water ray shares its signed vertical and depth components with the horizon',()=>{
  for(const source of [vertex,sea]){
    assert.equal(source.match(/varying [^;]*offing;/g).join(),'varying vec3 offing;');
    assert.doesNotMatch(source,/varying vec3 waterRay;/);
  }
  assert.match(vertex,/offing=vec3\(waterRay\.x,[\s\S]*ny=-waterRay\.y;[\s\S]*vx=-waterRay\.z;/);
  assert.match(vertex,/offing=vec3\(0\.\);[\s\S]*horizonData=vec4\(1\.,pLen,0\.,pLen\)/);
  assert.match(sea,/highp vec3 waterRay=vec3\(offing\.x,-horizonData\.xy\);/);
  assert.match(sea,/water=backwash\(water,p\);/);
  assert.match(sea,/azimuth=horizon>\.2\?5\.26\*asin\(clamp\(waterRay\.x\*inversesqrt\(dot\(waterRay,waterRay\)\)/);
});

test('sea, sky and land end in one haze along the horizon at every hour and are clear a little away from it',()=>{
  const [,far]=sea.match(/water=(mix\(mist[^;]*clearOf\([^;]*)\);\n/), [,air]=breakersSky.match(/air=(mix\(fog,air,clearOf\(h\))\);/);
  const [,land]=breakersSky.match(/air=(mix\(mix\(air,front,rim\),fog,[^;]*)\);/);
  assert.match(sea,/vec3 mist=seaMist\(\)/);
  assert.match(breakersSky,/vec3 fog=seaMist\(\)/);
  const night=[.004,.02,.05], noon=[.06,.2,.4], sunset=[.12,.1,.2], granite=[.03,.05,.07];
  const spread=(a,b)=>Math.max(...a.map((v,i)=>Math.abs(v-b[i])));
  for(const [daylight,twilight,water] of [[0,0,night],[.2,.8,sunset],[.5,1,sunset],[.85,.35,noon],[1,0,noon]]) {
    const world=program([functionSource(coastProfile,'seaMist'),functionSource(coastProfile,'clearOf'),
      `vec3 seaAt(vec3 water,float negElev,float chopBand){ vec3 mist=seaMist(),shine=vec3(0.); return ${far}); }`,
      `vec3 skyAt(vec3 air,float h){ vec3 fog=seaMist(); return ${air}); }`,
      `vec3 landAt(vec3 air,vec3 front,float rim,float h){ vec3 fog=seaMist(); return ${land}); }`],{daylight,twilight});
    const mist=world.call('seaMist',[]);
    for(const chop of [.1,.5,1]) for(const painting of [mist.map(v=>v*.4),mist.map(v=>v*1.4)]) {
      const foot=world.call('seaAt',[water,0,chop]), edge=world.call('skyAt',[painting,0]);
      assert.ok(spread(foot,edge)<.22*Math.max(...mist),`a line of ${spread(foot,edge)} at ${daylight}`);
    }
    assert.ok(spread(world.call('landAt',[mist,granite,1,0]),mist)<.56*spread(granite,mist));
    assert.ok(spread(world.call('seaAt',[water,.0149,.5]),water)<1e-6);
    assert.ok(spread(world.call('skyAt',[noon,.078]),noon)<1e-6);
  }
});

test('all four moving hulls retain the complete positive wake, including the last wash beyond churn',()=>{
  const time={value:0};
  const {wakes,steer}=convoy(THREE,{phase:{time},root:new THREE.Group()});
  assert.equal(wakes.length,8);
  const route=sea.slice(sea.indexOf('vec3 backwash('),sea.indexOf('uniform highp mat4 clockFrame'));
  assert.ok(route.includes('if(gap>0.&&gap<wakeEnd&&abs(route.y)<11.)'),'Both wake texture reads still run outside the wash');
  assert.match(sea,/const float wakeEnd=22\.;/);
  assert.match(sea,/fromHull=smoothstep\(0\.,1\.4,gap\)\*\(1\.-smoothstep\(4\.,wakeEnd,gap\)\)/);
  assert.match(route,/float gap=5\.75-route\.x;/);
  assert.match(route,/trail\(water,route,course\*dx,course\*dy,along\.w,gap\)/);
  for(const seconds of [0,15.19,15.24,107,419]){
    time.value=seconds;
    steer();
    for(const [i,[,radius,size]] of routes.entries()){
      const a=courseAt(seconds,routes[i]),ahead=wakes[2*i],across=wakes[2*i+1];
      assert.ok(Math.abs(ahead.w-.5*size/radius)<1e-12);
      for(const run of [-16.26,-16.24,-15,-4.9,5.74,5.76])for(const side of [-11.01,-10.99,0,10.99,11.01]){
        const x=run*size*Math.cos(a)-(side*size-radius)*Math.sin(a);
        const z=run*size*Math.sin(a)+(side*size-radius)*Math.cos(a);
        const along=x*ahead.x+z*ahead.y+ahead.z,lateral=x*across.x+z*across.y+across.z;
        const gap=Math.max(0,5.75-along);
        const wash=smooth(0,1.4,gap)*(1-smooth(4,22,gap));
        const churn=smooth(8.7,10.3,gap)*(1-smooth(11,20,gap));
        const heel=smooth(.44,2.9,gap)*(1-smooth(8,10.6,gap));
        const old=Math.abs(along+5)<12&&Math.abs(lateral)<11;
        const active=gap>0&&gap<22&&Math.abs(lateral)<11;
        assert.equal(active,old&&Math.max(wash,churn,heel)>0);
      }
    }
  }
});

test('the dial shadow starts at the original lift and grazing thresholds',()=>{
  assert.ok(sea.includes('if(lift<=liftStart||'),'The dial still projects at zero opacity');
  assert.match(sea,/const float liftStart=\.5,grazing=\.025;/);
  assert.match(sea,/if\(abs\(dir\.y\)<=grazing\)return 0\.;[\s\S]*local=\(q-clockFrame/);
  assert.match(sea,/smoothstep\(liftStart,3\.,lift\)\*smoothstep\(grazing,\.135,abs\(dir\.y\)\)/);
  for(const lift of [.49,.5,.51,3,76.9])for(const dy of [-.026,-.025,0,.025,.026,.9]){
    const original=smooth(.5,3,lift)*smooth(.025,.135,Math.abs(dy));
    assert.equal(original>0,lift>.5&&Math.abs(dy)>.025);
  }
});

test('the moving dial crosses both zero shadow thresholds on the actual rising clock and coast sun',t=>{
  const chart=exhibit('heat');
  const {stage,scene}=foldedWorld(t,chart);
  const seat={x:0,y:247,z:182};
  const angle=126.02;
  const config={...defaults,mode:'duo',auto:true,tabletop:true,angle,seat,stripMm:6,bendRadius:3.1*360/((180-angle)*Math.PI)};
  for(const [hour,turn,rise,projects] of [[0,0,.15,false],[0,0,.16,true],[16,50,1,false],[17,40,1,true]]){
    stage.set(chart,chart.items[hour].id,'cinematic',true,'selection');
    stage.frame(config,seat,rise,3,true,500,{angle:turn*Math.PI/180});
    scene.updateMatrixWorld(true);
    const water=scene.getObjectByName('Atlantic swell');
    const {clockFrame,lift,sun,horizonRays}=water.material.uniforms;
    const frame=new THREE.Matrix3().setFromMatrix4(clockFrame.value).transpose();
    const dir=new THREE.Vector3(-.35,.79,-.49).lerp(sun.value,smooth(.02,.29,sun.value.y)).applyMatrix3(frame);
    assert.equal(lift.value>.5&&Math.abs(dir.y)>.025,projects);
    assert.equal(smooth(.5,3,lift.value)*smooth(.025,.135,Math.abs(dir.y))>0,projects);
    const {position}=water.geometry.attributes;
    const indices=water.geometry.index.array;
    for(let i=0;i+2<indices.length;i+=351){
      const rays=Array.from(indices.subarray(i,i+3),id=>new THREE.Vector3().fromBufferAttribute(position,id)
        .applyMatrix4(water.matrixWorld).sub(seat).applyMatrix3(horizonRays.value));
      for(const axis of ['y','z']){
        const f=Math.fround;
        const interpolate=sign=>rays.reduce((s,p,j)=>f(s+f(sign*f(p[axis])*[.13,.34,.53][j])),0);
        assert.equal(interpolate(1),-interpolate(-1));
      }
    }
  }
});

test('a conservative radial guard contains even the widest moving dial penumbra',()=>{
  assert.ok(sea.includes('if(offset>.5)return 0.;'),'Full band distance still runs outside the penumbra');
  assert.match(sea,/t>=96\./);
  assert.match(sea,/const vec2 radii=vec2\(26\.,10\.4\);/);
  assert.match(sea,/ray=\(local\.xz\+dir\.xz\*t-vec2\(0\.,12\.8\)\)\/radii/);
  assert.match(sea,/offset=abs\(r-1\.\);/);
  assert.match(sea,/band=offset\*max\(\.01,r\)\/max\(\.0001,length\(ray\/radii\)\)/);
  assert.match(sea,/pen=\.27\+\.03\*t;/);
  assert.match(sea,/1\.-smoothstep\(1\.15-pen,1\.15\+pen,band\)/);
  const minAxis=Math.min(26,10.4);
  assert.ok(.01/minAxis>.0001);
  assert.ok(.5*minAxis>1.15+.27+.03*96);
  for(const r of [0,.49,.5,.6,.9,1,1.1,1.4,1.5,1.51,4]){
    const band=Math.abs(r-1)*Math.max(.01,r)/Math.max(.0001,r/minAxis);
    const pen=.27+.03*95;
    const result=(1-smooth(70,96,95))*(1-smooth(1.15-pen,1.15+pen,band));
    assert.equal(result>0,r>=.6&&r<=1.4);
  }
});

test('emissive glass bypasses height and pool work after the implicit surface derivatives',()=>{
  const start=stone.indexOf('if(kind>5.5 && kind<6.5) return mix(');
  assert.ok(start>stone.lastIndexOf('texture2D(graniteRelief,'),'Lantern glass runs the complete terrain and pool shader');
  assert.ok(start<stone.indexOf('float occlusion=0.'));
  assert.match(stone,/return mix\(vec3\(17\.,7\.5,1\.78\),vec3\(\.71,\.49,\.22\),daylight\);/);
  assert.match(stone,/gl_FragColor=vec4\(headlandColor\(\),1\.\);/);
  assert.doesNotMatch(stone.slice(start),/dFdx|dFdy|fwidth|discard/);
  assert.match(stone,/return color\*ao;/);
});

test('only positive direct light needs terrain shadows and a specular key',()=>{
  const start=stone.indexOf('if(direct>0.)');
  assert.ok(start>0,'Unlit faces still trace five terrain shadows');
  assert.match(stone,/float direct=max\(0\.,dot\(n,ray\)\),spec=0\.;/);
  assert.match(stone,/textureLod\(heights,\(q\+vec2\(32\.,23\.\)\)\/vec2\(48\.,28\.\),0\.\)/);
  const block=stone.slice(start,stone.indexOf('vec3 ambient=',start));
  assert.match(block,/direct\*=1\.-\.92\*max\(cover,eclipse\);/);
  assert.match(block,/spec=pow\(max\(0\.,dot\(reflection,ray\)\),mix\(16\.,76\.,wet\)\);\s*\}/);
  const eclipse=stone.indexOf('float eclipse=towerShadow(');
  assert.ok(eclipse>=0&&eclipse<start);
  assert.match(stone,/ambient\*\(1\.-\.22\*eclipse\)/);
  for(const cosine of [-1,-.01,0,.0001,.94])for(const cover of [0,.5,1]){
    const direct=Math.max(0,cosine)*(1-.92*cover);
    assert.equal(direct>0,cosine>0);
  }
});

test('a fully shadowed first pair alone can suppress the three farther height taps',()=>{
  assert.ok(stone.includes('if(cover<1.){'),'Fully blocked light still reads the three far samples');
  assert.match(stone,/cover=max\(shadow\(q,ray,\.48\),shadow\(q,ray,1\.26\)\);\s*if\(cover<1\.\)\{\s*cover=max\(cover,max\(shadow\(q,ray,2\.82\),shadow\(q,ray,5\.5\)\)\);\s*cover=max\(cover,shadow\(q,ray,10\.\)\);\s*\}/);
  for(const near of [0,.999999,1])for(const far of [0,.75,1]){
    assert.equal(near===1?near:Math.max(near,far),Math.max(near,far));
  }
});

test('pool highlights require positive alignment while all seven light masks retain their diffuse tails',()=>{
  const pool=stone.slice(stone.indexOf('float pool('),stone.indexOf('float occlusionLight='));
  assert.ok(pool.includes('if(alignment>0.)'),'All seven specular powers run even on the unlit side');
  assert.match(pool,/alignment=dot\(reflection,dir\),spec=0\.;\s*if\(alignment>0\.\)spec=pow\(alignment,24\.\);/);
  assert.match(pool,/float mask=smoothstep\(\.12,\.68,elevation\(mid\.xz\)-mid\.y\);/);
  assert.match(pool,/return \(\.16\+face\+polish\*spec\*3\.4\)\*\(1\.-\.81\*mask\)\/\(1\.\+d\+\.037\*d\*d\);/);
  assert.equal(stone.match(/\bpool\(/g).length,8);
  for(const alignment of [-1,0,.003,.95,1])for(const d of [0,1,900,2400]){
    const old=Math.max(0,alignment)**24;
    const next=alignment>0?alignment**24:0;
    assert.equal(old,next);
    assert.ok((.16+next*3.4)*(1-.81)/(1+d+.037*d*d)>0);
  }
});

function cliff(t){
  const root=new THREE.Group();
  headland({root,phase:{time:{value:0}},release(fn){t.after(fn);},textures:{acquire:surfaceMap}},{});
  const rock=root.getObjectByName('Weathered headland');
  const {granite,graniteRelief}=rock.material.uniforms;
  const materials=new Set(root.children.map(mesh=>mesh.material));
  t.after(()=>{
    for(const mesh of root.children)mesh.geometry.dispose();
    for(const material of materials)material.dispose();
    granite.value.dispose();
    graniteRelief.value.dispose();
  });
  return rock;
}

test('real cape relief includes saturated near cover, distant blockers and open stone',t=>{
  const rock=cliff(t);
  const {position,normal}=rock.geometry.attributes;
  const {width,height,data}=rock.material.uniforms.heights.value.image;
  function sample(x,z){
    const u=THREE.MathUtils.clamp((x+32)*width/48-.5,0,width-1);
    const v=THREE.MathUtils.clamp((z+23)*height/28-.5,0,height-1);
    const at=(a,b)=>data[b*width+a]/8;
    const left=Math.floor(u),top=Math.floor(v);
    const row=b=>THREE.MathUtils.lerp(at(left,b),at(Math.ceil(u),b),u-left);
    return THREE.MathUtils.lerp(row(top),row(Math.ceil(v)),v-top);
  }
  const ray=new THREE.Vector3(-.77,.72,.33).normalize();
  let full=0,distant=0,open=0;
  for(let i=0;i<position.count;i++){
    const face=new THREE.Vector3().fromBufferAttribute(normal,i);
    const q=new THREE.Vector3().fromBufferAttribute(position,i).addScaledVector(face,.21);
    const shadow=d=>smooth(.06,.26+.13*d,sample(q.x+ray.x*d,q.z+ray.z*d)-q.y-ray.y*d);
    const near=Math.max(shadow(.48),shadow(1.26));
    const far=Math.max(shadow(2.82),shadow(5.5),shadow(10));
    const direct=Math.max(0,face.dot(ray));
    const expected=direct*(1-.92*Math.max(near,far));
    const gated=direct===0?0:direct*(1-.92*(near<1?Math.max(near,far):near));
    assert.equal(gated,expected);
    if(direct>0&&near===1)full++;
    if(direct>0&&far>near)distant++;
    if(direct>0&&near===0&&far===0)open++;
  }
  assert.ok(full>0&&distant>0&&open>0);
});

test('headland heights stay single-level and the three linear relief axes retain their mip bias',t=>{
  const {heights,granite,graniteRelief}=cliff(t).material.uniforms;
  assert.equal(heights.value.generateMipmaps,false);
  assert.equal(heights.value.minFilter,THREE.LinearFilter);
  assert.equal(heights.value.magFilter,THREE.LinearFilter);
  for(const map of [granite,graniteRelief])assert.equal(map.value.colorSpace,THREE.NoColorSpace);
  assert.deepEqual([...stone.matchAll(/texture2D\(graniteRelief,vein\.(\w+),-\.36\)/g)].map(m=>m[1]),['zy','xz','xy']);
  assert.match(stone,/for\(int i=0;i<4;i\+\+\) \{[\s\S]*elevation\(q\.xz\+\.46\*dir\)/);
});
