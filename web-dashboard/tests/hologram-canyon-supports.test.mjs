import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { canyon } from '../hologram/worlds/canyon.js';
import { createWorld } from '../hologram/stage.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { defaults } from '../hologram/projection.js';
import { programFor, drawStyle, writesDepth } from '../../ios-app/Renderer/programs.js';
import { constants } from '../../ios-app/Renderer/constants.js';
import { compileProgram } from '../../scripts/hologram/metal/compile.mjs';
import { nativeLayouts } from '../../scripts/hologram/metal/fields.mjs';

function dunes(x, z) {
  const { smoothstep } = THREE.MathUtils;
  const d = Math.max(Math.abs(x) - 36, Math.abs(z) - 14, 0);
  const ripple = Math.sin(.47 * z + .089 * x + 1.6 * Math.sin(.13 * x + .04 * z));
  const wave = Math.sin(.14 * z - .037 * x + .86 * Math.sin(.13 * z + .06 * x));
  const ridge = .5 + .5 * Math.sin(.24 * z + .054 * x + .96 * Math.sin(.12 * x));
  const edge = Math.abs(z - (21.7 + 2.7 * Math.sin(.139 * x) + 1.27 * Math.sin(.32 * x + .56) + .077 * x));
  const bank = smoothstep(edge, .74, 2.91);
  const pan = smoothstep(d, 0, 11);
  const hills = smoothstep(d, 11, 45);
  const drift = .35 + .31 * wave + .22 * ripple + .61 * ridge ** 3;
  const fan = 1.21 + 1.16 * wave + 2.14 * ridge ** 2 + .45 * Math.sin(.16 * x - .21 * z);
  const gravel = Math.sin(.88 * x + .33 * z) * Math.cos(.56 * z - .38 * x);
  const bed = .36 * bank - .53 * (1 - bank) + .18 * gravel;
  const runnel = smoothstep(z, 5.97, 8.1) * (1 - smoothstep(z, 8.2, 11.6));
  return -.027 - .29 * runnel * (.91 + .24 * gravel) + pan * (drift * bank + bed) + hills * fan;
}

function makeChart(kind) {
  if (kind === 'daily7') {
    return {
      id: 'daily', kind: 'stack', max: 100, start: 2,
      items: Array.from({ length: 7 }, (_, at) => [35, at % 3 === 0 ? null : 25, at === 2 ? 0 : 18].map((value, row) => ({
        at: at * 86400000, end: (at + 1) * 86400000, row, value, id: `${at}-${row}`,
        label: `DEC ${11 + at}`, state: value === null ? 'unavailable' : at === 4 && row === 0 ? 'partial' : 'measured',
        stackTotal: `$${value === null ? 53 : 78}`,
      }))).flat(),
    };
  }
  if (kind === 'gaps9') {
    return {
      id: 'daily', kind: 'stack', max: 100, start: 0,
      items: Array.from({ length: 9 }, (_, at) => (at % 3 === 0 ? [null, null] : [40, 22]).map((value, row) => ({
        at: at * 86400000, end: (at + 1) * 86400000, row, value, id: `${at}-${row}`,
        label: `DEC ${11 + at}`, state: value === null ? 'unavailable' : 'measured',
        stackTotal: at % 3 === 0 ? undefined : '$62',
      }))).flat(),
    };
  }
  if (kind === 'types4') {
    return {
      id: 'tokens', kind: 'stack', max: 100, start: 0,
      items: ['measured', 'partial', 'cached', 'unavailable'].map((state, i) => ({
        id: `${i}-0`, label: `TYPE ${i}`, state, value: state === 'unavailable' ? null : 80 - 15 * i, text: `${80 - 15 * i}M`,
      })),
    };
  }
  if (kind === 'unavailable') {
    return {
      id: 'daily', kind: 'stack', max: 100, start: 0,
      items: Array.from({ length: 5 }, (_, at) => [null, null].map((value, row) => ({
        at: at * 86400000, end: (at + 1) * 86400000, row, value, id: `${at}-${row}`,
        label: `DEC ${11 + at}`, state: 'unavailable',
      }))).flat(),
    };
  }
  return {
    id: 'daily', kind: 'stack', max: 100, start: 0,
    items: [{ at: 0, end: 86400000, row: 0, value: 65, id: '0-0', label: 'DEC 11', state: 'measured', stackTotal: '$65' }],
  };
}

