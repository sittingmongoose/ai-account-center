import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { createProjection, defaults, landscapeScale } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { prairie } from '../hologram/worlds/prairie.js';
import { stormFlash } from '../hologram/worlds/farm-clock.js';
import { exhibit } from './browser/optics/samples.js';

const oneLine = text => text.replaceAll('\n',' ');

function scene(rows, max = 160, unit = '%', style = 'cinematic') {
  const root = new THREE.Group();
  const phase = { enabled: true, time: { value: 0 } };
  const animations = [], ticks = [], views = [], targets = new Map(), cleanup = [];
  const items = rows.map((row, i) => ({
    id: 'bin-' + i, label: 'Account ' + i, state: 'measured',
    ...(typeof row === 'number' ? { value: row } : row),
  }));
  prairie({
    root, phase, style, selected: items[0].id, exhibit: { items, max, unit },
    release: fn => cleanup.push(fn),
    label(text, w, h, options) {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w,h), new THREE.MeshBasicMaterial());
      mesh.userData.text = text;
      mesh.userData.options = options;
      return mesh;
    },
    color: () => '#ffa542',
    pick: (node,item) => targets.set(node,item),
    animate: fn => animations.push(fn),
    tick: fn => ticks.push(fn),
    prepareView: fn => views.push(fn),
  });
  function render(t, time = 0, eye = new THREE.Vector3(0,70,190)) {
    phase.time.value = time;
    for (const fn of animations) fn(t);
    for (const fn of ticks) fn(time);
    for (const fn of views) fn(eye);
    root.updateMatrixWorld(true);
  }
  render(1);
  const bins = [...targets.keys()];
  const gauges = bins.map(bin => bin.getObjectByName('Galvanized bin').material.uniforms);
  const labels = [];
  root.traverse(node => { if (node.userData.text) labels.push(oneLine(node.userData.text)); });
  return { root, bins, gauges, phase, render, targets, items, labels, dispose: () => cleanup.forEach(fn => fn()) };
}

test('a silo names the account and its window separately and preserves plain reading labels',t=>{
  const field=scene([
    {value:58, label:'Studio · Weekly',owner:'Studio',provider:'Codex',series:'Weekly'},
    {value:23, label:'Hours billed',series:'Numeric series',text:'$45'},
    {value:null, label:'Claude · Lab · 5h',accountId:'lab',state:'unavailable',text:'No reading'},
  ]);
  t.after(field.dispose);
  const plates=field.bins.map(bin=>bin.getObjectByName('Enamel nameplate').parent.children.slice(1));
  assert.deepEqual(plates.map(([title])=>title.userData.text),['Studio','Hours billed','Lab']);
  assert.deepEqual(plates.map(([title])=>title.userData.options.secondary),['Codex · Weekly',undefined,'Claude · 5h']);
  assert.deepEqual(plates.map(([,reading])=>reading.userData.text),['58%','$45','No reading']);
});

test('the grain elevator retains an accepted explanation when a quota is missing', t => {
  const field=scene([{state:'unavailable', value:null, text:'No quota reported'}]);
  t.after(field.dispose);
  assert.equal(field.gauges[0].known.value,0);
  assert.equal(field.gauges[0].level.value,0);
  assert.ok(field.labels.includes('No quota reported'));
});

test('quota keeps the cross-page scale, cached overages, unavailable and zero distinct', () => {
  const { gauges, labels } = scene([0, { state: 'cached', value: .001 }, 100,
    { state: 'over', value: 125, cached: true }, { state: 'unavailable', value: 88 }]);
  for (const [i, value] of [0,.001,100,125].entries()) {
    assert.equal(gauges[i].known.value,1);
    assert.equal(gauges[i].level.value,value/160*20.8);
    assert.equal(gauges[i].limit.value,13);
  }
  assert.equal(gauges[4].known.value,0);
  assert.equal(gauges[4].level.value,0);
  assert.deepEqual(gauges.map(g => g.cached.value),[0,1,0,1,0]);
  assert.ok(labels.includes('Cached 125%') && labels.includes('Unavailable') && labels.includes('0%'));
  assert.equal(scene([125],160).gauges[0].level.value,gauges[3].level.value);
  assert.equal(scene([25],25).gauges[0].level.value,5.2);
});

