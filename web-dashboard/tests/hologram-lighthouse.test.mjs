import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { createProjection } from '../hologram/projection.js';
import { readingTitle } from '../hologram/readings.js';
import { assembly } from '../hologram/stage.js';

const spans = { day: 10, dial: 5.4, map: .26, city: 12.5 };
const week = Array.from({ length: 168 }, (_, i) => ({
  id: 'hour-' + (i * 71 % 173), row: Math.floor(i / 24), col: i % 24,
  value: i === 167 ? 200 : i % 2 ? 100 : .003, state: 'measured',
}));
week[96].value = 0;
week[97].cached = true;
week[98].value = null;
Object.assign(week[99], { state: 'unavailable', value: 800 });
week[100].state = 'projected';
week[101].state = 'partial';
week[102].state = 'over';
week[103].state = 'cached';
week[104].value = -1;
week[105].value = NaN;
const unavailable = new Set([week[98], week[99], week[104], week[105]]);

function near(actual, expected, epsilon = 2e-6) {
  assert.ok(Math.abs(actual - expected) < epsilon, actual + ' differs from ' + expected);
}

function singleDay(mode) {
  return mode === 'day' || mode === 'dial';
}

function center(mode, { row, col }) {
  if (mode === 'day') return [(col - 11.5) * 2.78, 15.6];
  if (mode === 'dial') {
    const angle = col * Math.PI / 12;
    return [26 * Math.sin(angle), 12.8 - 10.4 * Math.cos(angle)];
  }
  return [1.92 + (col - 11.5) * 2.71, 4.14 + row * 2.52];
}

function ratio(item, max) {
  return unavailable.has(item) ? -1 : item.value / max;
}

function height(mode, item, max = 200) {
  return (singleDay(mode) ? 1.32 : .66) + .215 + spans[mode] * Math.max(0, ratio(item, max));
}

function scene(t, heatView, selected = week[99], items = week, max = 100, style = 'cinematic', unit = 'USD') {
  const chart = { kind: 'heat', id: 'heat', heatView, items: [...items].reverse(), max, unit };
  const labels = new Map();
  const rig = assembly(chart, selected.id, style, true, (word, width, height) => {
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(width, height));
    labels.set(word, mesh);
    return mesh;
  });
  t.after(() => rig.dispose());
  const { root, hours, sky } = rig;
  const field = root.children.find(node => node.geometry?.attributes.reading);
  const light = sky.uniforms;
  const view = createProjection();
  const [{ camera }] = view.update({
    width: 390, height: 820, bufferWidth: 780, bufferHeight: 1640,
    framing: { kind: 'heat', heatView, points: rig.points, top: 90, bottom: 640 },
  });
  rig.prepareView(camera.position);
  root.updateMatrixWorld(true);
  const mode = heatView ?? 'day';
  const overhead = {
    pick(x, z, objects) {
      const ray = new THREE.Raycaster(new THREE.Vector3(x, 50, z + 26), new THREE.Vector3(0, -1, 0));
      return ray.intersectObjects(objects)[0];
    },
  };
  function read(item, focus, maximum = 200) {
    const [x, z] = center(mode, item);
    const hit = overhead.pick(x, z, [root]);
    assert.equal(hit?.object === field, true, item.id);
    assert.equal(rig.pick(overhead, x, z), item);
    const data = new THREE.Vector4().fromBufferAttribute(field.geometry.attributes.reading, hit.instanceId);
    assert.deepEqual(data.toArray(), [
      Math.fround(ratio(item, maximum)), Number(item === focus),
      ({ projected: 1, partial: 2, over: 3 })[item.state] ?? 0, Number(item.cached || item.state === 'cached'),
    ], item.id);
    near(hit.point.y, height(mode, item, maximum));
    const matrix = new THREE.Matrix4();
    field.getMatrixAt(hit.instanceId, matrix);
    near(matrix.elements[12], x);
    near(matrix.elements[14], z);
    const axis = new THREE.Vector3().setFromMatrixColumn(matrix, 1);
    near(axis.x, 0);
    near(axis.z, 0);
    near(axis.y, .215 + spans[mode] * Math.max(0, ratio(item, maximum)));
    if (item.value > 0 && item.state !== 'unavailable') assert.ok(axis.y > Math.fround(.215));
  }
  function pick(item) {
    const [x, z] = center(mode, item);
    const p = new THREE.Vector3(x, height(mode, item), z + 26).project(camera);
    const y = 410 * (1 - p.y);
    assert.ok(y > 90 && y < 640, item.id);
    return rig.pick(view, 195 * (1 + p.x), y);
  }
  const select = item => assert.equal(rig.retarget({ ...chart }, item.id), true);
  return { rig, root, hours, chart, field, light, labels, camera, read, pick, select, overhead };
}

