import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { inflateRawSync } from 'node:zlib';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { canyon } from '../hologram/worlds/canyon.js';
import { assembly } from '../hologram/stage.js';
import { createProjection, fitScale, landscapeScale } from '../hologram/projection.js';
import { firmament } from '../hologram/worlds/firmament.js';

function scene(t) {
  const items = Array.from({length:9},(_,at)=>[46,.01,53.99].map((value,row)=>({
    at, row, value, id:at+'-'+row, label:'Day '+at, state:'measured',
  }))).flat();
  const root = new THREE.Group(), cleanup = [], time = {value:0};
  canyon({
    root, phase:{time}, style:'cinematic', selected:'3-1', exhibit:{items,max:100,id:'daily'},
    color:()=> '#259de8', label:()=>new THREE.Mesh(new THREE.PlaneGeometry(6,2)),
    animate:fn=>fn(1), tick:fn=>fn(0), pick:()=>{}, release:fn=>cleanup.push(fn),
  });
  t.after(()=>{
    const resources = new Set(root.children.flatMap(node=>[node.geometry,node.material]));
    resources.forEach(resource=>resource.dispose());
    cleanup.forEach(fn=>fn());
  });
  return {root,time};
}

test('wind-carved necks and caps vary by day and the thin bed shares both rock contours',t=>{
  const {root} = scene(t);
  const profiles = new Set();
  for (const node of root.children.filter(node=>node.name==='Navajo sandstone')) {
    const {position,stone,occlusion} = node.geometry.attributes;
    const rings = new Map();
    for (let i=0;i<position.count;i++) {
      const y = position.getY(i);
      if (!rings.has(y)) rings.set(y,[[],[],[]]);
      rings.get(y)[stone.getX(i)].push([position.getX(i),position.getZ(i)]);
      assert.ok(occlusion.getX(i)>0 && occlusion.getX(i)<=1);
    }
    for (const [i,total] of [46,46.01].entries()) {
      const layers = rings.get(Math.fround(.35*total));
      assert.ok(layers[i].length>2);
      assert.deepEqual(layers[i],layers[i+1]);
    }
    const widths = [...rings.values()].map(layers=>{
      const xs = layers.flat().map(([x])=>x);
      return Math.max(...xs)-Math.min(...xs);
    });
    const neck = Math.min(...widths.slice(0,-2));
    assert.ok(Math.max(...widths.slice(-4))>neck+.2);
    profiles.add(widths.map(w=>Math.round(w*2)).join(','));
  }
  assert.equal(profiles.size,9);
});

test('solid scenery stays below sightlines to the survey from every side of the basin',t=>{
  const {root} = scene(t);
  for (const name of ['Painted dunes','Painted cliffs','Yucca and scree']) {
    const mesh = root.getObjectByName(name);
    assert.equal(mesh.userData.light,true);
    const {position} = mesh.geometry.attributes;
    for (let i=0;i<position.count;i++) {
      const dx = Math.max(0,Math.abs(position.getX(i))-36);
      const dz = Math.max(0,Math.abs(position.getZ(i))-14);
      assert.ok(position.getY(i)<.31*Math.hypot(dx,dz),name+' vertex '+i);
    }
  }
  const {position,normal} = root.getObjectByName('Painted cliffs').geometry.attributes;
  const banks = new Set();
  for (let i=0;i<position.count;i++) {
    if (position.getY(i)<6 || Math.abs(normal.getY(i))>.35) continue;
    const x = position.getX(i), z = position.getZ(i);
    banks.add([Math.sign(x),Math.sign(z),Math.hypot(x,z)>100].join(','));
  }
  assert.equal(banks.size,8);
});

