import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { canyon } from '../hologram/worlds/canyon.js';

function build(values, style='cinematic', id='daily', selected='0-1', labels=[], step=86400000) {
  const items = values.flatMap((day,i) => day.map((value,row) => ({
    id:i+'-'+row, label:labels[i]||'DEC '+(11+i), at:i*step, end:(i+1)*step,
    value, row, state:value===null ? 'unavailable' : 'measured',
  })));
  const root = new THREE.Group(), picks = new Map();
  const animations = [], ticks = [], cleanup = [];
  const phase = {time:{value:0}};
  canyon({
    root, phase, style, selected, exhibit:{id,items,max:100},
    color:()=> '#55ccee',
    label:(text,w,h) => {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w,h));
      mesh.userData.text = text;
      return mesh;
    },
    pick:(mesh,resolve)=>picks.set(mesh,resolve),
    animate:fn=>animations.push(fn),
    release:fn=>cleanup.push(fn),
    tick:fn=>ticks.push(fn),
  });
  function frame(t,time=0) {
    phase.time.value = time;
    for (const tick of ticks) tick(time);
    for (const fn of animations) fn(t);
    root.updateMatrixWorld(true);
  }
  function pick(x,y,z=55) {
    const ray = new THREE.Raycaster(new THREE.Vector3(x,y,z),new THREE.Vector3(0,0,-1));
    const hit = ray.intersectObject(root).find(h=>h.object.visible);
    assert.ok(hit, 'miss at '+[x,y,z]);
    return picks.get(hit.object)(hit);
  }
  frame(1);
  return {root,items,pick,frame,cleanup,mesas:root.children.filter(n=>n.name==='Navajo sandstone')};
}

for (const style of ['cinematic','mechanical','sculpted','holographic']) {
  test(style+' sandstone grows from zero and preserves exact layer boundaries and targets',()=>{
    const {mesas,frame,pick,items} = build([[.01,35,64.99],[90,0,null]],style);
    assert.equal(mesas.length,2);
    const [left,right] = mesas;
    for (const t of [0,.33,.72,1]) {
      frame(t);
      for (const mesa of mesas) {
        const box = new THREE.Box3().setFromObject(mesa);
        assert.equal(box.min.y,0);
        assert.ok(box.max.y<=35);
      }
    }
    const {position,stone} = left.geometry.attributes;
    let base = 0;
    for (let row=0;row<3;row++) {
      const ys = [];
      for (let i=0;i<position.count;i++) {
        if (stone.getX(i)!==row) continue;
        assert.equal(stone.getZ(i),+(row===1));
        ys.push(position.getY(i));
      }
      const top = base + 35*items[row].value/100;
      assert.ok(Math.abs(Math.min(...ys)-base)<.000003);
      assert.ok(Math.abs(Math.max(...ys)-top)<.000003);
      assert.equal(pick(left.position.x,(base+top)/2),items[row]);
      base = top;
    }
    assert.equal(pick(right.position.x,16),items[3]);
    assert.equal(pick(right.position.x,1.24),items[4]);
    assert.equal(pick(right.position.x+2.37,1.24),items[5]);
  });
}

test('daily survey plates keep the local day or hour legible on a nine-column page',()=>{
  const labels = ['SAT, DEC 12, 2026','WEEK OF SAT, DEC 19','3 WEEKS FROM SAT, DEC 26'];
  const {root} = build(Array.from({length:9},()=>[16]),'cinematic','daily','0-0',labels);
  const plates = root.children.filter(n=>n.name==='Survey label');
  assert.equal(plates.length,9);
  assert.deepEqual(plates.slice(0,3).map(n=>n.userData.text),['DEC 12','DEC 19','DEC 26']);
  const hours = build([[1],[1]],'cinematic','daily','0-0',['SUN, JAN 17 · 1 AM','SUN, JAN 17 · 2 AM'],3600000);
  assert.deepEqual(hours.root.children.filter(n=>n.name==='Survey label').map(n=>n.userData.text),['1 AM','2 AM']);
});

test('zero and unavailable use independent signs and pick lanes with no measured height',()=>{
  const {root,pick,items,mesas} = build([[0,null,0],[null,0,null]]);
  assert.equal(mesas.length,0);
  const markers = root.getObjectByName('Survey markers');
  assert.equal(markers.count,6);
  const matrix = new THREE.Matrix4();
  items.forEach((item,i)=>{
    markers.getMatrixAt(i,matrix);
    assert.equal(pick(matrix.elements[12],matrix.elements[13]),item);
    assert.equal(markers.geometry.attributes.status.getX(i),+(item.value===null));
  });
});

test('four token categories with the same timestamp stay separate for tokens and cost',()=>{
  for (const id of ['tokens','token-cost']) {
    const {mesas,pick,items} = build([[20,35,10,35]],'cinematic',id);
    assert.equal(mesas.length,4);
    mesas.forEach((mesh,i)=>assert.equal(pick(mesh.position.x,2),items[i]));
  }
});

test('full canyon meets the geometry budget and isolates moving scenery from fit and picking',()=>{
  const {root,frame,cleanup,mesas} = build(Array.from({length:9},()=>[.01,.01,99.98]));
  assert.equal(mesas.length,9);
  let triangles = 0, draws = 0;
  for (const mesh of root.children) {
    const geometry = mesh.geometry;
    draws++;
    triangles += Math.min((geometry.index||geometry.attributes.position).count,geometry.drawRange.count)/3*(mesh.count||geometry.instanceCount||1);
    if (mesh.userData.light) {
      const hits = [];
      mesh.raycast(new THREE.Raycaster(),hits);
      assert.equal(hits.length,0);
    } else {
      const box = new THREE.Box3().setFromObject(mesh);
      assert.ok(box.min.x>=-36 && box.max.x<=36 && box.min.z>=-14 && box.max.z<=14);
      assert.ok(box.min.y>=0 && box.max.y<=35);
    }
  }
  assert.equal(root.getObjectsByProperty('name','Painted ledge').length,1);
  assert.ok(draws-1<33,String(draws));
  assert.ok(triangles<70000,String(triangles));
  const flock = root.getObjectByName('Soaring swifts');
  const pose = flock.geometry.attributes.position.array.slice();
  assert.equal(flock.geometry,root.getObjectByName('Swift shadows').geometry);
  frame(1,3);
  assert.notDeepEqual(flock.geometry.attributes.position.array,pose);
  frame(1);
  assert.deepEqual(flock.geometry.attributes.position.array,pose);
  let released = 0;
  mesas[0].material.uniforms.grain.value.addEventListener('dispose',()=>released++);
  for (const fn of cleanup) fn();
  assert.equal(released,1);
});

test('a transparent corner of the round zero marker exposes the mesa behind it',()=>{
  const {pick,items,root} = build([[0,25]]);
  const markers = root.getObjectByName('Survey markers');
  const position = new THREE.Matrix4();
  markers.getMatrixAt(0,position);
  const [x,y] = position.elements.slice(12,14);
  assert.equal(pick(x,y),items[0]);
  assert.equal(pick(x+.91,y+.74),items[1]);
});