function mountWorld(t, chart) {
  const size = { width: 626, height: 890, bufferWidth: 1878, bufferHeight: 2670, top: 104, bottom: 748 };
  let scene, passes;
  const stage = createWorld({
    init(r) { scene = r; },
    textures: { acquire: () => null, dispose() {} },
    measure: () => size,
    label: (text, w, h, opts) => {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ map: new THREE.Texture() }));
      mesh.userData = { text, secondary: opts?.secondary, w, h };
      return mesh;
    },
    begin(_, views) { passes = views; },
    draw() {}, reflect() {}, present() {}, dispose() {},
  });
  t.after(() => stage.dispose());
  stage.resize();
  stage.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
  function frame(modeCfg, eyeArr, turn = 0, lift = 0, progress = 1) {
    const eye = new THREE.Vector3(...eyeArr);
    const halfAngle = (180 - 134.06) * Math.PI / 360;
    const cfg = { ...defaults, auto: true, ...modeCfg, seat: eye, stripMm: 0, angle: 134.06, bendRadius: 3.1 / halfAngle };
    stage.frame(cfg, eye, progress, 10, true, 16, { angle: turn * Math.PI / 180, lift });
    scene.updateMatrixWorld(true);
    return { eye, worldRoot: scene.children[0].children[0], passes };
  }
  return { stage, frame, size };
}