test('bent wind sheets share a single clock, noise map and transparent draw',t=>{
  const {root,time} = scene(t);
  const wind = root.getObjectByName('Crosswind');
  const {position,seed} = wind.geometry.attributes;
  const sheets = new Map();
  for (let i=0;i<position.count;i++) {
    if (!sheets.has(seed.getX(i))) sheets.set(seed.getX(i),new Set());
    sheets.get(seed.getX(i)).add(position.getZ(i));
  }
  assert.ok(sheets.size>1);
  for (const depths of sheets.values()) assert.ok(depths.size>4);
  assert.equal(wind.material.uniforms.time,time);
  assert.equal(wind.material.forceSinglePass,true);
  assert.equal(wind.material.depthWrite,false);
  const grain = wind.material.uniforms.grain.value;
  for (const name of ['Navajo sandstone','Painted dunes','Painted cliffs']) {
    assert.equal(root.getObjectByName(name).material.uniforms.grain.value,grain);
  }
  const decor = root.children.filter(mesh=>mesh.userData.light);
  assert.equal(decor.filter(mesh=>mesh.name==='Crosswind').length,1);
  assert.ok(decor.reduce((sum,{geometry})=>sum+(geometry.index||geometry.attributes.position).count/3,0)<32000);
});

function survey(t) {
  const items = Array.from({length:9},(_,at)=>[31,at%2 ? 0 : null,31].map((value,row)=>({
    at, row, value, id:at+'-'+row, label:'Dec '+(at+1), state:value===null ? 'unavailable' : 'measured',
    stackTotal:'$62.00',
  }))).flat();
  const rig = assembly({id:'daily',kind:'stack',items,max:100},'3-0','cinematic',true,(text,w,h,options)=>{
    const mat = new THREE.MeshBasicMaterial({map:new THREE.Texture()});
    const plate = new THREE.Mesh(new THREE.PlaneGeometry(w,h),mat);
    plate.userData = {text,secondary:options.secondary};
    return plate;
  });
  const sky = firmament({});
  const world = new THREE.Group();
  world.add(rig.root);
  let disposed = 0;
  rig.sky.addEventListener('dispose',()=>disposed++);
  t.after(()=>{
    sky.restore();
    sky.group.geometry.dispose();
    sky.group.material.dispose();
    rig.dispose();
    assert.equal(disposed,1);
  });
  function view(folded,overviewEye) {
    const [width,height] = folded ? [1252,1780] : [960,1280];
    const projection = createProjection();
    const passes = projection.update({
      width,height,bufferWidth:width,bufferHeight:height,config:{mode:folded?'duo':'flat'},eye:overviewEye,
      framing:{kind:'stack',points:rig.points,top:0,bottom:height},
    });
    const eye = passes[0].camera.position;
    const scale = overviewEye ? landscapeScale({mode:'duo'},rig,{height,bottom:height}) : fitScale();
    world.scale.setScalar(folded ? scale : 1);
    rig.phase.folded = folded;
    sky.set(rig,0,true,folded);
    assert.equal(sky.group.material,rig.sky);
    function frame(time,enabled=true) {
      rig.phase.enabled = enabled;
      rig.phase.time.value = enabled ? time : 0;
      rig.tick();
      rig.prepareView(eye);
      world.updateMatrixWorld(true);
    }
    frame(0);
    function project(point) {
      const pass = passes[folded && point.y*eye.z<point.z*eye.y ? 1 : 0];
      const clip = point.clone().project(pass.camera);
      return new THREE.Vector2((1+clip.x)*width/2,height-pass.y-pass.height*(1+clip.y)/2);
    }
    return {frame,project,projection,width,height,eye,camera:passes[0].camera};
  }
  return {rig,view,items};
}

test('native canyon scenery replays the same draws, shadows and motion on a different survey',t=>{
  t.after(()=>scenerySource(undefined));
  const {directory,bytes} = bakeScenery(()=>scene(t),{packed:true});
  for (const key of ['aerostat','basin/dunes','basin/cliffs','basin/brush','basin/wind','desert-shade']) {
    assert.ok(directory[key],key);
  }
  function replay() {
    const {rig,view,items} = survey(t);
    const floor = rig.root.getObjectByName('Painted dunes').material.uniforms;
    const pins = rig.root.getObjectByName('Survey markers');
    const matrix = new THREE.Matrix4();
    pins.getMatrixAt(3,matrix);
    const hash = createHash('sha256');
    for (const map of [floor.grain,floor.sceneryDepth,floor.depths]) hash.update(map.value.image.data);
    for (const folded of [false,true]) {
      const {frame,project,projection} = view(folded);
      for (const [time,enabled] of [[0,true],[37,true],[37,false]]) {
        frame(time,enabled);
        hash.update(JSON.stringify([floor.aerostats.value,floor.foreshorten.value,rig.sky.uniforms.dip.value]));
        for (const node of rig.root.children) {
          const {geometry,material} = node;
          hash.update(JSON.stringify([node.name,node.visible,node.matrixWorld.elements,geometry.drawRange,
            material.vertexShader,material.fragmentShader]));
          for (const attr of [...Object.values(geometry.attributes),geometry.index,node.instanceMatrix]) {
            if (attr) hash.update(attr.array);
          }
        }
        const pin = project(new THREE.Vector3().applyMatrix4(matrix).applyMatrix4(pins.matrixWorld));
        assert.equal(rig.pick(projection,pin.x,pin.y),items[10]);
      }
    }
    return hash.digest('hex');
  }
  const procedural = replay();
  installScenery(directory,(start,size,packed)=>{
    const data = bytes.subarray(start,start+(packed || size));
    return new Uint8Array(packed ? inflateRawSync(data) : data);
  });
  assert.equal(replay(),procedural);
});

