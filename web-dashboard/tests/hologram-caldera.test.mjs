import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caldera } from '../hologram/worlds/caldera.js';
import { sectors, turn } from '../hologram/worlds/basalt.js';

function scene(values, selected = 0, max = 100, style = 'cinematic') {
  const root = new THREE.Group(), hit = new Map(), frames = [], ticks = [], cleanup = [];
  const items = values.map((value,i) => ({
    id: String(i), value, state: value === null ? 'unavailable' : 'measured',
    text: value === null ? 'No sample' : String(value),
  }));
  const kit = {
    root, phase: { enabled: true }, selected: String(selected), exhibit: { items, max }, style,
    color: (_,i) => i%2 ? '#ef9943' : '#5031ef',
    release: fn => cleanup.push(fn), prepareView() {},
    animate: fn => frames.push(fn), tick: fn => ticks.push(fn),
    pick: (mesh,item) => hit.set(mesh,item),
    label(text,w,h) {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w,h));
      mesh.name = text;
      return mesh;
    },
  };
  caldera(kit);
  function frame(t) {
    frames.forEach(fn => fn(t));
    root.updateMatrixWorld(true);
  }
  function pick(origin,direction = [0,-1,0]) {
    const ray = new THREE.Raycaster(new THREE.Vector3(...origin),new THREE.Vector3(...direction));
    const [first] = ray.intersectObject(root);
    if (!first) return;
    const target = hit.get(first.object);
    return (typeof target === 'function' ? target(first) : target)?.id;
  }
  const top = (share,r = 19.55) => pick([r*Math.sin(share*turn),32,-r*Math.cos(share*turn)]);
  frame(1);
  return { root,kit,top,pick,frame,cleanup,tick: t => ticks.forEach(fn => fn(t)) };
}

test('clockwise rim resolves both sides of a tiny slice on replay and skips missing values', () => {
  const {top,frame,root} = scene([25,0,null,.2,30],3);
  const shelf = root.getObjectByName('Caldera').geometry;
  const original = shelf.attributes.position.array.slice();
  frame(0);
  assert.equal(top(.12),undefined);
  for (const t of [.05,.7,.32,.98,.05]) {
    frame((.25+t*.002)*.62);
    assert.equal(top(.249),'0');
    assert.equal(top(.25+t*.001),'3');
    assert.equal(top(.25+t*.002+.00001),undefined);
  }
  frame(1);
  assert.deepEqual(shelf.attributes.position.array,original);
  assert.equal(top(.25199),'3');
  assert.equal(top(.25201),'4');
  assert.equal(top(.553),undefined);
});

test('inner and outer tracks keep overage, and cut faces face both directions', () => {
  const {top} = scene([120,0,null,13],2);
  assert.equal(top(0,0),'2');
  assert.equal(top(.9,14),'0');
  assert.equal(top(.1),'0');
  assert.equal(top(.3),'3');
  assert.equal(top(.4),undefined);
  const {pick} = scene([25]);
  assert.equal(pick([-6,4,-14],[1,0,0]),'0');
  assert.equal(pick([14,4,6],[0,0,-1]),'0');
});

test('zero and unavailable readings remain selectable by text without making land', () => {
  const {root,top} = scene([0,null],1);
  assert.ok(root.getObjectByName('No sample'));
  assert.equal(top(.1),undefined);
  assert.equal(top(0,0),'1');
  assert.equal(root.getObjectByName('Caldera'),undefined);
});

test('fractional tails keep their original width and selection uses the supplied tint', () => {
  for (const [max,values] of [[.3,[.1,.2]],[1,[1,1e-19]],[100,[25,.000001,50]]]) {
    const arcs = sectors({exhibit:{max,items:values.map((value,id)=>({value,id}))},selected:1,color:()=> '#871dec'});
    assert.equal(arcs.length,values.length);
    assert.equal(arcs[1].lane,0);
    assert.equal(arcs[1].width,values[1]/max*turn);
    assert.equal(arcs[1].active,1);
    assert.equal(arcs[1].color.getHexString(),'871dec');
  }
});

test('all finishes animate, release weather maps and keep scenery out of picks and bounds', () => {
  const finishes = new Set();
  for (const style of ['cinematic','mechanical','sculpted','holographic']) {
    const {root,kit,tick,cleanup} = scene(Array(8).fill(1),1,8,style);
    const rock = root.getObjectByName('Caldera');
    finishes.add(rock.material.fragmentShader);
    const uniforms = rock.material.uniforms;
    tick(7);
    assert.equal(uniforms.seconds.value,7);
    kit.phase.enabled = false;
    tick(9);
    assert.equal(uniforms.seconds.value,0);
    let tris = 0, disposed = 0;
    for (const node of root.children) {
      tris += node.geometry.index.count/3;
      if (node.userData.light) {
        const hits = [];
        node.raycast(null,hits);
        assert.deepEqual(hits,[]);
      } else {
        node.geometry.computeBoundingBox();
        assert.ok(node.geometry.boundingBox.max.y <= 16);
      }
    }
    assert.ok(root.children.length < 25);
    assert.ok(tris < 90000);
    for (const u of [uniforms.grain,uniforms.shore]) u.value.addEventListener('dispose',() => disposed++);
    cleanup.forEach(fn => fn());
    assert.equal(disposed,2);
  }
  assert.equal(finishes.size,4);
});

test('long tails keep constant draw count and individual pick targets', () => {
  const {root,top} = scene(Array(4096).fill(1),0,4096);
  assert.ok(root.children.length < 25);
  for (const i of [0,123,344,511,4095]) assert.equal(top((i+.5)/4096),String(i));
});

test('the sweeping face closes the live sector and its rim bridges submerged seams', () => {
  const {root,frame,pick,top} = scene([50,50]);
  frame(.62*.25);
  const edge = root.getObjectByName('Leading edge');
  assert.ok(edge.visible);
  assert.equal(pick([14,3,6],[0,0,-1]),'0');
  frame(1);
  assert.equal(edge.visible,false);
  assert.equal(top(.49999),'0');
  assert.equal(top(.50001),'1');
  const {position,edges,surface} = root.getObjectByName('Caldera').geometry.attributes;
  let low = false, high = false;
  for (let i = 0; i < position.count; i++) {
    if (Math.abs(edges.getZ(i)-Math.PI) > 1e-5) continue;
    if (surface.getX(i) > .8 && position.getY(i) < 0) low = true;
    if (surface.getZ(i) === 1 && position.getY(i) > 2) high = true;
  }
  assert.ok(low && high);
});

test('the advancing face inherits the color and highlight of its current sector, including reversal', () => {
  const {root,frame} = scene([25,75],1);
  const {dye,surface,edges} = root.getObjectByName('Leading edge').geometry.attributes;
  for (const fraction of [.1,.4,.63,.08]) {
    frame(.62*fraction);
    const second = fraction > .25;
    const color = new THREE.Color(second ? '#ef9943' : '#5031ef');
    for (let i=0; i<dye.count; i++) {
      assert.equal(surface.getW(i),Number(second));
      assert.ok(Math.abs(dye.getX(i)-color.r)<1e-6);
      assert.ok(Math.abs(edges.getZ(i)-fraction*turn)<1e-6);
    }
  }
});
