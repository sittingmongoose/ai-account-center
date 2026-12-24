import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { tower } from '../hologram/worlds/towers.js';
import { part } from '../hologram/worlds/tower-structure.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { skyline } from '../hologram/worlds/skyline.js';

function build(index,value=71.875,height=33.55) {
  const item = {id:'reading',value,state:value===null ? 'unavailable' : 'measured'};
  return tower({
    root:new THREE.Group(),phase:{time:{value:0}},style:'cinematic',exhibit:{max:125},
    pick() {}, animate(frame) { frame(1); },
  },{item,index,x:0,z:0,width:index===1 ? 11.72 : 11.22,depth:9.94,height});
}

test('a pointer beside a rigid tower skips its triangles and the neighboring ray still hits', () => {
  for (let index=0;index<4;index++) {
    const group=build(index);
    const mesh=group.children[0];
    const bounds=new THREE.Box3().setFromBufferAttribute(mesh.geometry.attributes.position);
    const center=bounds.getCenter(new THREE.Vector3());
    const vertex=mesh.getVertexPosition;
    let visits=0;
    mesh.getVertexPosition=function (i,target) {
      visits++;
      return vertex.call(this,i,target);
    };
    for (const amount of [1,.22,.76]) {
      mesh.scale.y=amount;
      group.rotation.y=amount;
      group.updateMatrixWorld(true);
      const rayAt=x=>{
        const origin=center.clone().setX(x).setZ(bounds.max.z+32).applyMatrix4(mesh.matrixWorld);
        const direction=new THREE.Vector3(0,0,-1).transformDirection(mesh.matrixWorld);
        return new THREE.Raycaster(origin,direction);
      };
      const outside=rayAt(bounds.max.x+.01);
      mesh.geometry.computeBoundingSphere();
      const sphere=mesh.geometry.boundingSphere.clone().applyMatrix4(mesh.matrixWorld);
      assert.ok(outside.ray.intersectsSphere(sphere));
      visits=0;
      assert.deepEqual(outside.intersectObject(group),[]);
      assert.equal(visits,0,'A pointer outside the local box reached tower triangles');
      assert.equal(rayAt(center.x).intersectObject(group)[0]?.object,mesh);
      assert.ok(visits>0);
      assert.deepEqual(mesh.geometry.boundingBox,bounds);
    }
  }
});

function profile(mesh,kind) {
  const {position,part:surface} = mesh.geometry.attributes;
  const bands = new Map();
  for (let n=0; n<position.count; n++) {
    if (surface.getX(n)!==kind) continue;
    const y = position.getY(n);
    const row = bands.get(y) ?? {left:Infinity,right:-Infinity,front:-Infinity};
    row.left = Math.min(row.left,position.getX(n));
    row.right = Math.max(row.right,position.getX(n));
    row.front = Math.max(row.front,position.getZ(n));
    bands.set(y,row);
  }
  return [...bands].sort(([a],[b]) => a-b).map(([y,row]) =>
    ({y,...row,width:row.right-row.left,center:(row.right+row.left)/2}));
}

test('Measured glass has a swept tip, successive setbacks, alternating cantilevers and a curved waist',() => {
  const [sail,steps,terraces,oval] = [0,1,2,3].map(i => profile(build(i).children[0],part.glass));
  assert.ok(sail.at(-1).center-sail[0].center>2);
  assert.ok(sail.at(-1).width<sail[0].width*.63);
  assert.ok(new Set(steps.map(row=>row.width.toFixed(2))).size>=4);
  assert.ok(steps.every((row,i)=>i===0 || row.width<=steps[i-1].width));
  const sides = terraces.map(row=>Math.sign(row.center));
  assert.equal(sides.filter((s,i)=>i>0 && s!==sides[i-1]).length,3);
  assert.ok(Math.max(...oval.map(row=>row.width))>oval[0].width*1.17);
  assert.ok(oval.at(-1).width<oval[0].width*.74);
});

test('The entrance is clear, the lobby recessed, planted levels elevated and the roof lit above the scale',() => {
  for (let i=0; i<4; i++) {
    const group = build(i);
    const mesh = group.children[0];
    const {baseY,roofY} = group.userData;
    const pitch = mesh.material.uniforms.storey.value;
    const view = new THREE.Raycaster(new THREE.Vector3(0,baseY+.59*pitch,16),new THREE.Vector3(0,0,-1));
    const [hit] = view.intersectObject(group);
    assert.equal(mesh.geometry.attributes.part.getX(hit.face.a),part.door);
    assert.ok(profile(mesh,part.lobby)[0].front<profile(mesh,part.glass)[0].front);
    const foliage = profile(mesh,part.leaves);
    assert.ok(foliage[0].y>baseY+pitch*2 && foliage.at(-1).y<roofY);
    assert.ok(foliage.at(-1).y-foliage[0].y>pitch*4);
    assert.ok(profile(mesh,part.beacon)[0].y>roofY);
    for (const f of [.0002,.07,.33333,.4693,.69,.8999,.99999]) {
      for (const [x,z] of [[1,0],[-1,0],[0,1],[0,-1]]) {
        const ray = new THREE.Raycaster(new THREE.Vector3(x*16,baseY+(roofY-baseY)*f,z*16),new THREE.Vector3(-x,0,-z));
        const [contact] = ray.intersectObject(group);
        assert.ok(contact && contact.distance<16);
      }
    }
  }
});