test('the folded overview sees through the east mesa between thick piers and below a solid roof',t=>{
  const {rig,view} = survey(t);
  const cliff = rig.root.getObjectByName('Painted cliffs');
  const floor = rig.root.getObjectByName('Painted dunes');
  const compression = cliff.material.uniforms.foreshorten;
  assert.equal(floor.material.uniforms.foreshorten,compression);
  const material = new THREE.MeshBasicMaterial({side:THREE.DoubleSide});
  t.after(()=>material.dispose());
  function site(x,y,z) {
    const k = 1-compression.value*Math.max(0,1-60/Math.hypot(x,z));
    return new THREE.Vector3(k*x,y,k*z);
  }
  function terrain(mesh) {
    const geometry = mesh.geometry.clone();
    t.after(()=>geometry.dispose());
    const {position} = geometry.attributes;
    for (let i=0;i<position.count;i++) {
      site(position.getX(i),position.getY(i),position.getZ(i)).toArray(position.array,i*3);
    }
    return new THREE.Mesh(geometry,material);
  }
  for (const [y,z] of [[260,350],[310,350],[380,350],[380,240],[380,490]]) {
    const {camera,eye,project,width} = view(true,new THREE.Vector3(0,y,z));
    const local = rig.root.worldToLocal(eye.clone());
    const top = new THREE.Vector3(0,1,.5).unproject(camera).sub(eye).normalize();
    assert.ok(rig.sky.uniforms.dip.value+Math.asin(top.y)>.026);
    const rock = terrain(cliff), sand = terrain(floor);
    function probe(x,h) {
      const target = site(x,h,-99);
      const screen = project(target.clone().applyMatrix4(rig.root.matrixWorld));
      assert.ok(screen.x>width/2 && screen.x<width && screen.y>0);
      const ray = new THREE.Raycaster(local,target.clone().sub(local).normalize());
      const ground = ray.intersectObject(sand)[0];
      assert.ok(ground.distance>local.distanceTo(target));
      const hits = ray.intersectObject(rock);
      if (hits.length) assert.ok(hits[0].distance<ground.distance);
      return hits;
    }
    for (let x=34;x<=42;x+=2) {
      for (const h of [6,9,11]) assert.equal(probe(x,h).length,0);
    }
    for (const [x,h] of [[26,10],[38,18],[52,10]]) {
      const hits = probe(x,h);
      assert.ok(hits.length>=2);
      assert.ok(hits.at(-1).distance-hits[0].distance>(h===18 ? 3 : 8));
    }
  }
  view(false);
  assert.equal(compression.value,0);
});

test('both balloon envelopes clear the top of the folded overview throughout a drift cycle',t=>{
  const {rig,view} = survey(t);
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>rig.root.getObjectByName(name));
  const {position} = fleet[0].geometry.attributes;
  const vertex = new THREE.Vector3();
  for (const [y,z] of [[260,350],[310,350],[380,240],[380,490]]) {
    const {frame,project} = view(true,new THREE.Vector3(0,y,z));
    for (let time=0;time<=135;time+=3) {
      frame(time);
      for (const node of fleet) {
        assert.ok(node.visible);
        for (let i=0;i<position.count;i++) {
          vertex.fromBufferAttribute(position,i).applyMatrix4(node.matrixWorld);
          assert.ok(project(vertex).y>0);
        }
      }
    }
  }
});