test('canyon label supports stay planted, clear plaques and remain visible across 360, lean, rise and all display modes', t => {
  const poses = [
    ['seated-front', { mode: 'duo', tabletop: true }, [0, 314, 223], 0, 0],
    ['seated-low', { mode: 'duo', tabletop: true }, [0, 260, 350], 0, 0],
    ['seated-steep', { mode: 'duo', tabletop: true }, [0, 380, 240], 0, 0],
    ['seated-lean-l', { mode: 'duo', tabletop: true }, [-95, 300, 250], 0, 0],
    ['seated-lean-r', { mode: 'duo', tabletop: true }, [95, 300, 250], 0, 0],
    ['seated-45', { mode: 'duo', tabletop: true }, [0, 314, 223], 45, 0],
    ['seated-75', { mode: 'duo', tabletop: true }, [0, 314, 223], 75, 0],
    ['seated-90', { mode: 'duo', tabletop: true }, [0, 314, 223], 90, 0],
    ['seated-105', { mode: 'duo', tabletop: true }, [0, 314, 223], 105, 0],
    ['seated-180', { mode: 'duo', tabletop: true }, [0, 314, 223], 180, 0],
    ['seated-270', { mode: 'duo', tabletop: true }, [0, 314, 223], 270, 0],
    ['seated-rise-50', { mode: 'duo', tabletop: true }, [0, 314, 223], 30, .5],
    ['seated-rise-100', { mode: 'duo', tabletop: true }, [0, 314, 223], 95, 1],
    ['seated-rise-lean', { mode: 'duo', tabletop: true }, [95, 250, 240], 110, 1],
    ['old-folded', { mode: 'duo', tabletop: false }, [0, 310, 350], 0, 0],
    ['old-folded-90', { mode: 'duo', tabletop: false }, [0, 310, 350], 90, 0],
    ['flat-front', { mode: 'flat', tabletop: false }, [0, 0, 500], 0, 0],
    ['flat-90', { mode: 'flat', tabletop: false }, [0, 0, 500], 90, 0],
    ['flat-180', { mode: 'flat', tabletop: false }, [0, 0, 500], 180, 0],
  ];

  const m = new THREE.Matrix4();
  const v = new THREE.Vector3();
  const nVec = new THREE.Vector3();

  for (const kind of ['daily7', 'gaps9', 'types4', 'unavailable', 'single']) {
    const chart = makeChart(kind);
    const { frame } = mountWorld(t, chart);
    for (const [name, modeCfg, eyeArr, turn, lift] of poses) {
      const { eye, worldRoot, passes } = frame(modeCfg, eyeArr, turn, lift);
      const plates = worldRoot.children.filter(n => n.name === 'Survey label');
      const stones = worldRoot.getObjectByName('Survey cairns');
      const stakes = worldRoot.getObjectByName('Survey stakes');
      assert.ok(stones && stakes, `${kind} ${name} missing supports`);
      assert.equal(stones.count, plates.length);
      assert.equal(stakes.count, plates.length * 5);
      assert.equal(stones.userData.light, true);
      assert.equal(stakes.userData.light, true);
      assert.equal(stones.frustumCulled, false);
      assert.equal(stakes.frustumCulled, false);

      const hits = [];
      stones.raycast(new THREE.Raycaster(), hits);
      stakes.raycast(new THREE.Raycaster(), hits);
      assert.equal(hits.length, 0);

      const stonePos = stones.geometry.attributes.position;
      const barPos = stakes.geometry.attributes.position;
      const barShade = stakes.geometry.attributes.shade;
      for (let k = 0; k < barShade.count; k++) assert.ok(barShade.getX(k) < 0);

      for (let i = 0; i < plates.length; i++) {
        const pl = plates[i];
        const sc = pl.scale.x;
        const C = pl.position;
        const plMat = new THREE.Matrix4().compose(pl.position, pl.quaternion, pl.scale);
        const invPl = plMat.clone().invert();
        nVec.set(0, 0, 1).applyQuaternion(pl.quaternion).normalize();
        const plBotY = C.y - pl.userData.h * .5 * sc * Math.cos(pl.rotation.x);
        const baseY = Math.min(dunes(C.x, C.z), plBotY - .24 * sc);

        stones.getMatrixAt(i, m);
        assert.ok(m.determinant() > 0, `${kind} ${name} col ${i} stone winding`);
        let sMinY = Infinity, sMaxY = -Infinity;
        for (let k = 0; k < stonePos.count; k++) {
          v.fromBufferAttribute(stonePos, k).applyMatrix4(m);
          sMinY = Math.min(sMinY, v.y);
          sMaxY = Math.max(sMaxY, v.y);
        }
        assert.ok(sMinY < baseY - .1 * sc, `${kind} ${name} col ${i} cairn not buried`);
        assert.ok(sMaxY < plBotY - .05 * sc, `${kind} ${name} col ${i} cairn hits plaque`);

        for (let p = 0; p < 5; p++) {
          stakes.getMatrixAt(i * 5 + p, m);
          assert.ok(m.determinant() > 0, `${kind} ${name} col ${i} stake ${p} winding`);
          const lenY = new THREE.Vector3().setFromMatrixColumn(m, 1).length();
          if (p < 4) assert.ok(lenY > .3 * sc, `${kind} ${name} col ${i} stake ${p} collapsed`);
          let contact=-Infinity;
          for (let k = 0; k < barPos.count; k++) {
            v.fromBufferAttribute(barPos, k).applyMatrix4(m);
            const sd = v.clone().sub(C).dot(nVec) / sc;
            contact=Math.max(contact,sd);
            assert.ok(p === 4 ? sd < 1e-5 : sd < -.05, `${kind} ${name} col ${i} stake ${p} pokes plaque (${sd})`);
            if (p === 4) {
              const lp = v.clone().applyMatrix4(invPl);
              const r = .35 * (pl.userData.h * .5);
              const dx = Math.max(0, Math.abs(lp.x) - (pl.userData.w * .5 - r));
              const dy = Math.max(0, Math.abs(lp.y) - (pl.userData.h * .5 - r));
              assert.ok(Math.hypot(dx, dy) < r - .04, `${kind} ${name} col ${i} backing pokes corner`);
            }
          }
          if(p===4) assert.ok(Math.abs(contact)<1e-5);
        }

        if (kind === 'daily7' && i === 3 && (name === 'seated-front' || name === 'seated-low' || name === 'seated-steep')) {
          const projectY = pt => {
            const wpt = pt.clone().applyMatrix4(worldRoot.matrixWorld);
            const pass = passes[wpt.y * eye.z < wpt.z * eye.y ? 1 : 0] || passes[0];
            return (1 - wpt.clone().project(pass.camera).y) * .5 * pass.height;
          };
          const pBot = new THREE.Vector3(0, -pl.userData.h * .5, 0).applyMatrix4(plMat);
          stakes.getMatrixAt(i * 5, m);
          const stCenter = new THREE.Vector3().setFromMatrixPosition(m);
          const stakeJoin = new THREE.Vector3(stCenter.x, sMaxY, stCenter.z + .16 * sc);
          const cairnEdge = new THREE.Vector3(C.x, baseY, C.z + 2.2 * sc);
          assert.ok(projectY(stakeJoin) > projectY(pBot) + 2, `${name} front stakes hidden`);
          assert.ok(projectY(cairnEdge) > projectY(pBot) + 12, `${name} cairn plinth hidden`);
        }
      }
    }
  }
});