test('USD uses the reported maximum without a quota datum or minimum fill', () => {
  const { gauges, labels } = scene([{ value: 0, text: '$0.00' }, 1.25, 2.5, { value: null }],10,'USD');
  assert.deepEqual(gauges.map(g => g.level.value),[0,2.6,5.2,0]);
  assert.deepEqual(gauges.map(g => g.known.value),[1,1,1,0]);
  assert.ok(gauges.every(g => g.limit.value === -1));
  assert.ok(labels.includes('$0.00') && labels.includes('$2.5'));
});

test('reveal moves the reading alone and weather respects reduced motion', () => {
  const { root, bins, gauges, phase, render } = scene([160]);
  const field = root.getObjectByName('Winter wheat');
  const bounds = () => new THREE.Box3().setFromObject(bins[0],true);
  const full = bounds();
  render(0);
  assert.equal(gauges[0].level.value,0);
  assert.ok(full.equals(bounds()));
  render(.5,4);
  assert.equal(gauges[0].level.value,10.4);
  assert.equal(field.material.uniforms.seconds.value,4);
  phase.enabled = false;
  render(.15,5);
  assert.equal(gauges[0].level.value,20.8);
  assert.equal(field.material.uniforms.seconds.value,0);
});

for (const [index,style] of ['cinematic','sculpted','mechanical','holographic'].entries()) {
  test(style + ' silos fit, pick independently and stay within the mobile budget', t => {
    const { root, bins, targets, items, gauges } = scene([0,25,100,105,160],160,'%',style);
    assert.deepEqual([...targets.values()],items);
    assert.equal(gauges[0].finish.value,index);
    for (const bin of bins) {
      const { min, max } = new THREE.Box3().setFromObject(bin,true);
      assert.ok(min.x>=-29 && max.x<=23 && min.y>=0 && max.y<=30 && min.z>=-9 && max.z<=5, JSON.stringify({min,max}));
      const ray = new THREE.Raycaster(new THREE.Vector3(bin.position.x,13,39),new THREE.Vector3(0,0,-1));
      assert.equal(ray.intersectObject(root)[0].object.parent,bin);
    }
    let triangles = 0, draws = 0;
    root.traverse(node => {
      if (!node.isMesh) return;
      if (node.parent === root) {
        assert.equal(node.userData.light,true);
        assert.equal(node.raycast(),undefined);
      }
      const g = node.geometry;
      for (const attr of Object.values(g.attributes)) assert.ok(attr.array.every(Number.isFinite));
      triangles += (g.index?.count ?? g.attributes.position.count)/3*(g.instanceCount ?? 1);
      draws++;
    });
    t.diagnostic(draws+' draws and '+triangles+' triangles');
    assert.ok(draws<29 && triangles<80000);
  });
}

test('nameplates clear the full gauge at low and high viewing angles', () => {
  const { bins, render } = scene([100],100);
  const bin = bins[0];
  const top = new THREE.Vector3(bin.position.x,21.79,bin.position.z+4.3);
  for (const y of [22,70,135,200]) {
    const eye = new THREE.Vector3(bin.position.x,y,133);
    render(1,0,eye);
    const ray = new THREE.Raycaster(eye,top.clone().sub(eye).normalize());
    assert.equal(ray.intersectObject(bin)[0].object.name,'Galvanized bin');
    const bounds = new THREE.Box3().setFromObject(bin,true);
    assert.ok(bounds.max.y<=30 && bounds.max.z<=5.2);
  }
});