test('the survey keeps total, date, marker and mesa aligned with a level baseline on both displays',t=>{
  const {rig,view,items} = survey(t);
  const labels = rig.root.children.filter(m=>m.name==='Survey label');
  const mesas = rig.root.children.filter(m=>m.name==='Navajo sandstone');
  const pins = rig.root.getObjectByName('Survey markers');
  const matrix = new THREE.Matrix4();
  for (const folded of [false,true]) {
    const {project,projection,width,height} = view(folded);
    let previous = 0;
    for (const [i,label] of labels.entries()) {
      const corners = Array.from({length:4},(_,k)=>project(new THREE.Vector3()
        .fromBufferAttribute(label.geometry.attributes.position,k).applyMatrix4(label.matrixWorld)));
      const left = Math.min(...corners.map(p=>p.x)), right = Math.max(...corners.map(p=>p.x));
      assert.ok(left>previous+2 && right<width);
      assert.ok(corners.every(p=>p.y>0 && p.y<height));
      assert.ok(Math.abs(corners[0].y-corners[1].y)<1);
      const base = project(mesas[i].getWorldPosition(new THREE.Vector3()));
      assert.ok(Math.abs(.5*(left+right)-base.x)<.17*(right-left));
      assert.equal(label.userData.secondary,'$62.00');
      assert.equal(label.material.uniforms.chosen.value,+(i===3));
      pins.getMatrixAt(i,matrix);
      const center = project(new THREE.Vector3().applyMatrix4(matrix).applyMatrix4(pins.matrixWorld));
      assert.ok(center.x>left && center.x<right && center.y<corners[0].y);
      assert.equal(rig.pick(projection,center.x,center.y),items[3*i+1]);
      previous = right;
    }
  }
});

test('the horizon clears the basin and both drifting baskets stay behind the readings',t=>{
  const {rig,view} = survey(t);
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>rig.root.getObjectByName(name));
  const sand = rig.root.getObjectByName('Painted dunes').material.uniforms;
  const cliffs = rig.root.getObjectByName('Painted cliffs').material.uniforms;
  assert.equal(sand.aerostats,cliffs.aerostats);
  assert.equal(rig.sky.uniforms.grain.value,sand.grain.value);
  assert.equal(rig.sky.uniforms.time,rig.phase.time);
  assert.equal(fleet[0].geometry,fleet[1].geometry);
  const {position,panel} = fleet[0].geometry.attributes;
  const basket = new THREE.Box3();
  for (let i=0;i<panel.count;i++) {
    if (panel.getX(i)===1) basket.expandByPoint(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  assert.ok(basket.getSize(new THREE.Vector3()).toArray().every(length=>length>1));
  for (const folded of [false,true]) {
    const {frame,eye,project,camera,width} = view(folded);
    const local = rig.root.worldToLocal(eye.clone());
    const dip = rig.sky.uniforms.dip.value;
    const top = new THREE.Vector3(0,1,.5).unproject(camera).sub(eye).normalize();
    assert.ok(dip+Math.asin(top.y)>(folded ? .065 : .15));
    const start = fleet.map(node=>node.position.clone());
    for (let time=0;time<=135;time+=3) {
      frame(time);
      for (const [i,node] of fleet.entries()) {
        assert.ok(node.visible && node.userData.light);
        assert.equal(node.material.uniforms.time,rig.phase.time);
        const shadow = sand.aerostats.value[i];
        assert.deepEqual(shadow.toArray(),[...node.position.toArray(),node.scale.x]);
        const center = project(node.getWorldPosition(new THREE.Vector3()));
        const label = project(rig.root.getObjectByName('Survey label').getWorldPosition(new THREE.Vector3()));
        assert.ok(center.x>0 && center.x<width && center.y>0 && center.y+150<label.y);
        assert.ok(local.x*node.position.x+local.z*node.position.z<0);
      }
    }
    assert.ok(fleet.every((node,i)=>node.position.distanceTo(start[i])>1));
    frame(39,false);
    assert.deepEqual(fleet.map(node=>node.position),start);
    rig.prepareView(new THREE.Vector3(0,70,-160));
    assert.ok(fleet.every(node=>!node.visible));
    assert.ok(sand.aerostats.value.every(center=>center.w===0));
  }
});
