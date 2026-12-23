import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { manipulate, poseModel } from '../hologram/choreography.js';
import { selectionLayer } from '../hologram/selection.js';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

function label(text,width,height,options) {
  const material = new THREE.MeshBasicMaterial({map:new THREE.Texture(),transparent:true,depthWrite:false});
  const plate = new THREE.Mesh(new THREE.PlaneGeometry(width,height),material);
  plate.userData.text = text;
  plate.userData.options = options;
  return plate;
}

const eye = new THREE.Vector3(8,72,243);
function pose(rig, spread=0) {
  rig.phase.time.value = 7;
  poseModel(rig,1,1,false);
  manipulate(rig,.13,.17,spread,false);
  rig.tick();
  rig.placed();
  rig.root.updateMatrixWorld(true);
  rig.prepareView(eye,.84,1330);
  rig.unfold(spread,.13,eye,null,1);
  rig.root.updateMatrixWorld(true);
  rig.expanded.updateMatrixWorld(true);
}

function describe(root) {
  const rows = [];
  root.traverseVisible(mesh=>{
    if (!mesh.material) return;
    const {geometry,material} = mesh;
    const record = {};
    for (const [key,{value}] of Object.entries(material.uniforms ?? {})) {
      if (typeof value === 'number' || typeof value === 'boolean') record[key] = value;
      if (value?.isColor) record[key] = value.getHex();
    }
    rows.push(JSON.stringify([
      mesh.name,mesh.userData.text,mesh.renderOrder,geometry.attributes.position.count,
      mesh.matrixWorld.elements.map(x=>+x.toFixed(5)),material.opacity,record,
    ]));
  });
  return rows.sort();
}

for (const name of ['skyline','columns','ring','ribbon','beams','stack','deck','heat']) {
  test(name+' retains the landscape and matches a fresh selection after moving, raising and opening the readings',t=>{
    const chart=exhibit(name);
    const build = id=>{
      const rig = assembly(chart,id,'cinematic',true,label);
      t.after(()=>rig.dispose());
      return rig;
    };
    const item = chart.items[name==='heat'?5:2];
    const initial = build(chart.items[0].id);
    const fresh = build(item.id);
    const meshes=new Set();
    initial.root.traverse(m=>{if(m.geometry) meshes.add(m.geometry);});
    for (const index of [1,0,1]) {
      pose(initial,.79);
      assert.ok(initial.expanded.children.length);
      assert.ok(initial.retarget(chart,chart.items[index].id));
      assert.equal(initial.expanded.children.length,0);
    }
    assert.ok(initial.retarget(chart,item.id));
    initial.hours?.advance(12000);
    for (const rig of [initial,fresh]) pose(rig);
    const shared=new Set();
    initial.root.traverse(m=>{if (meshes.has(m.geometry)) shared.add(m.geometry);});
    assert.ok(shared.size>0);
    if (name==='deck') assert.deepEqual(initial.points,fresh.points);
    const before=describe(fresh.root), after=describe(initial.root);
    assert.equal(after.length,before.length);
    for (let i=0;i<after.length;i++) assert.equal(after[i],before[i]);
    assert.equal(initial.retarget({...chart,items:[...chart.items]},item.id),false);
    assert.equal(initial.retarget(chart,'nonexistent'),false);
    for (const rig of [initial,fresh]) pose(rig,.92);
    assert.deepEqual(describe(initial.expanded),describe(fresh.expanded));
  });
}

test('switching density and missing data on the summit reuses all trace buffers and exactly one visible cursor',()=>{
  const chart=exhibit('ribbon');
  Object.assign(chart.items[33],{value:null,text:'No data',state:'unavailable'});
  const rig=assembly(chart,chart.items[0].id,'cinematic',true,label);
  const traces = [], ridges = [];
  rig.root.traverse(mesh=>{
    if(mesh.name==='Summit trace') traces.push(mesh);
    if(mesh.name==='Alpine ridge') ridges.push(mesh);
  });
  assert.equal(ridges.length,3);
  assert.equal(traces.length,3);
  const original = traces.map(m=>m.geometry);
  for(const index of [8,48,99,33,34,221,0]) {
    const item = chart.items[index];
    assert.ok(rig.retarget(chart,item.id));
    pose(rig);
    let count=0;
    for (const [i,mesh] of traces.entries()) {
      assert.ok(mesh.parent);
      assert.equal(mesh.geometry,original[i]);
      const {mark,position}=mesh.geometry.attributes;
      assert.equal(mesh.material.uniforms.dominant.value,+(i===item.row));
      assert.equal(ridges[i].material.uniforms.focus,mesh.material.uniforms.dominant);
      for(let k=0;k<mark.count;k+=4) {
        if(mark.getX(k)!==2) continue;
        count++;
        assert.equal(i,item.row);
        const x=(position.getX(k)+position.getX(k+3))/2;
        assert.ok(Math.abs(x-70*((item.col+.5)/80-.5))<.00001);
      }
    }
    assert.equal(count,item.value===null?0:1);
    const labels=[];
    rig.root.traverse(m=>{if(m.userData.text?.includes(item.text)) labels.push(m);});
    assert.equal(labels.length,1);
    assert.equal(labels[0].userData.options.secondary,item.label);
    assert.ok(new THREE.Color(labels[0].userData.options.secondaryColor).equals(ridges[item.row].material.uniforms.tint.value));
  }
  rig.dispose();
});

test('a replacement overlay receives both detail arguments and releases its predecessor',()=>{
  const root=new THREE.Group();
  let choose, detail;
  const calls=[];
  const kit = {root,selected:'a',onSelection:f=>choose=f,retire:n=>n.removeFromParent(),detail:f=>detail=f};
  selectionLayer(kit,part=>{
    part.root.add(new THREE.Group());
    part.detail((scale,pixels)=>calls.push([part.selected,scale,pixels]));
  });
  detail(.8,1200);
  choose('b');
  detail(1,1878);
  assert.equal(root.children.length,1);
  assert.deepEqual(calls,[['a',.8,1200],['b',1,1878]]);
});