test('one filtered field texture serves all crops, distant crowns and steelwork and releases with the page', () => {
  const { root, gauges, render, dispose } = scene([0,25,60,90,100]);
  const map = gauges[0].grainMap.value;
  assert.equal(map.image.data.byteLength,65536);
  assert.equal(map.format,THREE.RedFormat);
  assert.equal(map.minFilter,THREE.LinearMipmapLinearFilter);
  assert.ok(map.generateMipmaps);
  assert.equal(map.wrapS,THREE.RepeatWrapping);
  assert.equal(map.wrapT,THREE.RepeatWrapping);
  for (const name of ['Winter wheat','Prairie and wagon road','Prairie shelterbelts']) {
    assert.equal(root.getObjectByName(name).material.uniforms.grainMap.value,map);
  }
  for (const gauge of gauges) assert.equal(gauge.grainMap.value,map);
  const version = map.version;
  render(1,17.4);
  assert.equal(map.version,version);
  let disposals = 0;
  map.addEventListener('dispose',() => disposals++);
  dispose();
  assert.equal(disposals,1);
});

test('five finishes keep independent enamel plates behind both lines from low through overhead views', () => {
  const { bins, gauges, render } = scene([0,40,70,{ state:'cached', value:115 },{ state:'unavailable' }]);
  assert.equal(new Set(gauges.map(g => g.alloy.value.toArray().join(','))).size,5);
  for (const y of [22,70,135,200]) {
    const eye = new THREE.Vector3(0,y,133);
    render(1,0,eye);
    for (const [i,bin] of bins.entries()) {
      const plate = bin.getObjectByName('Enamel nameplate');
      assert.ok(plate.material.transparent && plate.renderOrder > -20 && plate.renderOrder < 0);
      assert.ok(plate.material.depthWrite && plate.material.blending === THREE.NoBlending);
      assert.equal(plate.material.uniforms.focused,gauges[i].focused);
      const lines = plate.parent.children.filter(child => child.userData.text);
      assert.equal(lines.length,2);
      for (const line of lines) {
        assert.ok(line.userData.options.fit);
        assert.ok(!line.userData.options.background);
        const point = line.getWorldPosition(new THREE.Vector3());
        const caster = new THREE.Raycaster(eye,point.sub(eye).normalize());
        const hits = [...new Set(caster.intersectObjects(bins).map(hit => hit.object.id))];
        assert.equal(hits[0],line.id);
        assert.equal(hits[1],plate.id);
      }
    }
  }
});

test('a moving eye can read the entire grain sign above the hidden strip including missing readings', t => {
  const items = [43, null, 56, 0, 111].map((value,index) => ({
    id:String(index),label:'Silo '+index, value, state:value==null?'unavailable':'measured',
    text:value==null ? 'No quota reported' : value+'%',
  }));
  const chart = {kind:'columns',id:'quota',items,unit:'%',max:111};
  const model = assembly(chart,'1','cinematic',true,(text,w,h) => {
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w,h));
    mesh.userData.text = text;
    return mesh;
  });
  t.after(() => model.dispose());
  const world = new THREE.Group();
  world.add(model.root);
  const signs = model.root.getObjectsByProperty('name','Enamel nameplate');
  assert.equal(signs.length,items.length);
  assert.equal(oneLine(signs[1].parent.children[2].userData.text),'No quota reported');
  model.frame(1);
  const size = {width:667,height:949,bufferWidth:1334,bufferHeight:1898};
  const projection = createProjection();
  for (const geometry of [{},{widthMm:80,heightMm:95,hinge:.6}])
    for (const angle of [105,90,125,170]) for (const y of [275,180,260,380]) {
    for (const z of [340,240,490]) for (const x of [0,70,-70]) {
      const eye = {x,y,z}, config = {...defaults,mode:'duo',stripMm:6,angle,...geometry};
      const passes = projection.update({...size,config,eye});
      Object.assign(model.phase,{config,passes,folded:true});
      model.phase.scale.value = landscapeScale(config,model,size);
      world.scale.setScalar(model.phase.scale.value);
      world.updateMatrixWorld(true);
      model.prepareView(passes[0].camera.position);
      world.updateMatrixWorld(true);
      const camera = passes[0].camera;
      const frustum = new THREE.Frustum().setFromProjectionMatrix(new THREE.Matrix4()
        .multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse));
      for (const sign of signs) {
        const bin = sign.parent.parent.getObjectByName('Galvanized bin');
        assert.ok(frustum.intersectsObject(bin));
        const tip = new THREE.Vector3(2.1,25.75+bin.material.uniforms.signRise.value,5.48);
        assert.ok(bin.boundingSphere.containsPoint(tip));
        assert.equal(tip.y,sign.parent.position.y);
        for (const part of sign.parent.children) {
          const vertex = new THREE.Vector3(), attr = part.geometry.attributes.position;
          for (let i=0; i<attr.count; i++) {
            vertex.fromBufferAttribute(attr,i).applyMatrix4(part.matrixWorld).project(passes[0].camera);
            assert.ok(Math.abs(vertex.y)<1 && Math.abs(vertex.x)<1,JSON.stringify({eye,angle,vertex}));
          }
        }
        const position = sign.parent.children[2].getWorldPosition(new THREE.Vector3()).project(passes[0].camera);
        const panel = passes[0];
        const hit = model.pick(projection,(position.x+1)*size.width/2,
          (1-position.y)*panel.height/2*size.height/size.bufferHeight);
        assert.equal(hit?.id,items[signs.indexOf(sign)].id,JSON.stringify({eye,angle,position}));
      }
    }
  }
});