test('even the shortest readings stay clear of the headland, its plants, seawall and rocks on the clock', t => {
  const items=week.map(item=>({...item,value:0,text:'$0',state:'measured'}));
  const {root,camera,rig}=scene(t,'dial',items[44],items);
  rig.frame(1);
  rig.prepareView(camera.position);
  root.updateMatrixWorld(true);
  const occluders=['Weathered headland','Sea grass','Keeper trail','Basalt seawall','Hour vents','Reef'];
  const ray=new THREE.Raycaster();
  for(const name of occluders) {
    const mesh=root.getObjectByName(name);
    for(const item of items.slice(24,48)) {
      const [x,z]=center('dial',item);
      const cap=new THREE.Vector3(x,1.535,z+26);
      const hits=[];
      ray.set(camera.position,cap.clone().sub(camera.position).normalize());
      ray.far=camera.position.distanceTo(cap);
      THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
      assert.equal(hits.length,0,name+' obscures hour '+item.col);
    }
  }
  const coast=root.getObjectByName('Weathered headland');
  for (const [x,z,min] of [[-6.81,-1.6,3.8],[-10.18,-1.33,6.5]]) {
    const origin=coast.localToWorld(new THREE.Vector3(x,25,z));
    ray.set(origin,new THREE.Vector3(0,-1,0));
    ray.far=Infinity;
    const hits=[];
    THREE.Mesh.prototype.raycast.call(coast,ray,hits);
    assert.ok(hits.some(hit=>coast.worldToLocal(hit.point).y>min));
  }
});

test('the clock points to the selected hour and carries the accepted amount and coverage across midnight', t => {
  const items = week.map((v,i) => ({...v,text:v.value===null?'Outside logs':i===96?'0':'8.15M'}));
  const { root, rig, labels, pick, select, camera } = scene(t,'dial',items[96],items,200,'cinematic','tokens');
  const hand = root.getObjectByName('Hour hand');
  const label = () => root.getObjectByName('Selected local hour');
  const phrases = new Map([[96,'Fri 12 AM  ·  0 tokens'],[97,'Fri 1 AM  ·  Cached 8.15M tokens'],
    [98,'Fri 2 AM  ·  Outside logs'],[99,'Fri 3 AM  ·  Unavailable'],[100,'Fri 4 AM  ·  Projected 8.15M tokens'],
    [101,'Fri 5 AM  ·  Partial 8.15M tokens'],[103,'Fri 7 AM  ·  Cached 8.15M tokens'],
    [167,'Sun 11 PM  ·  8.15M tokens']]);
  for(const [i,expected] of phrases) {
    const item=items[i];
    select(item);
    rig.frame(1);
    rig.prepareView(camera.position);
    root.updateMatrixWorld(true);
    assert.equal(label()===labels.get(expected),true,expected);
    assert.equal(label().visible,true);
    assert.equal(root.children.filter(m=>m.name==='Selected local hour').length,1);
    const [x,z]=center('dial',item);
    const aim=new THREE.Vector3(x,0,z-12.8).normalize();
    near(aim.dot(new THREE.Vector3(1,0,0).applyQuaternion(hand.quaternion)),1);
    near(hand.material.uniforms.reach.value, Math.hypot(x,z-12.8)-1.18);
    if(i===96) assert.equal(pick(item)?.id,item.id);
  }
  rig.frame(0);
  assert.equal(label().visible,false);
  assert.equal(hand.visible,false);
  near(hand.material.uniforms.reach.value,0);
  rig.frame(1);
  rig.phase.expanded = true;
  rig.prepareView(camera.position);
  assert.equal(label().visible,false);
  assert.equal(hand.visible,false);
});

