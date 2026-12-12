import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createProjection, defaults, landscapeScale } from '../hologram/projection.js';
import { assembly } from '../hologram/stage.js';
import { tower } from '../hologram/worlds/towers.js';

function build({index=1, value=74, max=100, height=34, style='cinematic', selected=true} = {}) {
  const item = {id:'district',value,state:value === null ? 'unavailable' : value > 100 ? 'over' : 'measured'};
  const root = new THREE.Group();
  const time = {value:0};
  let frame, target;
  const group = tower({
    root, phase:{time}, style, selected:selected ? item.id : null, exhibit:{max},
    animate(fn) { frame = fn; },
    pick(node,reading) { target = [node,reading]; },
  }, {item,index,x:3,z:-6,width:11,depth:9,height});
  assert.equal(root.children[0],group);
  assert.equal(target[0],group);
  assert.equal(target[1],item);
  frame(1);
  return {group,frame,time,material:group.children[0].material};
}

test('zero retains the base marker and unavailable has no measured level', () => {
  const zero = build({value:0});
  const unknown = build({value:null});
  assert.equal(zero.group.userData.levelY,zero.group.userData.baseY);
  assert.equal(zero.material.uniforms.levelY.value,zero.group.userData.baseY);
  assert.equal(unknown.group.userData.levelY,null);
  assert.equal(unknown.group.userData.value,null);
  assert.ok(unknown.material.uniforms.levelY.value<0);
});

test('fractional usage and overage share an exact scale including the 100 percent boundary', () => {
  for (const max of [100,372.872]) {
    for (const value of [0,.021,32.675,99.98,100,100.001,201.8,372.872].filter(n => n<=max)) {
      const {group,material} = build({value,max});
      const {baseY,roofY,levelY,limitY} = group.userData;
      assert.ok(baseY>0 && roofY<34);
      assert.equal(group.userData.value,value);
      assert.ok(Math.abs((levelY-baseY)/(roofY-baseY)*max-value)<1e-10);
      assert.ok(Math.abs((limitY-baseY)/(roofY-baseY)*max-100)<1e-10);
      assert.equal(material.uniforms.levelY.value,levelY);
      assert.equal(material.uniforms.limitY.value,limitY);
      assert.equal(material.uniforms.over.value,Number(value>100));
    }
  }
});

test('four different facades fit their lots, have finite unit normals and remain pickable', () => {
  const outlines = new Set();
  for (let index=0; index<4; index++) {
    const {group} = build({index,height:54});
    const box = new THREE.Box3().setFromObject(group);
    assert.ok(box.min.x>=-2.50001 && box.max.x<=8.50001);
    assert.ok(box.min.z>=-10.50001 && box.max.z<=-1.49999);
    assert.equal(box.min.y,0);
    assert.equal(box.max.y,54);
    assert.equal(group.children.length,1);
    const {geometry} = group.children[0];
    assert.ok(geometry.index.count/3<12000);
    const {normal,position} = geometry.attributes;
    const vector = new THREE.Vector3();
    for (let i=0; i<normal.count; i++) {
      assert.ok(Math.abs(vector.fromBufferAttribute(normal,i).length()-1)<1e-5);
    }
    outlines.add(position.array.slice(0,48).join(','));
    for (const [x,z] of [[1,0],[0,1],[-1,0],[0,-1]]) {
      const ray = new THREE.Raycaster(new THREE.Vector3(3+20*x,24,-6+20*z),new THREE.Vector3(-x,0,-z));
      const [hit] = ray.intersectObject(group);
      assert.ok(hit && hit.distance<20);
    }
  }
  assert.equal(outlines.size,4);
});

test('reveal stays seated and reversible while the stage clock drives roof lights', () => {
  const {group,material,frame,time} = build();
  const reading = {...group.userData};
  const box = new THREE.Box3();
  for (const t of [0,.25,.7,1,.5,0,1]) {
    frame(t);
    box.setFromObject(group);
    assert.equal(box.min.y,0);
    assert.ok(box.max.y>0 && box.max.y<=34);
    assert.deepEqual(group.userData,reading);
    if (t===1) assert.equal(box.max.y,34);
    if (t===0 || t===1) assert.equal(material.uniforms.reveal.value,t);
  }
  time.value = 8;
  assert.equal(material.uniforms.time.value,8);
});

test('finishes and selection reuse one shader program source', () => {
  const {material} = build();
  for (const [index,style] of ['cinematic','sculpted','mechanical','holographic'].entries()) {
    const next = build({index,style,selected:false}).material;
    assert.equal(next.vertexShader,material.vertexShader);
    assert.equal(next.fragmentShader,material.fragmentShader);
    assert.equal(next.uniforms.finish.value,index);
    assert.equal(next.uniforms.chosen.value,0);
    assert.equal(material.uniforms.chosen.value,1);
  }
});