test('rising grain signs clear nearby roofs and pick the right silo through seated turns',t=>{
  const items=[43,null,56,0,111].map((value,i)=>({
    id:'farm-'+i,label:'Account '+i,value,state:value==null?'unavailable':'measured',
    text:value==null?'No quota reported':value+'%',
  }));
  const {scene:root,stage,frame,display,size}=foldedWorld(t,{id:'quota',kind:'columns',max:111,unit:'%',items},1);
  const signs=root.getObjectsByProperty('name','Enamel nameplate');
  assert.equal(signs.length,5);
  const picked=index=>stage.point(...display(signs[index].getWorldPosition(new THREE.Vector3())))?.item;
  frame({x:115,y:150,z:680},105,90);
  assert.equal(picked(0),items[0]);
  frame({x:0,y:260,z:350},0,134.06,6);
  assert.equal(picked(2),items[2]);
  const height=root.getObjectByName('Supercell').material.uniforms.towerHeight;
  assert.equal(height,root.getObjectByName('Prairie and wagon road').material.uniforms.towerHeight);
  for (const angle of [90,111.13,134.06,150]) for (const strip of [0,6]) {
    for (const [x,y,z] of [[115,314,223],[-115,150,680],[115,210,120],[-115,380,240]]) {
      for(let turn=0;turn<360;turn+=15) {
        const seat={x:0,y:y+60,z:z+30};
        frame({x,y,z},turn,angle,strip,seat);
        const hint=[angle,strip,x,y,z,turn].join('/');
        assert.ok(height.value>1 && height.value<=1.41,hint);
        for(const [index,sign] of signs.entries()) {
          const bin=sign.parent.parent.getObjectByName('Galvanized bin');
          const {mast,rail}=bin.material.uniforms;
          assert.equal(bin.scale.y,height.value);
          assert.ok(mast.value.y>27);
          for(const end of [-1,1]) assert.ok(bin.boundingSphere.containsPoint(mast.value.clone().addScaledVector(rail.value,end)));
          const q=display(sign.getWorldPosition(new THREE.Vector3()));
          assert.equal(stage.point(...q)?.item,items[index],hint+'/'+index);
          const positions=sign.geometry.attributes.position;
          for(let j=0;j<positions.count;j++) {
            const corner=sign.localToWorld(new THREE.Vector3().fromBufferAttribute(positions,j));
            const [u,v]=display(corner);
            assert.ok(u>0 && u<1 && v*size.height>size.top && v*size.height<size.bottom,hint+'/'+index);
          }
        }
      }
    }
  }
});

test('silo plates retain both inscriptions when the camera inspects the storm',t=>{
  const items=[56,null,0,111,47].map((value,i)=>({
    id:'farm-'+i,label:'Account '+i,value,state:value==null?'unavailable':'measured',
    text:value==null?'No quota reported':value+'%',
  }));
  const {scene,stage}=foldedWorld(t,{id:'quota',kind:'columns',max:111,unit:'%',items},1);
  const seat={x:0,y:314,z:223};
  const config={...defaults,seat,mode:'duo',auto:true,tabletop:true,angle:134.06,bendRadius:3.1/(45.94*Math.PI/360)};
  for(const inspect of [false,true,false]) {
    for(let i=0;i<3;i++) stage.frame(config,seat,1,10.24,true,500,{angle:0,inspect});
    const text=[];
    scene.traverseVisible(node=>{
      if(node.userData.inscription && node.layers.isEnabled(0)) text.push(oneLine(node.userData.text));
    });
    assert.equal(text.length,2*items.length);
    for(const item of items) assert.ok(text.includes(item.text));
  }
});