for (const mode of Object.keys(spans)) {
  test(mode + ' preserves all 168 original targets, statuses and weekly heights across day changes', t => {
    const { rig, root, field, light, camera, labels, read, pick, select } = scene(t, mode);
    const points = rig.points.map(p => p.clone());
    const { geometry, material } = field;
    const days = ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'];
    assert.deepEqual([...labels.keys()], [...(singleDay(mode) ? [] : days), '12 AM', '6 AM', '12 PM', '6 PM']);
    for (const mesh of labels.values()) {
      const direction = camera.position.clone().sub(mesh.getWorldPosition(new THREE.Vector3())).normalize();
      near(mesh.getWorldDirection(new THREE.Vector3()).dot(direction), 1);
    }
    for (const item of week) {
      if (singleDay(mode) && item.row !== 4) continue;
      read(item, week[99]);
      if (mode === 'city' && item.row !== 6) continue;
      if (mode === 'dial' && ![0, 3, 7, 9, 12, 15, 17, 21].includes(item.col)) continue;
      assert.equal(pick(item), item);
    }
    for (const row of [0, 6, 1, 5, 2, 3, 4]) {
      const focus = week[row * 24 + (row === 6 ? 23 : 3)];
      select(focus);
      rig.prepareView(new THREE.Vector3(row % 2 ? -80 : 80, 50, 65));
      assert.equal(field.count, singleDay(mode) ? 24 : 168);
      assert.equal(field.parent === root, true);
      assert.equal(field.geometry, geometry);
      assert.equal(field.material, material);
      assert.deepEqual(rig.points, points);
      assert.deepEqual(light.litStone.value.toArray(), center(mode, focus));
      for (const item of week.slice(row * 24, row * 24 + 24)) read(item, focus);
      const { reading } = field.geometry.attributes;
      let focused = 0;
      for (let i = 0; i < field.count; i++) focused += reading.getY(i);
      assert.equal(focused, 1);
    }
  });

  test(mode + ' replays while paused without stale picks, idle uploads or beam movement', t => {
    const { rig, root, field, light, labels, camera, pick, read } = scene(t, mode, week[167]);
    const beam = root.getObjectByName('Fresnel beam');
    const { instanceMatrix } = field;
    const { reading } = field.geometry.attributes;
    const original = [instanceMatrix.array.slice(), reading.array.slice()];
    const versions = [instanceMatrix.version, reading.version];
    rig.phase.time.value = 4;
    rig.tick();
    rig.frame(1);
    rig.prepareView(camera.position);
    assert.deepEqual([instanceMatrix.version, reading.version], versions);
    assert.equal(field.material.uniforms.seconds.value, 4);
    const moving = beam.rotation.y;
    rig.phase.enabled = false;
    rig.phase.time.value = 0;
    rig.tick();
    assert.notEqual(beam.rotation.y, moving);
    const still = beam.rotation.y;
    rig.frame(0);
    assert.equal(field.count, 0);
    assert.equal(pick(week[167]), null);
    assert.ok([...labels.values()].every(mesh => !mesh.visible));
    rig.frame(.23);
    assert.ok(field.count > 0 && field.count < instanceMatrix.count);
    assert.equal(pick(week[167]), null);
    rig.frame(1);
    rig.tick();
    assert.equal(beam.rotation.y, still);
    assert.equal(light.seconds.value, 0);
    assert.deepEqual([instanceMatrix.array, reading.array], original);
    assert.ok([...labels.values()].every(mesh => mesh.visible));
    read(week[167], week[167]);
    let draws = 0;
    root.traverseVisible(node => { if (node.isMesh || node.isPoints) draws++; });
    assert.ok(draws < 30);
  });
}

