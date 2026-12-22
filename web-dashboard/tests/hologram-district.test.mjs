import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { district } from '../hologram/worlds/district.js';
import { locationView } from '../hologram/inspection.js';
import { cityStride, drawCity } from '../hologram/worlds/night-district.js';

function scene() {
  const root = new THREE.Group(), phase = { time:{value:0} };
  root.position.z = 26;
  let aim, animate;
  district({root,phase,prepareView:fn => aim=fn,animate:fn => animate=fn});
  const inspection = locationView({root,phase,kind:'skyline'});
  const walls = root.children.find(m => !m.material.transparent);
  function orbit(angle,detail) {
    root.rotation.y = angle;
    root.scale.setScalar(1);
    inspection.place(detail,false);
    const eye = root.worldToLocal(new THREE.Vector3(0,40,176));
    const focus = root.worldToLocal(new THREE.Vector3(0,0,26));
    aim(eye);
    return { eye,focus };
  }
  return {root,walls,phase,orbit,animate};
}

test('Quarter turns, changing visibility and close-ups reuse only the correct street index sections',()=>{
  let views=0;
  class Indices extends Uint32Array {
    subarray(start,end) {
      ++views;
      return super.subarray(start,end);
    }
  }
  const width=cityStride*3, size=width+6;
  const lots=[-1,0,34,127,128,175].map((heading,i)=>({
    walls:[i*size,i*size+width,(i+1)*size],bin:i*cityStride,heading,visible:true,inspect:i%2===0,
  }));
  const geometry=new THREE.BufferGeometry();
  const length=lots.length*size;
  const order=Indices.from({length},(_,i)=>i+1);
  const cuts=Uint16Array.from({length:lots.length*cityStride},(_,i)=>i%cityStride*3);
  geometry.setIndex(new THREE.BufferAttribute(new Uint32Array(length),1));
  const mesh=new THREE.Mesh(geometry);
  const camera=new THREE.PerspectiveCamera();
  function check(data,overhead) {
    const roofs=[],walls=[],bases=[];
    for(const lot of lots) {
      if(!lot.visible) continue;
      const start=lot.walls[0],heading=lot.heading;
      const limit=lot.inspect?size:width;
      for(let j=0;j<limit;j++) {
        const band=Math.floor(j/3),value=data[start+j];
        if(heading<0||band>=cityStride||band===1) walls.push(value);
        else if(band===0) roofs.push(value);
        else if(band===cityStride-1) bases.push(value);
        else {
          const gap=Math.abs(band-2-heading%128);
          if(Math.min(gap,128-gap)<=(heading<128?34:36)) walls.push(value);
        }
      }
    }
    drawCity(lots,mesh,data,cuts,overhead);
    const sorted=[...roofs,...walls,...bases];
    assert.deepEqual([...geometry.index.array.subarray(0,sorted.length)],sorted);
    assert.deepEqual(geometry.index.updateRanges,[{start:0,count:sorted.length}]);
    camera.layers.enable(2);
    mesh.onBeforeRender(null,null,camera);
    assert.deepEqual(geometry.drawRange,{start:roofs.length,count:walls.length+bases.length});
    camera.layers.disable(2);
    mesh.onBeforeRender(null,null,camera);
    assert.deepEqual(geometry.drawRange,{start:0,count:sorted.length-(overhead?bases.length:0)});
  }
  check(order,false);
  assert.ok(views>0);
  const initial=views;
  check(order,true);
  const repeated=views-initial;
  for(let i=0;i<256;i++) {
    lots[0].visible=i%2!==1;
    lots[2].heading=i;
    lots[3].inspect=i%3!==0;
    lots[4].heading=i%7===0?-1:255-i;
    check(order,i%2===1);
  }
  lots[0].visible=true;
  check(Indices.from(order,v=>v+length),false);
  check(order,true);
  for(const lot of lots) lot.visible=false;
  check(order,false);
  assert.equal(repeated,0,'An unchanged set of street walls recreated '+repeated+' typed views');
});

test('The precinct fits inside the wet plaza with both boulevards and the elevated line clear', () => {
  const {walls} = scene();
  const {index,attributes:{position,finish}} = walls.geometry;
  const styles = new Set(), heights = new Set();
  const box = new THREE.Box3(), point = new THREE.Vector3();
  const reserved = [
    [-37,-20.3,-29,-13.6],[-36,-14,-28,4],[-46,3,-28,18],[-54,12,-43,18],
    [-26,-12,26,4],[-116,7.9,116,14.1],[28.4,-116,34.6,116],
  ].map(([a,b,c,d]) => new THREE.Box3(new THREE.Vector3(a,0,b),new THREE.Vector3(c,40,d)));
  for (let i=0; i<index.count; i+=3) {
    box.makeEmpty();
    for (let j=0; j<3; j++) {
      const k = index.getX(i+j);
      point.fromBufferAttribute(position,k);
      box.expandByPoint(point);
      assert.ok(Math.hypot(point.x,point.z)<116);
      assert.ok(point.y>=0 && point.y<33.55);
      if (finish.getX(k) === 0) {
        styles.add(finish.getY(k));
        heights.add(Math.round(point.y));
      }
    }
    assert.ok(reserved.every(zone => !zone.intersectsBox(box)));
  }
  assert.equal(styles.size,5);
  assert.ok(heights.size>16);
});