function skylineView(t, values) {
  const items = values.map((value,i) => ({
    id:String(i), value, state:'measured', label:'Reading '+i, text:value+'%',
    owner:i===1 ? '' : 'Owner '+i, provider:'Service', series:'Weekly',
  }));
  const chart = {kind:'skyline',id:'skyline',items,max:100};
  const model = assembly(chart,'0','cinematic',true,(text,width,height) => {
    const ink = new THREE.Mesh(new THREE.PlaneGeometry(width,height));
    ink.userData.text = text;
    return ink;
  });
  t.after(() => model.dispose());
  const world = new THREE.Group();
  world.add(model.root);
  const cards = model.root.children.filter(node => node.name==='Skyline reading');
  const leaders = model.root.children.filter(node => node.isLine);
  assert.equal(cards.length,items.length);
  assert.equal(leaders.length,items.length);
  const projection = createProjection();
  const size = {width:667,height:949,bufferWidth:1334,bufferHeight:1898};
  function frame(eye,options) {
    const config = {...defaults,mode:'duo',stripMm:6,...options};
    const passes = projection.update({...size,config,eye});
    Object.assign(model.phase,{config,passes,folded:config.mode==='duo'});
    model.phase.scale.value = landscapeScale(config,model,size);
    world.scale.setScalar(model.phase.scale.value);
    world.updateMatrixWorld(true);
    model.prepareView(passes[0].camera.position);
    model.root.updateMatrixWorld(true);
    return passes;
  }
  function check(eye,options,pick) {
    const passes = frame(eye,options);
    return cards.map((card,i) => {
      const glass = card.getObjectByName('Rain glass');
      const leader = leaders[i];
      assert.ok(card.visible && leader.visible);
      for (const end of [1,2]) {
        const point = new THREE.Vector3().fromBufferAttribute(leader.geometry.attributes.position,end);
        glass.worldToLocal(leader.localToWorld(point));
        assert.ok(Math.abs(point.x)<glass.geometry.parameters.width/2);
        assert.ok(Math.abs(point.y+glass.geometry.parameters.height/2)<1e-5 && Math.abs(point.z)<1e-5);
      }
      const pass = passes.find(({camera}) => Math.abs(glass.getWorldPosition(new THREE.Vector3()).project(camera).y)<1);
      assert.ok(pass,JSON.stringify({eye,options,i}));
      for (const node of card.children) {
        const corners = node.geometry.attributes.position;
        for (let j=0;j<corners.count;j++) {
          const p = new THREE.Vector3().fromBufferAttribute(corners,j).applyMatrix4(node.matrixWorld);
          assert.ok(p.z>=0);
          p.project(pass.camera);
          assert.ok(Math.max(Math.abs(p.x),Math.abs(p.y),Math.abs(p.z))<1,JSON.stringify({eye,options,i,p}));
        }
        if (pick) {
          const p = node.getWorldPosition(new THREE.Vector3()).project(pass.camera);
          const x = size.width*(1+p.x)/2;
          const y = size.height*(1-(pass.y+pass.height*(1+p.y)/2)/size.bufferHeight);
          assert.equal(model.pick(projection,x,y),items[i]);
        }
      }
      return {panel:passes.indexOf(pass),position:card.position.clone()};
    });
  }
  return {cards,leaders,frame,check,select:id=>model.retarget(chart,id)};
}

test('Skyline keeps the complete 43% and 56% readings and their leaders clear of a 6 mm fold during sway', t => {
  const {check,select} = skylineView(t,[43,90,56]);
  let previous;
  for (let step=-50;step<=50;step++) {
    if (!step) assert.ok(select('2'));
    const current = check({x:step,y:260+step,z:350-step}, {},step%20===0);
    if (previous) current.forEach(({panel,position},i) => {
      assert.equal(panel,previous[i].panel);
      assert.ok(position.distanceTo(previous[i].position)<.3);
    });
    previous = current;
  }
});

test('Skyline fits both panels at calibration limits and restores flat and uninterrupted views', t => {
  const {cards,leaders,frame,check} = skylineView(t,[0,43,100]);
  const original = () => cards.map((card,i) => [card.position.toArray(),...leaders[i].geometry.attributes.position.array]);
  const home = original();
  for (const x of [-70,70]) for (const y of [180,380]) for (const z of [240,490]) {
    for (const options of [
      {angle:90,widthMm:80,heightMm:95,hinge:.4},
      {angle:150,widthMm:190,heightMm:95,hinge:.6},
      {angle:105,widthMm:190,heightMm:220,hinge:.4,stripMm:.1},
    ]) {
      const cards = check({x,y,z},options,true);
      assert.deepEqual(cards.map(card=>card.panel),[1,0,0]);
    }
    frame({x,y,z},x<0 ? {stripMm:0} : {mode:'flat'});
    assert.deepEqual(original(),home);
    assert.ok(leaders.every(line=>line.material.depthTest));
  }
});