test('supports honor staggered entrance reveal, mixed-gap shadow mask, empty survey and geometry budgets', t => {
  const gapChart = makeChart('gaps9');
  const { frame } = mountWorld(t, gapChart);
  const seated = { mode: 'duo', tabletop: true };

  const early = frame(seated, [0, 314, 223], 0, 0, .12).worldRoot;
  assert.equal(early.getObjectByName('Survey cairns').visible, false);
  assert.equal(early.getObjectByName('Survey stakes').visible, false);
  assert.equal(early.getObjectByName('Painted dunes').material.uniforms.survey.value[3], 0);

  const mid = frame(seated, [0, 314, 223], 0, 0, .24).worldRoot;
  const midVis = mid.getObjectByName('Painted dunes').material.uniforms.survey.value[3];
  assert.ok(midVis > 0 && midVis < 9);
  const m = new THREE.Matrix4();
  mid.getObjectByName('Survey cairns').getMatrixAt(8, m);
  assert.equal(m.elements[13], -99);

  const settled = frame(seated, [0, 314, 223], 0, 0, 1).worldRoot;
  const sArr = settled.getObjectByName('Painted dunes').material.uniforms.survey.value;
  assert.equal(sArr[3], 9);
  assert.equal(sArr[11], 0b110110110);
  settled.getObjectByName('Survey cairns').getMatrixAt(8, m);
  assert.ok(m.elements[13] > -5);

  let draws = 0, triangles = 0;
  for (const node of settled.children) {
    draws++;
    triangles += (node.geometry.index || node.geometry.attributes.position).count / 3 * (node.count || 1);
  }
  assert.ok(draws < 32, String(draws));
  assert.ok(triangles < 70000, String(triangles));

  const emptyRoot = new THREE.Group();
  const cleanup = [];
  canyon({
    root: emptyRoot, phase: { time: { value: 0 } }, style: 'cinematic', selected: null,
    exhibit: { id: 'daily', items: [], max: 100 }, color: () => '#55ccee',
    label: (text, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h)),
    pick: () => {}, animate: fn => fn(1), tick: () => {}, release: fn => cleanup.push(fn),
  });
  t.after(() => {
    new Set(emptyRoot.children.flatMap(n => [n.geometry, n.material])).forEach(r => r.dispose());
    cleanup.forEach(fn => fn());
  });
  assert.equal(emptyRoot.getObjectByName('Survey cairns'), undefined);
  assert.equal(emptyRoot.getObjectByName('Survey stakes'), undefined);
  assert.equal(emptyRoot.getObjectByName('Painted dunes').material.uniforms.survey.value[3], 0);
});

