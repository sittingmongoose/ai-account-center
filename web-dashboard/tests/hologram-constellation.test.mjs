import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caption } from '../hologram/inscription.js';
import { constellation, constellationFlight } from '../hologram/constellation.js';
import { createProjection, defaults, fitScale } from '../hologram/projection.js';


const front = new THREE.Vector3(0, 260, 350);
const viewport = { width: 600, height: 880, bufferWidth: 1200, bufferHeight: 1760 };
const items = Array.from({ length: 18 }, (_, i) => ({
  id: 'sample-' + i, label: 'Reading ' + i, text: '$' + (i + 1) + '.00', value: i + 1,
}));

function scene(samples = items, index = 0, style = 'sculpted', dark = true) {
  const root = new THREE.Group();
  const phase = { time: { value: 0 }, enabled: true };
  const targets = new Map();
  const update = constellation({
    root, selected: samples[index]?.id, exhibit: { kind: 'deck', items: samples }, style, dark, phase,
    color(item, i) {
      assert.equal(item, samples[i]);
      return '#398aff';
    },
    label(text, width, height, options) {
      const word = new THREE.Mesh(new THREE.PlaneGeometry(width, height),
        new THREE.MeshBasicMaterial({ transparent: true, color: options.color }));
      word.userData.text = text;
      return word;
    },
    pick: (object, item) => targets.set(object, item),
  });
  function frame(expansion, spin = 0, eye = front, flight, progress) {
    update(expansion, spin, eye, flight, progress);
    root.updateMatrixWorld(true);
  }
  frame(1);
  return { root, targets, phase, frame };
}

function captions(group) {
  const words = [];
  group.traverseVisible(node => {
    if (node.userData.text !== undefined) words.push(node.userData.text);
  });
  return words;
}

test('the selection area includes the type and index marks but excludes trailing etches', () => {
  const { root } = scene();
  const core = root.getObjectByName('Reading core');
  function cast(x, y) {
    const start = core.localToWorld(new THREE.Vector3(x, y, 20));
    const direction = new THREE.Vector3(0, 0, -1).transformDirection(core.matrixWorld);
    return new THREE.Raycaster(start, direction).intersectObject(core);
  }
  assert.ok(cast(0, 0).length);
  assert.ok(cast(9.5, 5.9).length);
  assert.ok(cast(10.25, 2).length);
  assert.equal(cast(10.3, 6).length, 0);
  assert.equal(cast(11, 4.69).length, 0);
  assert.equal(cast(0, 7).length, 0);
});

test('a new selection resumes visible reading poses, even during a reversal', () => {
  const first = scene();
  const second = scene(items, 1);
  const flight = constellationFlight(first.root);
  assert.deepEqual([...flight.keys()], ['sample-0', 'sample-17', 'sample-1']);
  first.frame(0.6);
  assert.equal(flight.get('sample-0').scale, 1);
  assert.equal(flight.get('sample-1').position.x, 25.6);
  second.frame(1, 0, front, flight, 0);
  const [entering, leaving, newNeighbor] = second.targets.keys();
  assert.ok(entering.position.equals(flight.get('sample-1').position));
  assert.equal(entering.scale.x, 0.59);
  assert.ok(leaving.position.equals(flight.get('sample-0').position));
  assert.equal(leaving.scale.x, 1);
  assert.equal(newNeighbor.visible, false);
  assert.equal(constellationFlight(second.root).size, 2);
  second.frame(1, 0, front, flight, 0.5);
  assert.ok(entering.position.y > 25 && entering.position.z > 26);
  assert.ok(leaving.position.z < 24);
  assert.ok(newNeighbor.scale.x > 0 && newNeighbor.scale.x < 0.59);
  const reverse = constellationFlight(second.root);
  first.frame(1, 0, front, reverse, 0);
  const [back, , returning] = first.targets.keys();
  assert.ok(back.matrixWorld.equals(leaving.matrixWorld));
  assert.equal(back.userData.focus, leaving.userData.focus);
  assert.equal(back.getObjectByName('Measurement').material.opacity, leaving.getObjectByName('Measurement').material.opacity);
  assert.ok(returning.matrixWorld.equals(entering.matrixWorld));
  second.frame(1, 0, front, flight, 1);
  assert.deepEqual(constellationFlight(second.root), constellationFlight(scene(items, 1).root));
  first.frame(0);
  assert.equal(constellationFlight(first.root), null);
  second.root.visible = false;
  assert.equal(constellationFlight(second.root), null);
  assert.equal(constellationFlight(null), null);
});