test('Sparse weeks omit absent cells, preserve a larger declared maximum and default to day bars', t => {
  for (const [mode, style] of [[undefined, 'cinematic'], ['dial', 'mechanical'], ['map', 'sculpted'], ['city', 'holographic']]) {
    const { rig, field, read, overhead, select } = scene(t, mode, week[96], [week[96], week[97], week[167]], 400, style);
    assert.equal(field.count, singleDay(mode ?? 'day') ? 2 : 3);
    read(week[96], week[96], 400);
    read(week[97], week[96], 400);
    assert.equal(rig.pick(overhead, ...center(mode ?? 'day', week[98])), null);
    select(week[167]);
    read(week[167], week[167], 400);
    if (singleDay(mode ?? 'day')) {
      assert.equal(field.count, 1);
      assert.equal(rig.pick(overhead, ...center(mode ?? 'day', week[97])), null);
    }
  }
});

test('Hour labels distinguish midnight, noon, and intervals crossing AM and PM', () => {
  const chart = { kind: 'heat' };
  for (const [index, title] of [
    [0, 'Mondays, 12–1 AM'], [11, 'Mondays, 11 AM–12 PM'],
    [108, 'Fridays, 12–1 PM'], [167, 'Sundays, 11 PM–12 AM'],
  ]) assert.equal(readingTitle(chart, week[index]), title);
});

test('Sky, glass, water and beacon share one smooth sunrise and sunset independent of the viewer', t => {
  const { rig, root, field, light, hours, select } = scene(t, 'dial', week[2]);
  const sky = rig.sky;
  const materials = [field.material, sky, ...['Atlantic swell', 'Lighthouse', 'Fresnel beam']
    .map(name => root.getObjectByName(name).material)];
  for (const material of materials) {
    assert.equal(material.uniforms.daylight, light.daylight);
    assert.equal(material.uniforms.hour, light.hour);
  }
  const versions = materials.map(material => material.version);
  assert.equal(light.daylight.value, 0);
  assert.ok(light.sun.value.y < 0);
  for (const [col, direction] of [[12, 1], [21, -1]]) {
    select(week[col]);
    const levels = [light.daylight.value];
    let twilight = 0;
    for (let step = 0; step < 65 && hours.changing; step++) {
      const sun = light.sun.value.clone();
      const hour = light.hour.value;
      select(week[col]);
      assert.equal(hours.advance(16), hours.changing);
      const level = light.daylight.value;
      assert.ok(level >= 0 && level <= 1);
      assert.ok((level - levels.at(-1)) * direction >= 0);
      assert.ok(Math.abs(level - levels.at(-1)) < .25);
      assert.ok(light.sun.value.distanceTo(sun) < .12);
      near(light.sun.value.length(), 1);
      assert.ok(light.hour.value > hour);
      levels.push(level);
      twilight = Math.max(twilight, light.twilight.value);
    }
    assert.equal(hours.changing, false);
    assert.ok(levels.some(level => level > .1 && level < .9));
    assert.ok(twilight > .9);
    assert.equal(light.daylight.value, direction === 1 ? 1 : 0);
    near(light.hour.value * 24, col + .5);
    const sun = light.sun.value.clone();
    select(week[24 + col]);
    rig.prepareView(new THREE.Vector3(-54, 64, 91));
    rig.phase.time.value = 60;
    rig.tick();
    assert.equal(hours.changing, false);
    assert.equal(hours.advance(16), false);
    assert.deepEqual(light.sun.value, sun);
    assert.equal(rig.sky, sky);
    assert.deepEqual(materials.map(material => material.version), versions);
  }
});