test('the folded storm inspection keeps all five enamel readings in view and their supports below the lettering',t=>{
  const items=[43,78,56,91,22].map((value,i)=>({
    id:'farm-'+i,label:'Account '+i,provider:'Provider',owner:'Account '+i,series:'Weekly',value,state:'measured',
  }));
  const {scene,stage,display,size}=foldedWorld(t,{id:'quota',kind:'columns',max:100,unit:'%',items},2);
  const signs=scene.getObjectsByProperty('name','Enamel nameplate');
  const bins=scene.getObjectsByProperty('name','Galvanized bin');
  const storm=scene.getObjectByName('Supercell');
  const point=new THREE.Vector3(),caster=new THREE.Raycaster();
  assert.equal(signs.length,5);
  for (const [angle,x,y,z,turn] of [
    [134.06,0,314,223,0],[134.06,90,314,223,1.25],[134.06,-90,314,223,0],
    [134.06,-115,150,120,.524],[111.13,0,600,120,.7],[90,0,150,680,0],
    [134.06,115,150,120,8*Math.PI/180],[90,-115,150,120,156*Math.PI/180],
    [90,90,150,120,1.5*Math.PI],[150,-115,240,340,Math.PI],
  ]) for (const stripMm of [0,6]) {
    const seat={x:0,y,z};
    const config={...defaults,seat,mode:'duo',auto:true,tabletop:true,angle,stripMm,bendRadius:3.1/((180-angle)*Math.PI/360)};
    const step=y===150 && z===120 && x>0 ? 65 : 52;
    const hold=Math.ceil(1360/step);
    for (let f=0;f<=hold+Math.ceil(940/step);f++) {
      stage.frame(config,{x,y,z},1,10+f*step/1000,true,f ? step : 500,{angle:turn,inspect:f>0 && f<=hold});
      scene.updateMatrixWorld(true);
      const viewer=storm.parent.localToWorld(storm.material.uniforms.eye.value.clone());
      const matrix=signs[0].matrixWorld.clone().invert();
      const eye=viewer.clone().applyMatrix4(matrix);
      const projected=[];
      for (const plate of signs){
        const bounds=new THREE.Box2();
        const positions=plate.geometry.attributes.position;
        const hint=[angle,x,y,z,turn,stripMm,f,plate.parent.parent.userData.motionId].join('/');
        for(let i=0;i<positions.count;i++){
          plate.localToWorld(point.fromBufferAttribute(positions,i));
          const [u,v]=display(point);
          assert.ok(u>0 && u<1 && v*size.height>size.top && v*size.height<size.bottom,hint);
          if(stripMm) assert.ok(v<=.5-stripMm/(2*config.heightMm),hint);
          point.applyMatrix4(matrix);
          const ray=eye.z/(eye.z-point.z);
          bounds.expandByPoint(new THREE.Vector2(eye.x+(point.x-eye.x)*ray,eye.y+(point.y-eye.y)*ray));
        }
        assert.ok(projected.every(other=>!bounds.intersectsBox(other)),hint);
        projected.push(bounds);
        if(f!==hold) continue;
        const bin=plate.parent.parent.getObjectByName('Galvanized bin');
        assert.ok(bin.material.uniforms.mast.value.y>27,hint);
        for(const dx of [-2.22,0,2.22]) for(const dy of [-1.75,-1.23,.97]){
          const direction=plate.parent.localToWorld(point.set(dx,dy,0)).sub(viewer);
          caster.far=direction.length()-.02;
          caster.set(viewer,direction.normalize());
          assert.equal(caster.intersectObjects(bins,false).length,0,hint);
        }
      }
    }
  }
});