test('disabled motion and completed flights restore the exact layout, materials and labels', () => {
  const { root, phase, frame } = scene(items, 1);
  const rest = constellationFlight(root);
  const flight = constellationFlight(scene().root);
  frame(1, 0, front, flight, 0.3);
  assert.notDeepEqual(constellationFlight(root), rest);
  phase.enabled = false;
  frame(1, 0, front, flight, 0.3);
  assert.deepEqual(constellationFlight(root), rest);
  assert.equal(root.getObjectByName('Laser etch').material.uniforms.motion.value, 0);
  assert.equal(captions(root).length, 6);
  phase.enabled = true;
  frame(1, 0, front, flight);
  assert.deepEqual(constellationFlight(root), rest);
});

test('swaps, wraparound and fresh neighbors stay bounded with registered etching', () => {
  for (const count of [2, 3, 18]) {
    const samples = items.slice(0, count);
    const before = scene(samples);
    for (const index of new Set([1, count - 1])) {
      const { root, targets, frame } = scene(samples, index);
      const [core, ...satellites] = targets.keys();

      for (const x of [-105, 0, 105]) {
        const eye = new THREE.Vector3(x, 70, 128);
        before.frame(1, 0, eye);
        const flight = constellationFlight(before.root);
        for (let step = 0; step <= 20; step++) {
          frame(1, 0, eye, flight, step / 20);
          for (const group of targets.keys()) {
            const { x, y, z } = group.position;
            const r = group.scale.x * 10.9;
            assert.ok(Math.abs(x) + r < 39 && y - r > 10 && y + r < 44 && z - r > 5 && z + r < 47);
          }
          const visible = [...targets.keys()].filter(group => group.visible);
          for (let i = 0; i < visible.length; i++) {
            for (const other of visible.slice(i + 1)) {
              const a = visible[i].position.clone().sub(eye);
              const b = other.position.clone().sub(eye);
              const gap = a.angleTo(b) - Math.asin(10.9 * visible[i].scale.x / a.length())
                - Math.asin(10.9 * other.scale.x / b.length());
              assert.ok(gap > 0, 'reading overlap at step ' + step + ' of ' + count + '-reading exchange');
            }
          }
          for (const group of satellites) {
            const marks = group.getObjectByName('Laser etch');
            assert.ok(marks.getWorldPosition(new THREE.Vector3()).distanceTo(group.position) < 1e-6);
            assert.equal(marks.material.uniforms.opacity.value > 0, group.visible);
            assert.ok(core.position.distanceTo(group.position) > 10.9 * (core.scale.x + group.scale.x));
          }
        }
      }
    }
  }
});

test('each measurement shares a single layered line batch with bounded draws throughout flight', () => {
  const { root, frame, targets } = scene(items, 1);
  const flight = constellationFlight(scene().root);
  for (const t of [0, 0.3, 0.6, 1]) {
    frame(1, 0, front, flight, t);
    let draws = 0;
    root.traverseVisible(node => { if (node.isMesh || node.isLine) draws++; });
    assert.ok(draws <= 9);
    for (const group of targets.keys()) {
      const marks = group.getObjectByName('Laser etch');
      assert.ok(marks.isLineSegments);
      assert.equal(marks.geometry, root.getObjectByName('Laser etch').geometry);
      const points = marks.geometry.attributes.position;
      assert.ok(points.count < 180);
      const depths = Array.from({ length: points.count }, (_, i) => points.getZ(i));
      assert.ok(Math.max(...depths) - Math.min(...depths) > 4);
      assert.ok(group.getObjectByName('Measurement').position.z > group.getObjectByName('Caption').position.z);
      assert.ok(group.children.every(child => child === marks || child.geometry.isBufferGeometry && child.geometry.type === 'PlaneGeometry'));
    }
  }
});

test('full-exhibit neighbors follow panel wraparound without duplicating a two-item chart', () => {
  for (const [size, selected, order] of [
    [0, 0, []], [1, 0, [0]], [2, 0, [0, 1]], [2, 1, [1, 0]],
    [18, 0, [0, 17, 1]], [18, 17, [17, 16, 0]], [18, 9, [9, 8, 10]],
  ]) {
    const { targets } = scene(items.slice(0, size), selected);
    assert.deepEqual([...targets.values()], order.map(i => items[i]));
    for (const [group, item] of targets) {
      assert.deepEqual(captions(group), [item.text, item.label]);
      assert.equal(Math.sign(group.position.x), group.name === 'Reading core' ? 0
        : item === items[(selected + 1) % size] ? 1 : -1);
    }
  }
});

