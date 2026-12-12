import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { createProjection, defaults, landscapeScale } from '../hologram/projection.js';
import { prairie } from '../hologram/worlds/prairie.js';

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
  root.traverse(node => { if (node.userData.text) labels.push(node.userData.text); });
  return { root, bins, gauges, phase, render, targets, items, labels, dispose: () => cleanup.forEach(fn => fn()) };
}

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
    assert.ok(draws<28 && triangles<80000);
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
    assert.ok(bounds.max.y<=30 && bounds.max.z<=5);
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
  assert.equal(signs[1].parent.children[2].userData.text,'No quota reported');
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