function streetCoverage(geometry,{eye,focus}) {
  const {index,attributes:{position},drawRange} = geometry;
  const back = eye.clone().sub(focus).setY(0).normalize();
  const side = new THREE.Vector3(back.z,0,-back.x);
  const distance = eye.clone().sub(focus).dot(back);
  const spans = [], point = new THREE.Vector3();
  for (let i=0; i<drawRange.count; i+=3) {
    let left = Infinity, right = -Infinity;
    for (let j=0; j<3; j++) {
      point.fromBufferAttribute(position,index.getX(i+j)).sub(focus);
      const lateral = point.dot(side), front = point.dot(back);
      if (Math.abs(lateral)<25) assert.ok(front<0);
      if (point.y === 0) {
        const bearing = lateral/(distance-front);
        left = Math.min(left,bearing);
        right = Math.max(right,bearing);
      }
    }
    if (left<right) spans.push([left,right]);
  }
  const half = .37;
  let end = -half, gap = 0;
  for (const [left,right] of spans.sort((a,b) => a[0]-b[0])) {
    if (left>half) break;
    gap += Math.max(0,left-end);
    end = Math.max(end,right);
  }
  return 1-(gap+Math.max(0,half-end))/(2*half);
}

test('Street-level walls fill the close-up and surround the readings through a full orbit', () => {
  const {walls,root,orbit} = scene();
  for (const detail of [0,.5,1]) {
    for (let degree=0; degree<360; degree+=5) {
      const view = orbit(degree*Math.PI/180,detail);
      const coverage = streetCoverage(walls.geometry,view);
      assert.ok(coverage>.8,`Street coverage at ${degree} degrees and zoom ${detail}: ${coverage}`);
      if (detail===1 && degree===0) assert.ok(coverage>.98);
      const triangles = root.children.reduce((n,m) => n+m.geometry.drawRange.count/3,0);
      assert.ok(triangles+walls.geometry.drawRange.count/3<32000);
    }
  }
});

test('Architecture and light pools replay together without extra picking, instances or idle uploads', () => {
  const {root,phase,orbit,animate} = scene();
  assert.equal(root.children.length,2);
  for (const mesh of root.children) {
    assert.equal(mesh.userData.light,true);
    assert.equal(mesh.material.uniforms.seconds,phase.time);
    assert.equal(mesh.material.depthWrite,!mesh.material.transparent);
    assert.ok(!mesh.isInstancedMesh);
    const hits = [];
    mesh.raycast({},hits);
    assert.deepEqual(hits,[]);
    for (const attribute of Object.values(mesh.geometry.attributes)) {
      assert.ok(attribute.array.every(Number.isFinite));
    }
    assert.ok(mesh.geometry.index.array.every(i => i<mesh.geometry.attributes.position.count));
  }
  const frame = () => root.children.map(({geometry:g}) => g.index.array.slice(0,g.drawRange.count));
  orbit(0,1);
  const first = frame();
  const versions = root.children.map(m => m.geometry.index.version);
  orbit(0,1);
  assert.deepEqual(root.children.map(m => m.geometry.index.version),versions);
  orbit(Math.PI,1);
  frame().forEach((indices,i) => assert.notDeepEqual(indices,first[i]));
  orbit(0,1);
  assert.deepEqual(frame(),first);
  animate(0);
  assert.equal(root.children[0].scale.y,root.children[1].scale.y);
  animate(1);
  assert.ok(root.children.every(m => m.scale.y===1));
});

test('Baking an inspected district keeps complete wall and light indices for every subsequent sightline',t => {
  t.after(() => scenerySource(undefined));
  const {directory,bytes} = bakeScenery(() => {
    const district = scene();
    district.orbit(.67,1);
  });
  const live = scene();
  installScenery(directory,(start,size) => bytes.subarray(start,start+size));
  const loaded = scene(), second = scene();
  for (const [i,{geometry}] of loaded.root.children.entries()) {
    const original = live.root.children[i].geometry;
    assert.ok(geometry.boundingBox && geometry.boundingSphere);
    assert.equal(geometry.index.usage,THREE.DynamicDrawUsage);
    assert.deepEqual(geometry.index.array,original.index.array);
    for (const [key,attr] of Object.entries(original.attributes)) {
      assert.deepEqual(geometry.attributes[key].array,attr.array);
    }
  }
  for (const [angle,detail] of [[0,0],[.67,1],[Math.PI,.34],[-2,.35],[.67,1],[0,0]]) {
    live.orbit(angle,detail);
    loaded.orbit(angle,detail);
    for (const [i,{geometry}] of loaded.root.children.entries()) {
      const original = live.root.children[i].geometry;
      assert.deepEqual(geometry.drawRange,original.drawRange);
      assert.deepEqual(geometry.index.array,original.index.array);
      assert.equal(geometry.index.version,original.index.version);
    }
  }
  second.orbit(0,0);
  for (const [i,{geometry}] of second.root.children.entries()) {
    const original = live.root.children[i].geometry;
    assert.deepEqual(geometry.index.array.subarray(0,geometry.drawRange.count),
      original.index.array.subarray(0,original.drawRange.count));
  }
});