test('long exact text, zero and unavailable readings survive without numerical reconstruction', () => {
  const long = '3,432,100 tokens · $44.5900 · partial coverage';
  const samples = [
    { id: 'a', label: 'Estimated cost', value: null, text: long },
    { id: 'b', label: 'Meter', value: 0, text: '0.00%' },
    { id: 'c', label: 'Status', value: null, text: 'Unavailable', state: 'unavailable' },
  ];
  const { targets } = scene(samples);
  for (const [group, item] of targets) {
    assert.equal(captions(group).at(-1), item.label);
    assert.equal(captions(group).slice(0, -1).join(''), item.text);
  }
});

test('a long reading breaks between its words and only a word longer than a line is cut', () => {
  const printed = (text, state) => {
    const { root } = scene([{ id: 'one', label: 'Reading', value: 1, text, state }]);
    return captions(root).slice(0, -1);
  };
  const costs = ['$0', '$41.20', '$12,345.67', '$4,296,350.18'];
  const texts = ['0', '12.3M', '316.4M', '2,508,900,010'].flatMap(amount => costs.flatMap(cost => [
    `${amount} tokens · ${cost}`, `5-hour · ${amount} · Weekly · ${cost}`, `${amount} · ${cost} · partial coverage`,
  ]));
  for (const text of texts) for (const state of ['measured', 'cached', 'partial']) {
    const lines = printed(text, state);
    for (const word of text.split(' ')) {
      assert.ok(lines.some(line => line.split(' ').includes(word)), `${word} is cut in ${JSON.stringify(lines)}`);
    }
    assert.ok(lines.length <= 4 && lines.every(line => line.trim()), JSON.stringify(lines));
  }
  const address = 'a.very.long.example.name@example.invalid';
  assert.equal(printed(address).join(''), address);
  assert.ok(printed(address).every(line => line.length <= 17));
});

function canvasFixture(t) {
  const document = Object.getOwnPropertyDescriptor(globalThis, 'document');
  t.after(() => {
    if (document) Object.defineProperty(globalThis, 'document', document);
    else delete globalThis.document;
  });
  function createElement() {
    const context = {
      beginPath() {}, roundRect() {}, fill() {},
      measureText(text) { return { width: text.length * parseInt(this.font.split(' ')[1], 10) }; },
      clearRect() { this.text = ''; },
      fillText(text) { this.text = text; },
    };
    return { getContext: () => context };
  }
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { createElement } });
}

test('canvas lettering retains exact wide measurements and context without clipping or ellipses', t => {
  canvasFixture(t);
  const root = new THREE.Group();
  const wide = 'WWWWMMMMWWWWMMMM';
  const samples = [{ id: 'wide', label: 'Time', series: 'Wind speed', text: wide }];
  const update = constellation({
    root, label: caption, selected: 'wide', exhibit: { kind: 'ribbon', items: samples },
    phase: { time: { value: 0 }, enabled: true }, pick() {},
  });
  update(1, 0, front);
  for (const [name, expected] of [['Measurement', wide], ['Caption', 'Wind speed · Time']]) {
    const canvas = root.getObjectByName(name).material.map.image;
    const context = canvas.getContext('2d');
    assert.equal(context.text, expected);
    assert.ok(context.measureText(expected).width <= canvas.width);
  }
});

test('the stage canvas preserves wide values and reaches past the end of a page', async t => {
  const { assembly } = await import('../hologram/stage.js');
  canvasFixture(t);
  const wide = 'WWWWMMMMWWWWMMMM';
  const readings = items.map((item, i) => i === 4 ? { ...item, text: wide } : item);
  const model = assembly({ id: 'notes', kind: 'deck', items: readings }, readings[4].id, 'sculpted', true);
  t.after(() => model.dispose());
  model.unfold(1, 0, front);
  const text = [];
  model.expanded.traverseVisible(node => {
    if (node.material?.map) text.push(node.material.map.image.getContext('2d').text);
  });
  assert.ok(text.includes(wide));
  assert.ok(text.includes(readings[5].text));
  assert.ok(text.includes(readings[3].text));
  model.unfold(0, 0, front);
  assert.equal(model.expanded.visible, false);
});