test('side turns keep each survey stop in front of the rock and tap the printed date in the selected provider', t=>{
  const seat=new THREE.Vector3(0,314,223);
  const eye=seat.clone(),probe=new THREE.Vector3(),direction=new THREE.Vector3();
  const ray=new THREE.Raycaster(),slot=new THREE.Matrix4();
  for(const kind of ['daily7','gaps9']) {
    const chart=makeChart(kind);
    const {stage,scene,frame,display}=foldedWorld(t,chart,0);
    const mesas=scene.getObjectsByProperty('name','Navajo sandstone');
    const supports=scene.getObjectByName('Survey stakes');
    const clear=point=>{
      ray.set(eye,direction.copy(point).sub(eye).normalize());
      ray.far=eye.distanceTo(point)-.0001;
      return !ray.intersectObjects(mesas,false).length;
    };
    for(const x of [0,-90,90]) {
      eye.x=x;
      const provider=x===0 ? 0 : 1;
      stage.set(chart,'0-'+provider,'cinematic',true,'selection');
      const labels=scene.getObjectsByProperty('name','Survey label');
      for(const yaw of [0,35,52,64,70,75,82,87,90,94,98,102,105,110,116,124,140,180,230,246,258,270,278,286,297,310,338]) {
        frame(eye,yaw,134.06,x ? 6 : 0,seat);
        for(const plate of labels) {
          const i=Number(plate.userData.text.split(' ').at(-1))-11;
          const key=[kind,x,yaw,i].join('/');
          assert.ok(clear(plate.getWorldPosition(probe)),key+' enamel');
          for (const u of [-.31,0,.31]) {
            probe.set(plate.geometry.parameters.width*u,0,0).applyMatrix4(plate.matrixWorld);
            const [px,py]=display(probe);
            assert.ok(px>0 && px<1 && py*890<748,key+' edge');
            assert.equal(stage.point(px,py)?.item.id,i+'-'+provider,key);
          }
          let visible=0;
          for(let post=0;post<4;post++) {
            supports.getMatrixAt(5*i+post,slot);
            if(clear(probe.setFromMatrixPosition(slot).applyMatrix4(supports.matrixWorld))) visible++;
          }
          assert.ok(visible>0,key+' support');
        }
      }
    }
  }
});

test('inspection clears and restores the entire survey, including the shadows of its stands',t=>{
  const chart=makeChart('daily7');
  const {stage,scene}=foldedWorld(t,chart);
  const eye=new THREE.Vector3(0,314,223);
  const cfg={...defaults,mode:'duo',seat:eye,auto:true,tabletop:true,angle:134.06};
  const shadow=scene.getObjectByName('Painted dunes').material.uniforms.survey.value;
  for(const inspect of [false,true,false]) {
    stage.frame(cfg,eye,1,10,true,500,{angle:1.787,inspect});
    for(const name of ['Survey label','Survey cairns','Survey stakes','Survey markers']){
      assert.equal(scene.getObjectByName(name).layers.isEnabled(0),!inspect,name);
    }
    assert.equal(shadow[3],inspect ? 0 : 7);
  }
});

