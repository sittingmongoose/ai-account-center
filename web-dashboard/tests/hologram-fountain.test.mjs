import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {gzipSync} from 'node:zlib';
import {Group,Mesh,Raycaster,Vector3} from 'three';
import {architecture} from '../hologram/worlds/architecture.js';
import {fountain} from '../hologram/worlds/fountain.js';

function scene() {
  const root=new Group(),time={value:0};
  fountain(architecture,{root,phase:{time}});
  const body=root.children.find(m=>!m.material.transparent);
  const jets=root.children.find(m=>m.material.transparent);
  return {root,time,body,jets};
}

test('The fountain fits inside the first brass circle without changing picks or the view bounds',t=>{
  const {root,time,body,jets}=scene();
  assert.equal(root.children.length,2);
  assert.ok(body && jets);
  let triangles=0,foot=0;
  for(const mesh of root.children) {
    const {material,geometry}=mesh;
    assert.deepEqual(mesh.position.toArray(),[1,0,36.5]);
    assert.equal(mesh.userData.light,true);
    assert.equal(material.depthTest,true);
    assert.equal(material.depthWrite,mesh===body);
    assert.equal(material.uniforms.seconds,time);
    const hits=[];
    mesh.raycast({},hits);
    assert.deepEqual(hits,[]);
    const {position}=geometry.attributes;
    for(const attr of Object.values(geometry.attributes)) {
      assert.equal(attr.count,position.count);
      assert.ok(attr.array.every(Number.isFinite));
    }
    assert.ok(geometry.index.array.every(i=>i<position.count));
    triangles+=geometry.index.count/3;
    for(let i=0;i<position.count;i++) {
      const r=Math.hypot(position.getX(i),position.getZ(i)),y=position.getY(i);
      assert.ok(r<5.21-.09 && y>=0 && y<5.9);
      if(y===0) foot=Math.max(foot,r);
    }
  }
  assert.ok(foot>4.8);
  const bytes=gzipSync(readFileSync(new URL('../hologram/worlds/fountain.js',import.meta.url))).length;
  t.diagnostic(triangles+' triangles, '+bytes+' standalone gzip bytes');
  assert.ok(triangles<=8000 && bytes<=5500);
});

test('Each fluted jet rises from brass, clears the sculpture and falls under gravity into the lit pool',()=>{
  const {body,jets}=scene();
  const solid=new Mesh(body.geometry,body.material);
  const {position,detail,normal}=jets.geometry.attributes;
  const streams=new Map();
  for(let i=0;i<detail.count;i++) {
    if(detail.getW(i)!==0) continue;
    const id=detail.getZ(i),t=detail.getX(i)*detail.getY(i);
    if(!streams.has(id)) streams.set(id,new Map());
    const rings=streams.get(id);
    if(!rings.has(t)) rings.set(t,[]);
    rings.get(t).push(new Vector3().fromBufferAttribute(position,i));
    assert.ok(Math.abs(new Vector3().fromBufferAttribute(normal,i).length()-1)<1e-6);
  }
  assert.equal(streams.size,12);
  const down=new Vector3(0,-1,0);
  const surface=p=>new Raycaster(new Vector3(p.x,7,p.z),down).intersectObject(solid)[0];
  const heights=new Set();
  for(const rings of streams.values()) {
    const path=Array.from(rings,([t,ring])=>{
      assert.ok(ring.length>=5);
      const center=ring.reduce((sum,p)=>sum.add(p),new Vector3()).divideScalar(ring.length);
      assert.ok(ring.every(p=>p.distanceTo(center)>.04));
      return {t,center};
    });
    const start=path[0].center,{center:end,t:duration}=path.at(-1);
    const source=surface(start),impact=surface(end);
    assert.equal(body.geometry.attributes.detail.getX(source.face.a),1);
    assert.ok(source.point.y>=start.y && source.point.y-start.y<.05);
    assert.equal(body.geometry.attributes.detail.getX(impact.face.a),3);
    assert.ok(impact.point.distanceTo(end)<1e-5);
    heights.add(Math.round(start.y));
    assert.ok(path.length>=15 && Math.max(...path.map(p=>p.center.y))>start.y+1);
    for(const {t,center} of path.slice(1,-1)) {
      const predicted=start.clone().lerp(end,t/duration);
      predicted.y+=4.905*t*(duration-t);
      assert.ok(center.distanceTo(predicted)<1e-5);
      assert.ok(surface(center).point.y<center.y);
    }
  }
  assert.equal(heights.size,2);
});

test('The splash flecks and drifting beads fall back within the inner wall',()=>{
  const {jets}=scene();
  const {position,normal,detail}=jets.geometry.attributes;
  const counts=new Map();
  for(let i=0;i<detail.count;i++) {
    const kind=detail.getW(i);
    if(!kind || detail.getX(i)<0 || detail.getY(i)<0) continue;
    counts.set(kind,(counts.get(kind)??0)+1);
    if(kind!==1 && kind!==3) continue;
    const p=new Vector3().fromBufferAttribute(position,i);
    const v=new Vector3().fromBufferAttribute(normal,i);
    const t=(v.y+Math.sqrt(v.y*v.y+19.62*(p.y-.78)))/9.81;
    assert.ok(t>0);
    const r=Math.hypot(p.x+v.x*t,p.z+v.z*t);
    assert.ok(r>1.32 && r<4);
  }
  assert.ok(counts.get(1)>=120 && counts.get(2)===12 && counts.get(3)>=60);
});