for (const [style, dark] of [['cinematic', true], ['mechanical', false], ['sculpted', true], ['holographic', true]]) {
  test(style + ' fits the stage in both directions and keeps the miniature space open', () => {
    const { root, frame } = scene(items, 4, style, dark);
    const p = new THREE.Vector3();
    for (const f of [0, 0.12, 0.3, 0.58, 0.71, 0.9, 1, 0.8, 0.54, 0.09, 0]) {
      frame(f, f * 12, new THREE.Vector3(70 * Math.cos(f * 8), 380, 240));
      let visible = 0;
      root.traverseVisible(node => {
        if (!node.isMesh && !node.isLine) return;
        visible++;
        const attribute = node.geometry.attributes.position;
        for (let i = 0; i < attribute.count; i++) {
          p.fromBufferAttribute(attribute, i).applyMatrix4(node.matrixWorld);
          assert.ok(Math.abs(p.x) < 39 && p.y >= 0 && p.y <= 44 && p.z >= 5 && p.z <= 47);
          if (f === 1) assert.ok(p.y > 10);
        }
      });
      assert.equal(visible > 0, f > 0);
    }
  });
}

function assertCenterPick(group, item, targets, root, scale, passes, projection) {
  const center = group.position.clone().multiplyScalar(scale);
  let hits = 0;
  for (const pass of passes) {
    const p = center.clone().project(pass.camera);
    if (Math.abs(p.y) > 1 || Math.abs(p.x) > 1) continue;
    const x = (pass.x + (p.x + 1) * pass.width / 2) / 2;
    const y = (viewport.bufferHeight - pass.y - (p.y + 1) * pass.height / 2) / 2;
    let node = projection.pick(x, y, [root])?.object;
    while (node && !targets.has(node)) node = node.parent;
    assert.equal(targets.get(node), item);
    hits++;
  }
  assert.equal(hits, 1);
}

for (const mode of ['flat', 'duo']) {
  test(mode + ' picks each moving reading by its own ID during a three-way exchange', () => {
    const samples = items.slice(0, 3);
    const before = scene(samples);
    const { frame, root, targets } = scene(samples, 1);
    const config = { ...defaults, mode };
    const scale = mode === 'duo' ? fitScale(config) : 1;
    root.scale.setScalar(scale);
    const projection = createProjection();
    const passes = projection.update({ ...viewport, config, eye: front });
    const eye = passes[0].camera.position.clone().divideScalar(scale);
    before.frame(1, 0, eye);
    const flight = constellationFlight(before.root);
    for (const t of [0, 0.2, 0.5, 0.8, 1]) {
      frame(1, 0, eye, flight, t);
      for (const [group, item] of targets) {
        assertCenterPick(group, item, targets, root, scale, passes, projection);
      }
    }
  });

  test(mode + ' casts through the visible reading centers after turning and shifting the eye', () => {
    const { root, targets, frame } = scene();
    const config = { ...defaults, mode };
    const scale = mode === 'duo' ? fitScale(config) : 1;
    root.scale.setScalar(scale);
    const projection = createProjection();
    for (const eye of [front, new THREE.Vector3(-60, 320, 280), new THREE.Vector3(40, 200, 440)]) {
      const passes = projection.update({ ...viewport, config, eye });
      const localEye = passes[0].camera.position.clone().multiplyScalar(1 / scale);
      frame(1, 7.27, localEye);
      for (const [group, item] of targets) {
        const normal = new THREE.Vector3(0, 0, 1).applyQuaternion(group.quaternion);
        assert.ok(normal.distanceTo(localEye.clone().sub(group.position).normalize()) < 1e-6);
        assertCenterPick(group, item, targets, root, scale, passes, projection);
      }
    }
  });
}

test('folded Spread keeps the glass inside one panel and the readings pickable through a swap',()=>{
  const seat={y:314,z:223};
  const header=92;
  for(const count of [2,3,5]){
    const values=items.slice(0,count);
    const left=scene(values), right=scene(values,1);
    const world=new THREE.Group();
    world.add(left.root,right.root);
    for(const [angle,y,z,widthMm,heightMm,hinge] of [
      [134.06,314,223,103.8,147.7,.5],[111.13,180,410,103.8,147.7,.5],
      [90,600,120,103.8,147.7,.5],[90,180,240,80,157.72,.4],[150,380,240,190,95,.4],
    ]){
      const config={...defaults,mode:'duo',tabletop:true,seat,widthMm,heightMm,hinge,angle,stripMm:6};
      const scale=fitScale(config),projection=createProjection();
      world.scale.setScalar(scale);
      for(const x of [-115,0,115]){
        const view=new THREE.Vector3(x,y,z);
        const passes=projection.update({...viewport,config,eye:view});
        for(const {phase} of [left,right]) Object.assign(phase,{
          folded:true,config,passes,scale:{value:scale},reservedTop:header*heightMm/viewport.height
        });
        const eye=view.clone().divideScalar(scale);
        left.frame(1,0,eye);
        const flight=constellationFlight(left.root);
        const pass=passes[0];
        for(let i=0;i<=24;i++){
          right.frame(1,0,eye,flight,i/24);
          world.updateMatrixWorld(true);
          if(angle===134.06) assert.equal(right.root.scale.x,left.root.scale.x);
          for(const group of right.root.children){
            if(!group.visible || group.userData.opacity<.1) continue;
            const project=(u,v,d)=>new THREE.Vector3(u,v,d).applyMatrix4(group.matrixWorld).project(pass.camera);
            for(const u of [-9.7,9.7]) for(const v of [-5.6,5.6]){
              const point=project(u,v,-1.9);
              assert.ok(Math.abs(point.x)<1 && point.y>-1 && (1-point.y)*pass.height/4>header);
            }
            const p=project(0,0,0);
            const hit=projection.pick((1+p.x)*viewport.width/2,(1-p.y)*pass.height/4,[right.root]);
            assert.equal(hit?.object?.userData?.readingId,group.userData.readingId);
          }
        }
      }
    }
  }
});