test('a high close seat limits the extra silo rise without following a moving head', t=>{
  const items=Array.from({length:5},(_,i)=>({id:'farm-'+i,label:'Bin '+i,value:i*25,state:'measured',text:i*25+'%'}));
  const {scene,frame,display}=foldedWorld(t,{id:'quota',kind:'columns',max:100,unit:'%',items},0,'cinematic',{widthMm:110.93,heightMm:157.72});
  const bins=scene.getObjectsByProperty('name','Galvanized bin');
  assert.equal(bins.length,5);
  const position=(bin,y)=>bin.localToWorld(new THREE.Vector3(0,y,0));
  const span=(a,b)=>Math.hypot((b[0]-a[0])*110.93,(b[1]-a[1])*157.72);
  for(const y of [228.392,280,360]){
    const far={x:0,y,z:390};
    const close={x:0,y,z:138.96};
    const high=1+.41*Math.min(1,(y-160)/120);
    function observe(seat){
      frame(seat,0,130.851,0,seat);
      const points=bins.map(bin=>[position(bin,0),position(bin,27.47)]);
      const before=points.map(([a,b])=>[display(a),display(b)]);
      frame({...seat,x:30},0,130.851,0,seat);
      return points.map(([a,b],i)=>{
        const bin=bins[i];
        assert.ok(Math.hypot(a.x-b.x,a.z-b.z)<1e-6);
        assert.ok(a.distanceTo(position(bin,0))<1e-6 && b.distanceTo(position(bin,27.47))<1e-6);
        assert.ok(span(before[i][0],display(a))<.01);
        return {height:b.y-a.y,rise:bin.scale.y,travel:span(before[i][1],display(b))};
      });
    }
    const normal=observe(far), steep=observe(close);
    for(let i=0;i<bins.length;i++){
      assert.equal(normal[i].rise,high);
      assert.ok(steep[i].rise>1);
      assert.ok(steep[i].rise-1<.5*(high-1),'Silo at '+y+' by '+close.z+' keeps '+(100*(steep[i].rise-1)/(high-1)).toFixed(1)+'% of the extra height');
      assert.ok(steep[i].height<normal[i].height);
      assert.ok(steep[i].travel>0);
    }
  }
});

test('everything the storm lights up flashes with the one strike of the storm clock', t => {
  const { frame, rig } = foldedWorld(t, exhibit('columns'));
  frame(new THREE.Vector3(0, 314, 223));
  const programs = new Map();
  rig().root.traverse(({ name, parent, material }) => {
    for (const { vertexShader = '', fragmentShader = '' } of [material ?? []].flat()) programs.set(name || parent.name, vertexShader + fragmentShader);
  });
  const owner = /float stormLight\(float t\)\{\s*float flash=mod\(t\+([\d.]+),([\d.]+)\);\s*return ([^;]+);\s*\}/gu;
  const lit = [...programs].filter(([, text]) => /stormLight\(seconds\)|mod\([^;]*,\s*17\.9\)/u.test(text.replace(owner, '')));
  assert.deepEqual(lit.map(([name]) => name).sort(), ['Chaff on the inflow', 'Dust along the furrows', 'Farm windpump',
    'Harvest and twin ruts', 'Prairie and wagon road', 'Prairie shelterbelts', 'Wind damage', 'Windpump shadow', 'Winter wheat']);
  for (const [name, text] of lit) {
    const copy = /mod\((?!t\+)[^;]*,\s*17\.9\)/u.exec(text)?.[0];
    assert.equal(copy, undefined, `${name} times the strike itself`);
    const [[, lead, every, light]] = text.matchAll(owner);
    const drawn = new Function('t', 'mod', 'exp', 'abs', `const flash=mod(t+${lead},${every});return ${light};`);
    for (let seconds = 0; seconds < 40; seconds += .01) {
      const shown = drawn(seconds, (value, length) => value - length * Math.floor(value / length), Math.exp, Math.abs);
      assert.ok(Math.abs(shown - stormFlash(seconds)) < 1e-9, `${name} at ${seconds}`);
    }
  }
  assert.ok(stormFlash(3.9) > 1 && stormFlash(21.8) > 1 && stormFlash(12) < 1e-6);
});