test('The current rig rejects missing IDs, changed data and a different layout without moving', t => {
  const { rig, chart, field, hours, light, select } = scene(t, 'day', week[0]);
  const before = field.instanceMatrix.version;
  assert.equal(rig.retarget(chart, 'missing'), false);
  assert.equal(rig.retarget({ ...chart, items: [...chart.items] }, week[12].id), false);
  assert.equal(rig.retarget({ ...chart, heatView: 'city' }, week[12].id), false);
  assert.equal(field.instanceMatrix.version, before);
  assert.equal(hours.changing, false);
  select(week[12]);
  assert.equal(hours.advance(500), false);
  assert.equal(light.daylight.value, 1);
  near(light.hour.value * 24, 12.5);
});

test('Interrupting sunrise reverses smoothly from the displayed light instead of either endpoint', t => {
  const { hours, light, select } = scene(t, 'dial', week[3]);
  select(week[8]);
  assert.equal(hours.advance(295), true);
  const dawn = light.daylight.value;
  const sun = light.sun.value.clone();
  near(light.hour.value * 24, 6);
  assert.ok(dawn > .25 && dawn < .75);
  select(week[2]);
  assert.equal(hours.advance(0), true);
  assert.equal(light.daylight.value, dawn);
  assert.deepEqual(light.sun.value, sun);
  assert.equal(hours.advance(16), true);
  assert.ok(light.daylight.value < dawn && dawn - light.daylight.value < .01);
  assert.ok(light.sun.value.distanceTo(sun) < .01);
  for (let step = 0; step < 40 && hours.changing; step++) hours.advance(16);
  assert.equal(hours.changing, false);
  near(light.hour.value * 24, 2.5);
  assert.equal(light.daylight.value, 0);
});

test('Reduced motion settles an interrupted hour once, even on a repeated reply', t => {
  const { hours, light, select } = scene(t, 'day', week[0]);
  select(week[9]);
  assert.equal(hours.advance(48), true);
  const hour = light.hour.value;
  assert.ok(hour * 24 > .5 && hour * 24 < 1.5);
  select(week[1]);
  hours.advance(0);
  assert.equal(light.hour.value, hour);
  assert.equal(hours.advance(500), false);
  near(light.hour.value * 24, 1.5);
  select(week[25]);
  assert.equal(hours.changing, false, 'Switching days at 1 AM should keep the sky still');
  select(week[25]);
  assert.equal(hours.changing, false, 'A repeated selection should stay settled');
});

test('Both directions across midnight take one hour and keep the night sky continuous', t => {
  const { hours, light, select } = scene(t, 'city', week[167]);
  for (const [index, direction] of [[0, 1], [167, -1]]) {
    select(week[index]);
    let travel = 0;
    for (let step = 0; step < 32 && hours.changing; step++) {
      const before = light.hour.value;
      const sun = light.sun.value.clone();
      hours.advance(16);
      const delta = ((light.hour.value - before + 1.5) % 1 - .5) * 24;
      assert.ok(delta * direction > 0 && Math.abs(delta) < .1);
      assert.equal(light.daylight.value, 0);
      assert.equal(light.twilight.value, 0);
      assert.ok(sun.distanceTo(light.sun.value) < .03);
      travel += delta;
    }
    assert.equal(hours.changing, false);
    near(travel, direction);
    near(light.hour.value * 24, week[index].col + .5);
  }
});

test('Closing a moving lighthouse releases each unique surface, instance buffer, sky and local texture once', t => {
  const { root, rig, field, select } = scene(t, 'dial');
  const resources = new Set([rig.sky, field]);
  root.traverse(node => {
    if (node.geometry) resources.add(node.geometry);
    if (!node.material) return;
    resources.add(node.material);
    for (const { value } of Object.values(node.material.uniforms ?? {})) {
      if (value?.isTexture) resources.add(value);
    }
  });
  assert.ok([...resources].filter(resource => resource.isTexture).length >= 4);
  const released = new Map();
  for (const resource of resources) {
    resource.addEventListener('dispose', () => released.set(resource, (released.get(resource) ?? 0) + 1));
  }
  select(week[12]);
  rig.hours.advance(16);
  assert.equal(released.size, 0);
  rig.dispose();
  rig.dispose();
  assert.equal(root.children.length, 0);
  for (const resource of resources) assert.equal(released.get(resource), 1, resource.name || resource.type);
});

