import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createProjection, defaults, landscapeScale } from '../hologram/projection.js';
import { assembly, createWorld } from '../hologram/stage.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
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

test('Seated tabletop towers keep the raised reading, its full nameplate and its matching hit on the upright pane',t=>{
  const {check,leaders,cards,frame}=skylineView(t,[43,78,56]);
  const eye={x:0,y:314,z:223};
  frame(eye,{});
  const initial=leaders.map(line=>line.geometry.attributes.position.getY(0));
  for(const angle of [111.13,121.71,134.06]) for(const x of [-70,-30,0,30,70]) {
    const labels=check({...eye,x},{tabletop:true,angle},true);
    assert.deepEqual(labels.map(label=>label.panel),[0,0,0]);
    for(const [index,line] of leaders.entries()) {
      assert.ok(Math.abs(line.geometry.attributes.position.getY(0)-initial[index]*1.49)<.0001);
      assert.ok(cards[index].getObjectByName('Rain glass').material.uniforms.opacity.value>.6);
    }
  }
  frame(eye,{stripMm:0});
  assert.deepEqual(leaders.map(line=>line.geometry.attributes.position.getY(0)),initial);
});

test('a seated lean reveals the tower sides while keeping the doorsteps, foundations and distant roofs fixed',t=>{
  const chart=exhibit('skyline');
  const {scene,stage,frame,size,display}=foldedWorld(t,chart,1);
  const towers=[],plates=[];
  scene.traverse(node=>{
    if(node.userData.roofY) towers.push(node);
    if(node.name==='Skyline reading') plates.push(node);
  });
  assert.equal(towers.length,3);
  assert.equal(plates.length,3);
  const district=scene.getObjectByName('Outer boroughs').material.uniforms;
  const plaza=scene.getObjectByName('Rain garden').material.uniforms;
  for(const seat of [{x:0,y:314,z:223},{x:0,y:420,z:208}]) {
    const render=x=>frame({...seat,x},0,134.06,0,seat);
    render(0);
    const reference=district.viewer.value.clone();
    const roofs=towers.map(t=>t.localToWorld(new THREE.Vector3(0,t.userData.roofY,0)));
    const bases=towers.map(t=>t.getWorldPosition(new THREE.Vector3()));
    const initial=roofs.map(display),feet=bases.map(display);
    for(const x of [-90,-60,0,60,90]) {
      render(x);
      assert.ok(district.viewer.value.equals(reference));
      for(const [i,tower] of towers.entries()) {
        const {roofY,door}=tower.userData;
        assert.equal(door,plaza.foundations.value[i].w);
        const point=tower.localToWorld(new THREE.Vector3(0,roofY,0));
        assert.ok(point.distanceTo(roofs[i])<1e-7);
        assert.ok(Math.abs(display(bases[i])[0]-feet[i][0])<1e-7);
        const slide=(initial[i][0]-display(point)[0])*size.width;
        assert.ok(Math.abs(slide)<51);
        if(i===1) assert.ok(Math.abs(slide)/size.width<.079);
        if(x) assert.ok(slide*Math.sign(x)>15);
        const plate=plates[i].getObjectByName('Rain glass').getWorldPosition(new THREE.Vector3());
        assert.equal(stage.point(...display(plate))?.item,chart.items[i]);
      }
    }
  }
});

test('At a low side angle every account and its window stay visible on separate tappable plates',t=>{
  const items=['Studio','Personal','Work'].map((owner,i)=>({
    id:'reading-'+i,owner,provider:['Claude','Codex','Gemini'][i],series:['5h','Weekly','Daily'][i],
    state:'measured',value:[43,78,56][i],text:[43,78,56][i]+'%',label:owner,
  }));
  let scene,upper;
  const stage=createWorld({
    init(root){scene=root;},
    textures:{acquire:()=>null,dispose(){}},
    measure:()=>({width:1003,height:1426,bufferWidth:2006,bufferHeight:2852,top:112,bottom:1426}),
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    begin(_,passes){upper=passes[0];},reflect(){},draw(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  stage.resize();
  stage.set({id:'quota-skyline',kind:'skyline',max:100,items},items[1].id,'cinematic',true,'entry');
  const cards=scene.getObjectsByProperty('name','Skyline reading');
  assert.equal(cards.length,3);
  let last;
  for(let step=0;step<=120;step++){
    const yaw=286+step*.01;
    const config={...defaults,mode:'duo',angle:111.13,auto:true,bendRadius:3.1*360/(68.87*Math.PI),tabletop:true};
    stage.frame(config,{x:-90,y:314,z:145},1,10,true,16,{angle:yaw*Math.PI/180});
    const p=cards[1].getObjectByName('Rain glass').getWorldPosition(new THREE.Vector3()).project(upper.camera);
    if(last) assert.ok(last.distanceTo(p)*502<2);
    last=p;
  }
  const seats=[111.13,134.06].flatMap(angle=>[-90,0,90].map(x=>[angle,x,314,145]));
  seats.push([111.13,-106,184,138],[134.06,-115,150,650],[90,115,600,120],[91,-115,650,120]);
  const turns=Array.from({length:48},(_,i)=>i*7.5);
  for(const [angle,x,y,z] of seats) for(const yaw of [...turns,...turns.map(a=>a+1.5)]) {
    const beta=(180-angle)*Math.PI/360;
    const config={...defaults,mode:'duo',angle,auto:true,bendRadius:3.1/beta,tabletop:true};
    const seat={x:0,y,z};
    stage.frame({...config,seat},{x,y,z},1,10,true,16,{angle:yaw*Math.PI/180});
    const spans=[];
    cards.forEach((card,i)=>{
      assert.ok(card.visible);
      const glass=card.getObjectByName('Rain glass');
      const bounds=new THREE.Box3();
      for(let j=0;j<4;j++){
        const point=new THREE.Vector3().fromBufferAttribute(glass.geometry.attributes.position,j);
        bounds.expandByPoint(glass.localToWorld(point).project(upper.camera));
      }
      const minimum=-1+2*3.1/(upper.farMm-upper.nearMm);
      const maximum=1-2*config.heightMm*112/1426/(upper.farMm-upper.nearMm);
      assert.ok(bounds.min.y>minimum && bounds.max.y<maximum,[angle,x,yaw,i,bounds.min.y,bounds.max.y].join('/'));
      for(const other of spans) assert.ok(other.max.x<bounds.min.x || other.min.x>bounds.max.x || other.max.y<bounds.min.y || other.min.y>bounds.max.y,[angle,x,yaw,i].join('/'));
      spans.push(bounds);
      for(const node of card.children) {
        const p=node.getWorldPosition(new THREE.Vector3()).project(upper.camera);
        const start=config.bendRadius*(Math.tan(beta)-beta);
        const h=upper.nearMm+(1+p.y)*.5*(upper.farMm-upper.nearMm)-start;
        assert.ok(h>3.1 && h<config.heightMm*(.5-112/1426),[angle,x,yaw,i,h].join('/'));
        assert.equal(stage.point(.5+p.x*upper.halfWidthMm/config.widthMm,.5-h/config.heightMm)?.item,items[i],[angle,x,yaw,i].join('/'));
      }
    });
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