test('expansion is reversible, the shared clock drives light and spin leaves labels stable', () => {
  const { root, frame, phase } = scene();
  const core = root.getObjectByName('Reading core');
  const marks = core.getObjectByName('Laser etch');
  const { motion, turn, clockTime, scan } = marks.material.uniforms;
  const initial = core.matrixWorld.clone();
  assert.deepEqual(core.position.toArray(), [0, 22, 26]);
  assert.equal(clockTime, phase.time);
  phase.enabled = false;
  frame(1, -1.95);
  assert.equal(motion.value, 0);
  assert.equal(turn.value, -1.95);
  assert.ok(core.matrixWorld.equals(initial));
  phase.enabled = true;
  frame(0);
  assert.deepEqual(captions(root), []);
  frame(0.45);
  assert.equal(scan.value, 0.45);
  assert.deepEqual(captions(root), [items[0].text, items[0].label]);
  frame(1);
  assert.ok(core.matrixWorld.equals(initial));
  assert.equal(motion.value, 1);
  assert.equal(scan.value, 1);
  assert.equal(captions(root).length, 6);
});

test('the far reading clears the center at the most oblique tracked flat viewpoints', () => {
  const { root, targets, frame } = scene();
  const projection = createProjection();
  const framing = { kind: 'skyline', spread: 1, top: 75, bottom: 655, points: [new THREE.Vector3(0, 21, 26)] };
  const core = root.getObjectByName('Reading core');
  for (const x of [-70, 70]) {
    for (const y of [180, 260, 380]) {
      const eye = new THREE.Vector3(x, y, 240);
      const [{ camera }] = projection.update({ ...viewport, framing, eye });
      frame(1, 0.63, camera.position);
      const origin = core.position.clone().sub(camera.position);
      function horizontalBounds(group) {
        const bounds = new THREE.Box3();
        const point = new THREE.Vector3();
        group.traverseVisible(node => {
          if (!node.geometry) return;
          const points = node.geometry.attributes.position;
          for (let i = 0; i < points.count; i++) {
            bounds.expandByPoint(point.fromBufferAttribute(points, i).applyMatrix4(node.matrixWorld).project(camera));
          }
        });
        return bounds;
      }
      const center = horizontalBounds(core);

      for (const group of targets.keys()) {
        if (group === core) continue;
        const bounds = horizontalBounds(group);
        assert.ok(bounds.max.x < center.min.x || bounds.min.x > center.max.x, [x, y, group.position.x]);
        const bearing = group.position.clone().sub(camera.position);
        const radius = 10.9;
        const gap = origin.angleTo(bearing) - Math.asin(radius / origin.length())
          - Math.asin(radius * group.scale.x / bearing.length());
        assert.ok(gap > 0);
        const marks = group.getObjectByName('Laser etch');
        assert.equal(marks.material.uniforms.bearing.value, group.rotation.y);
        assert.ok(Math.abs(marks.rotation.y) > .01);
      }
    }
  }
});

test('fresh eye positions shift the etching and caption relative to the value without a clock tick', () => {
  const { frame, root } = scene();
  const core = root.getObjectByName('Reading core');
  const value = core.getObjectByName('Measurement');
  const title = core.getObjectByName('Caption');
  const marks = core.getObjectByName('Laser etch');
  for (const sign of [-1, 1]) {
    frame(1, 0, new THREE.Vector3(sign * 70, 190, 240));
    assert.ok(value.position.x * sign < 0);
    assert.ok(title.position.x * sign > 0);
    assert.ok(marks.rotation.y * sign < 0);
    assert.equal(marks.material.uniforms.clockTime.value, 0);
  }
});