test('The horizontal Fresnel shaft follows the moving lens and the same bearing as the sea and crystals', t => {
  const { rig, root, field, light } = scene(t, 'dial', week[0]);
  const beam = root.getObjectByName('Fresnel beam');
  const building = root.getObjectByName('Lighthouse');
  const sea = root.getObjectByName('Atlantic swell');
  const { position, finish } = building.geometry.attributes;
  const optic = new THREE.Box3();
  for (let i = 0; i < position.count; i++) {
    if (finish.getX(i) === 5 && finish.getY(i) === 1) {
      optic.expandByPoint(new THREE.Vector3().fromBufferAttribute(position, i));
    }
  }
  assert.ok(!optic.isEmpty());
  const lens = optic.getCenter(new THREE.Vector3());
  for (const mesh of [beam, building, sea, field]) {
    assert.equal(mesh.material.uniforms.sweepAngle, light.sweepAngle);
    assert.equal(mesh.layers.isEnabled(2), mesh !== sea);
  }
  assert.equal(field.material.uniforms.lantern, light.lantern);
  assert.equal(beam.material.depthTest, true);
  assert.equal(beam.material.depthWrite, false);
  assert.equal(beam.material.blending, THREE.AdditiveBlending);
  assert.equal(beam.material.premultipliedAlpha, true);
  assert.ok(2 * beam.geometry.index.count / 3 <= 192);
  for (const time of [.12, .44, .47, .52, .75, 1]) {
    rig.frame(time);
    root.updateMatrixWorld(true);
    assert.equal(beam.visible, time > .43);
    near(beam.position.distanceTo(light.lantern.value), 0);
    near(beam.position.distanceTo(lens.clone().applyMatrix4(building.matrix)), 0, .002);
  }
  const extent = new THREE.Box3().setFromBufferAttribute(beam.geometry.attributes.position);
  near(extent.min.x, 0);
  assert.ok(extent.max.x >= 50);
  assert.ok(extent.max.z / extent.max.x < .09);
  assert.ok(extent.max.y * beam.scale.y / extent.max.x < .065);
  const headings = new Set();
  const axis = new THREE.Vector3();
  for (let step = 0; step <= 120; step++) {
    rig.phase.time.value = step / 4;
    rig.tick();
    axis.set(1, 0, 0).applyQuaternion(beam.quaternion);
    near(axis.y, 0);
    near(axis.x, Math.cos(light.sweepAngle.value));
    near(axis.z, Math.sin(light.sweepAngle.value));
    headings.add(Math.floor((Math.atan2(axis.z, axis.x) + Math.PI) * 8 / Math.PI));
  }
  assert.equal(headings.size, 16);
});

test('Dial captions clear all 24 full-height crystals in the portrait projection', t => {
  const items = week.slice(0, 24).map(item => ({ ...item, value: 100 }));
  const { field, labels, camera } = scene(t, 'dial', items[0], items);
  function screenBounds(mesh, instance) {
    const box = new THREE.Box2();
    const transform = new THREE.Matrix4();
    if (mesh.isInstancedMesh) mesh.getMatrixAt(instance, transform);
    transform.premultiply(mesh.matrixWorld);
    const { position } = mesh.geometry.attributes;
    const point = new THREE.Vector3();
    for (let i = 0; i < position.count; i++) {
      point.fromBufferAttribute(position, i).applyMatrix4(transform).project(camera);
      box.expandByPoint(new THREE.Vector2(point.x, point.y));
    }
    return box;
  }
  assert.equal(field.count, 24);
  const rods = Array.from({ length: field.count }, (_, i) => screenBounds(field, i));
  for (const [word, label] of labels) {
    const box = screenBounds(label);
    assert.ok(box.min.x > -1 && box.max.x < 1, word);
    assert.ok(rods.every(rod => !box.intersectsBox(rod)), word);
  }
});