test('Changing usage preserves every facade and its registration within the lot',t => {
  for (let i=0; i<4; i++) {
    const first = build(i);
    const {geometry,material} = first.children[0];
    const alternate = build(i,null).children[0];
    for (const [name,attr] of Object.entries(geometry.attributes)) {
      assert.deepEqual(attr.array,alternate.geometry.attributes[name].array);
      assert.ok(attr.array.every(Number.isFinite));
    }
    assert.deepEqual(geometry.index.array,alternate.geometry.index.array);
    assert.equal(alternate.material.uniforms.levelY.value,-1);
    assert.equal(material.uniforms.seed.value,alternate.material.uniforms.seed.value);
    const max = build(i,100,54).children[0].geometry;
    assert.ok(max.index.count/3<12000);
    t.diagnostic('Design '+i+' uses '+geometry.index.count/3+' triangles at street scale and '+max.index.count/3+' at 30 floors');
  }
});

test('Single, paired and complete pages keep the same measured objects in the mirror and the pick list',() => {
  const label = () => new THREE.Mesh(new THREE.PlaneGeometry(1,1),new THREE.MeshBasicMaterial({transparent:true}));
  for (const count of [1,2,3,4,5,6]) {
    const items = Array.from({length:count},(_,i) => ({
      id:'site-'+i,label:'Site '+i,value:50.482,text:'50.482%',state:'measured',
    }));
    const start = count>3 ? 3 : 0;
    const root = new THREE.Group();
    const picks = new Map();
    const phase = {time:{value:0}};
    const panorama = new THREE.Texture();
    skyline({
      root,phase,label,selected:items.at(-1).id,style:'cinematic',
      textures:{acquire:name=>name==='metropolitan' ? panorama : null},
      exhibit:{kind:'skyline',id:'quota-skyline',items:items.slice(start),start,max:100},
      pick(node,item) { picks.set(node,item); },
      animate(frame) { frame(1); },prepareView() {},tick() {},
    });
    root.updateMatrixWorld(true);
    const meters = root.children.filter(node=>node.userData.levelY!==undefined);
    assert.equal(meters.length,count-start);
    for (const [i,group] of meters.entries()) {
      const [mesh] = group.children;
      assert.equal(group.children.length,1);
      assert.equal(mesh.material.uniforms.design.value,(i+start)%4);
      assert.ok(mesh.layers.isEnabled(reflections));
      assert.ok(mesh.layers.isEnabled(0));
      const origin = group.localToWorld(new THREE.Vector3(0,group.userData.levelY,9));
      const ray = new THREE.Raycaster(origin,new THREE.Vector3(0,0,-1));
      const [hit] = ray.intersectObject(group);
      assert.equal(picks.get(hit.object.parent),items[start+i]);
      assert.equal(mesh.material.uniforms.panorama.value,panorama);
    }
  }
});

test('the dark cladding, soil, fluted planters and leaves occupy distinct storey bands in all four designs',()=>{
  for(let index=0;index<4;index++) {
    const group=build(index);
    const mesh=group.children[0];
    const { baseY, roofY } = group.userData;
    const storey = mesh.material.uniforms.storey.value;
    const { position, normal, part: kinds } = mesh.geometry.attributes;
    let planterSides = 0, transferSides = 0, planterLids = 0, leafVerts = 0;
    for (let i = 0; i < position.count; i++) {
      const y = position.getY(i), ny = normal.getY(i), kind = kinds.getX(i);
      if (y <= baseY + storey * 1.5 || y >= roofY) continue;
      const fp = ((y - baseY) / storey) % 1;
      if (kind === part.basalt && Math.abs(ny) < .5) {
        if (fp < .35) { assert.ok(fp < .2); planterSides++; }
        else { assert.ok(fp > .84); transferSides++; }
      }
      if (kind === part.bronze && ny > .85 && fp > .05 && fp < .25) planterLids++;
      if (kind === part.leaves) { assert.ok(fp >= .15 && fp <= .72); leafVerts++; }
    }
    assert.ok(planterSides > 0 && transferSides > 0 && planterLids > 0 && leafVerts > 0, `design ${index}`);
  }
});