test('supports preserve label text, status metadata, tap picking and compile cleanly for Metal', t => {
  const chart = makeChart('daily7');
  const { stage, frame, size } = mountWorld(t, chart);
  const { eye, worldRoot, passes } = frame({ mode: 'duo', tabletop: true }, [0, 314, 223], 0, 0, 1);
  const plates = worldRoot.children.filter(n => n.name === 'Survey label');
  assert.equal(plates.length, 7);
  assert.equal(plates[4].userData.secondary, 'Partial $78');
  const types = mountWorld(t, makeChart('types4')).frame({ mode: 'duo', tabletop: true }, [0, 314, 223], 0, 0, 1);
  assert.deepEqual(types.worldRoot.children.filter(n => n.name === 'Survey label')
    .map(({ userData: { text, secondary, h } }) => [text, secondary, h]),
    [['TYPE 0', '', 2.18], ['TYPE 1', 'Partial', 4.18], ['TYPE 2', 'Cached', 4.18], ['TYPE 3', '', 2.18]]);
  assert.equal(plates[0].userData.text, 'DEC 11');

  const toCss = pt => {
    const pass = passes[pt.y * eye.z < pt.z * eye.y ? 1 : 0] || passes[0];
    const cl = pt.clone().project(pass.camera);
    return [
      (1 + cl.x) * .5 * size.width,
      (size.bufferHeight - pass.y - pass.height * (1 + cl.y) * .5) * (size.height / size.bufferHeight),
    ];
  };
  const markers = worldRoot.getObjectByName('Survey markers');
  const markerMat = new THREE.Matrix4();
  markers.getMatrixAt(0, markerMat);
  const markerWorld = new THREE.Vector3().setFromMatrixPosition(markerMat).applyMatrix4(markers.matrixWorld);
  const [mx, my] = toCss(markerWorld);
  assert.equal(stage.pick(mx, my)?.id, '0-1');

  const firstMesa = worldRoot.children.find(n => n.name === 'Navajo sandstone');
  const mesaWorld = firstMesa.position.clone().add(new THREE.Vector3(0, 6, 0)).applyMatrix4(worldRoot.matrixWorld);
  const [bx, by] = toCss(mesaWorld);
  assert.equal(stage.pick(bx, by)?.id, '0-0');

  const unavail = makeChart('unavailable');
  const uMount = mountWorld(t, unavail);
  const uFrame = uMount.frame({ mode: 'duo', tabletop: true }, [0, 314, 223], 0, 0, 1);
  const uMarkers = uFrame.worldRoot.getObjectByName('Survey markers');
  uMarkers.getMatrixAt(3, markerMat);
  const uWorld = new THREE.Vector3().setFromMatrixPosition(markerMat).applyMatrix4(uMarkers.matrixWorld);
  const uPass = uFrame.passes[uWorld.y * uFrame.eye.z < uWorld.z * uFrame.eye.y ? 1 : 0] || uFrame.passes[0];
  const uCl = uWorld.clone().project(uPass.camera);
  const ux = (1 + uCl.x) * .5 * uMount.size.width;
  const uy = (uMount.size.bufferHeight - uPass.y - uPass.height * (1 + uCl.y) * .5) * (uMount.size.height / uMount.size.bufferHeight);
  assert.equal(uMount.stage.pick(ux, uy)?.id, '1-1');

  const talus = worldRoot.children.find(n => n.name === 'Alluvial talus');
  const cairns = worldRoot.getObjectByName('Survey cairns');
  const stakes = worldRoot.getObjectByName('Survey stakes');
  const dunesMesh = worldRoot.getObjectByName('Painted dunes');
  const cliffsMesh = worldRoot.getObjectByName('Painted cliffs');

  const talusProg = programFor(talus);
  assert.equal(programFor(cairns).key, talusProg.key);
  assert.equal(programFor(stakes).key, talusProg.key);

  const writer = constants();
  const cam = new THREE.PerspectiveCamera(45, 1, 1, 1000);
  cam.position.set(0, 314, 223);
  cam.lookAt(0, 0, 0);
  cam.updateMatrixWorld(true);
  writer.prepare(cam, 900, 900, 900, 0, 0);

  for (const node of [cairns, stakes, dunesMesh, cliffsMesh]) {
    const prog = programFor(node);
    const { source, ...layout } = compileProgram({ ...prog, writesDepth: writesDepth(node.material) });
    assert.ok(source.includes(prog.key + '_f'));
    drawStyle(node, layout);
    const packed = Function('return ' + nativeLayouts({ [prog.key]: layout }))()[prog.key];
    const buf = new Float32Array(packed.bytes >> 2);
    const bits = new Int32Array(buf.buffer);
    writer.write(buf, bits, 0, node, { layout: packed, view: true, inverse: true });
    if (node === dunesMesh) {
      const sField = layout.uniforms.find(u => u.name === 'survey');
      assert.equal(sField.type, 'vec4');
      assert.equal(sField.count, 4);
      assert.deepEqual(buf.slice(sField.offset/4,sField.offset/4+16),node.material.uniforms.survey.value);
    }
  }
});
