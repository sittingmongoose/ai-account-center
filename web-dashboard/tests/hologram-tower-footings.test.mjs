import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { tower } from '../hologram/worlds/towers.js';
import { plaza } from '../hologram/worlds/rain.js';
import { part } from '../hologram/worlds/tower-structure.js';
import { functionSource, program } from './glsl-float.mjs';

function street(t,first,count) {
  const root=new THREE.Group(),picks=[];
  const kit={root,phase:{time:{value:8}},style:'cinematic',animate:f=>f(1),
    pick:(node,item)=>picks.push([node,item]),release:f=>t.after(f)};
  const towers=Array.from({length:count},(_,i)=>tower(kit,{
    item:{id:String(i),value:i===1?null:53},index:first+i,x:18.7*(i-(count-1)/2),
    z:i===1?-5.35:-3.4,width:i===1?11.72:11.22,depth:9.94,height:33.55,
  }));
  plaza(kit,towers,{});
  root.updateMatrixWorld(true);
  const ground=root.getObjectByName('Rain garden');
  assert.deepEqual(picks.map(pair=>pair[0]),towers);
  return {towers,ground};
}

function feet(mesh) {
  const {index,attributes:{position}}=mesh.geometry;
  const edges=[];
  for(let i=0;i<index.count;i+=3) {
    const triangle=[0,1,2].map(k=>index.getX(i+k));
    const ends=triangle.filter(j=>position.getY(j)===0);
    if(ends.length!==2) continue;
    const [a,b]=ends.map(j=>new THREE.Vector3().fromBufferAttribute(position,j));
    edges.push(new THREE.Line3(a,b));
  }
  return edges;
}

function lighting({uniforms,fragmentShader:shader}) {
  const {footings,landings}=uniforms;
  const {width,height,data}=footings.value.image;
  assert.equal(footings.value.format,THREE.RedFormat);
  assert.equal(footings.value.minFilter,THREE.LinearFilter);
  assert.equal(footings.value.magFilter,THREE.LinearFilter);
  assert.equal(footings.value.flipY,false);
  assert.equal(data.length,width*height);
  const shaderProgram=program([functionSource(shader,'footingDistance'),functionSource(shader,'marquee')],{
    footings:footings.value,landings:landings.value.map(v=>v.toArray().map(Math.fround)),
    footingReach:Number(shader.match(/const float footingReach=([\d.]+);/)[1]),
  });
  const run=shaderProgram.call;
  shaderProgram.call=(name,args)=>{
    if(name==='textureSize') return [width,height];
    if(name!=='textureLod') return run(name,args);
    const [map,[u,v],lod]=args;
    assert.equal(map,footings.value);
    assert.equal(lod,0);
    const x=u*width-.5,y=v*height-.5;
    const i=Math.floor(x),j=Math.floor(y);
    const pixel=(a,b)=>data[Math.max(0,Math.min(width-1,a))+width*Math.max(0,Math.min(height-1,b))];
    const row=b=>THREE.MathUtils.lerp(pixel(i,b),pixel(i+1,b),x-i);
    return [Math.fround(THREE.MathUtils.lerp(row(j),row(j+1),y-j)/255),0,0,1];
  };
  assert.match(shader,/vec2 offset=plaza\.xz-center\.xy;[^]*?float d = footingDistance\(offset,i\);\s*shadow \+= exp\(-d\*1\.1\);\s*wallGlow \+= center\.z \* exp\(-d\*\.31\)/);
  assert.match(shader,/spill \+= marquee\(plaza\.xz,center,landings\[i\]\.xyz,/);
  return {
    distance:(i,p)=>run('footingDistance',[[p.x,p.z].map(Math.fround),i]),
    spill:(i,x,z)=>run('marquee',[[x,z],uniforms.foundations.value[i].toArray(),
      landings.value[i].toArray().slice(0,3),.008,[0,0]])[0],
  };
}

test('Every tower contact follows its irregular stone, post and stair edges, including the paving outside them',t=>{
  let samples=0,near=0,far=0,onEdge=0,error=0,inside=0,overlap=0;
  const p=new THREE.Vector3(),q=new THREE.Vector3();
  for(const [first,count] of [[0,3],[3,1],[6,2],[9,3]]) {
    const {towers,ground}=street(t,first,count);
    const {distance}=lighting(ground.material);
    for(const [i,tower] of towers.entries()) {
      const edges=feet(tower.children[0]);
      assert.ok(edges.length>50);
      function range(p) {
        let winding=0,d=Infinity;
        for(const edge of edges) {
          const {start:a,end:b}=edge;
          d=Math.min(d,edge.closestPointToPoint(p,true,q).distanceTo(p));
          if((a.x>p.x)!==(b.x>p.x) && a.z+(p.x-a.x)*(b.z-a.z)/(b.x-a.x)>p.z) winding+=Math.sign(b.x-a.x);
        }
        return winding ? -d : d;
      }
      for(const edge of edges) {
        const normal=edge.delta(new THREE.Vector3()).normalize();
        normal.set(-normal.z,0,normal.x);
        for(const fraction of [0,.25,.5,.75,1]) {
          edge.at(fraction,p);
          onEdge=Math.max(onEdge,distance(i,p));
          samples++;
          for(const offset of [.08,.45,1.25,3.5,7.5]) {
            edge.at(fraction,p).addScaledVector(normal,offset);
            const expected=range(p);
            const actual=distance(i,p);
            if(expected<0) {
              inside++;
              onEdge=Math.max(onEdge,actual);
              continue;
            }
            if(expected+1e-6<offset) overlap++;
            error=Math.max(error,Math.abs(Math.exp(-1.1*actual)-Math.exp(-1.1*expected)));
            if(offset<.5) near++;
            if(offset>3) far++;
          }
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({samples,near,far,inside,overlap,onEdge,error}));
  assert.ok(samples>3000 && near>2000 && far>1000 && inside>0 && overlap>0);
  assert.ok(onEdge<.025 && error<.025);
});

test('The wet trim and door bars follow each modeled landing while an empty shadow remains unpickable',t=>{
  const ray=new THREE.Raycaster();
  for(const [first,count] of [[0,3],[3,2]]) {
    const {towers,ground}=street(t,first,count);
    const {spill}=lighting(ground.material);
    for(const [i,tower] of towers.entries()) {
      const mesh=tower.children[0];
      const {position,part:kind}=mesh.geometry.attributes;
      const doors=new THREE.Box3(),v=new THREE.Vector3();
      for(let k=0;k<position.count;k++) {
        v.fromBufferAttribute(position,k);
        if(kind.getX(k)===part.door) doors.expandByPoint(v);
      }
      const {x:width,y:front,z:mullion}=ground.material.uniforms.landings.value[i];
      const center=ground.material.uniforms.foundations.value[i];
      const step=feet(mesh).filter(({start,end})=>start.z===end.z && start.x<center.w && end.x>center.w)
        .sort((a,b)=>b.start.z-a.start.z)[0];
      assert.ok(Math.abs(front-step.start.z)<1e-6 && Math.abs(width-step.distance())<1e-6);
      assert.ok(Math.abs(mullion-(doors.max.x-doors.min.x)*.25)<1e-6);
      assert.ok(Math.abs(center.w-doors.getCenter(v).x)<1e-6);
      for(const sign of [-1,1]) {
        const x=center.x+center.w+sign*width*.5,z=center.y+front+.18;
        assert.ok(spill(i,x,z)>spill(i,x+sign*.2,z));
        assert.equal(spill(i,x,center.y+front-.34),0);
      }
      const origin=tower.localToWorld(doors.getCenter(v).setZ(12));
      ray.set(origin,new THREE.Vector3(0,0,-1));
      const hit=ray.intersectObject(tower)[0];
      assert.equal(kind.getX(hit.face.a),part.door);
      ray.set(new THREE.Vector3(center.x+center.w,.04,center.y+front+.1),new THREE.Vector3(0,-1,0));
      assert.deepEqual(ray.intersectObjects([tower,ground]),[]);
    }
  }
});
