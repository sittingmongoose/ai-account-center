import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { writesDepth } from '../../ios-app/Renderer/programs.js';
import { defaults } from '../hologram/projection.js';
import { canvasAttributes, createWorld } from '../hologram/stage.js';
import { polar, turn } from '../hologram/worlds/basalt.js';
import { caldera } from '../hologram/worlds/caldera.js';
import { crownVertex } from '../hologram/worlds/lagoon-crown.js';
import { sceneDepth, volcanoPlume } from '../hologram/worlds/volcano-plume.js';
import { exhibit } from './browser/optics/samples.js';
import { functionSource, program } from './glsl-float.mjs';

const size = { width: 669, height: 951, top: 60, bottom: 864, bufferWidth: 669, bufferHeight: 951 };
function crownLift() {
  const from = crownVertex.indexOf('vec3 p=position;'), to = crownVertex.indexOf('detail=joint;');
  assert.ok(from > 0 && to > from, 'the springs vertex shader keeps its displacement block');
  return program([`vec3 lift(vec3 position,vec4 joint,vec3 rise){${crownVertex.slice(from,to)}return p;}`]);
}

function cove(frames, inspect = true) {
  let scene, passes;
  const stage = createWorld({
    init: root => { scene = root; },
    textures: { acquire: () => null, dispose: () => {} },
    measure: () => size,
    label: (text, width, height) => new THREE.Mesh(new THREE.PlaneGeometry(width, height), new THREE.MeshBasicMaterial({ map: new THREE.Texture() })),
    begin: (_, list) => { passes = list; }, draw: () => {}, reflect: () => {}, present: () => {}, dispose: () => {},
  });
  stage.resize();
  const chart = exhibit('ring');
  stage.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
  const angle = 125.83;
  const config = { ...defaults, mode: 'duo', widthMm: 110.93, heightMm: 157.72, auto: true, bendRadius: 3.1*360/(Math.PI*(180-angle)),
    tabletop: true, hinge: .5, stripMm: 0, angle, eyeX: 0, eyeY: 400, eyeZ: 450 };
  for (let i = 1; i <= frames; i++) stage.frame(config, undefined, Math.min(1, i/30), 7.8+i/60, true, 16, { angle: 0, inspect });
  scene.updateMatrixWorld(true);
  return { stage, scene, camera: passes[0].camera };
}

function ending(mesh, camera) {
  const modelView = new THREE.Matrix4().multiplyMatrices(camera.matrixWorldInverse, mesh.matrixWorld);
  const run = program([functionSource(mesh.material.fragmentShader, 'surfaceEnd')], {
    projectionMatrix: { mat: [...camera.projectionMatrix.elements] }, modelViewMatrix: { mat: [...modelView.elements] },
  });
  const { low, span } = mesh.material.uniforms;
  const box = new THREE.Box3(low.value.clone(), low.value.clone().add(span.value));
  const eye = mesh.worldToLocal(camera.getWorldPosition(new THREE.Vector3()));
  const depthOf = local => (mesh.localToWorld(local.clone()).project(camera).z+1)/2;
  const aim = local => {
    const ray = local.clone().sub(eye).normalize(), start = new THREE.Ray(eye, ray).intersectBox(box, new THREE.Vector3());
    return start && { start, ray, reach: local.distanceTo(start) };
  };
  const end = (start, ray, depth) => run.call('surfaceEnd', [start.toArray(), ray.toArray(), depth]);
  const resolution = (start, ray, depth) => Math.abs(end(start, ray, depth+2**-24)-end(start, ray, depth-2**-24))/2;
  const near = (stop, reach, start, ray, depth) => Math.abs(stop-reach) <= 4*resolution(start, ray, depth)+1e-4;
  return { box, eye, depthOf, aim, end, resolution, near };
}

const plumes = ['Eastern steam', 'Western steam', 'Eruption column'];

test('Crater Cove close-up lowers the dial into dense Eastern steam', t => {
  const { stage, scene } = cove(120);
  t.after(() => stage.dispose());
  const rock = scene.getObjectByName('Caldera'), steam = scene.getObjectByName('Eastern steam');
  const { shape, low } = steam.material.uniforms;
  const { data, width, height, depth } = shape.value.image;
  const density = p => {
    const [x, y, z] = p.clone().sub(low.value).floor().toArray();
    return x>=0 && y>=0 && z>=0 && x<width && y<height && z<depth ? data[(z*height+y)*width+x]/255 : 0;
  };
  const toSteam = steam.matrixWorld.clone().invert().multiply(rock.matrixWorld);
  const position = rock.geometry.attributes.position;
  const masses = Array.from({ length: position.count }, (_, i) => density(new THREE.Vector3().fromBufferAttribute(position, i).applyMatrix4(toSteam))).filter(m => m>=.034);
  assert.ok(masses.length > 100, `dial vertices inside visible steam: ${masses.length}`);
  assert.ok(Math.max(...masses) > .9, `the steam is dense where the dial sits: ${Math.max(...masses)}`);
});

test('a real camera ray ends at the depth the dial rim writes, and a ray above the rim keeps its march', t => {
  const { stage, scene, camera } = cove(120);
  t.after(() => stage.dispose());
  const rock = scene.getObjectByName('Caldera'), steam = scene.getObjectByName('Eastern steam');
  const { aim, depthOf, end, near } = ending(steam, camera);
  const toSteam = steam.matrixWorld.clone().invert().multiply(rock.matrixWorld);
  const position = rock.geometry.attributes.position;
  const eyeWorld = camera.getWorldPosition(new THREE.Vector3());
  let rim, far = -Infinity;
  for (let i = 0; i < position.count; i++) {
    const p = new THREE.Vector3().fromBufferAttribute(position, i);
    if (p.y < 4.1) continue;
    const d = p.clone().applyMatrix4(rock.matrixWorld).distanceTo(eyeWorld);
    if (d > far) { far = d; rim = p; }
  }
  const local = rim.clone().applyMatrix4(toSteam), onRim = aim(local);
  assert.ok(onRim, 'the ray to the far rim enters the steam box');
  const stop = end(onRim.start, onRim.ray, depthOf(local));
  assert.ok(near(stop, onRim.reach, onRim.start, onRim.ray, depthOf(local)), `ray to the far rim stops at ${stop}, rim at ${onRim.reach}`);
  const above = aim(rim.clone().setY(7).applyMatrix4(toSteam));
  const chord = steam.material.uniforms.span.value.length();
  assert.ok(end(above.start, above.ray, 1) > chord, 'cleared depth above the rim never shortens the march');
});

test('the march ends at any drawn surface point for steep and grazing rays, before its start when the surface is in front', t => {
  const { stage, scene, camera } = cove(120);
  t.after(() => stage.dispose());
  const steam = scene.getObjectByName('Eastern steam');
  const { box, aim, depthOf, end, near } = ending(steam, camera);
  const toSteam = steam.matrixWorld.clone().invert();
  let checked = 0, grazing = 0, hidden = 0;
  for (const name of ['Caldera', 'Basalt springs']) {
    const surface = scene.getObjectByName(name), position = surface.geometry.attributes.position;
    const normals = surface.geometry.clone();
    normals.computeVertexNormals();
    const normal = normals.attributes.normal, normalMatrix = new THREE.Matrix3().getNormalMatrix(surface.matrixWorld);
    for (let i = 0; i < position.count; i++) {
      const world = new THREE.Vector3().fromBufferAttribute(position, i).applyMatrix4(surface.matrixWorld);
      const local = world.clone().applyMatrix4(toSteam);
      if (!box.containsPoint(local)) continue;
      const hit = aim(local);
      if (!hit) continue;
      const facing = Math.abs(new THREE.Vector3().fromBufferAttribute(normal, i).applyMatrix3(normalMatrix).normalize()
        .dot(world.clone().sub(camera.getWorldPosition(new THREE.Vector3())).normalize()));
      if (facing < .05) grazing++;
      const stop = end(hit.start, hit.ray, depthOf(local));
      assert.ok(near(stop, hit.reach, hit.start, hit.ray, depthOf(local)), `${name} vertex ${i}: stop ${stop}, surface ${hit.reach}`);
      const behind = hit.start.clone().addScaledVector(hit.ray, .5);
      const inFront = local.clone().addScaledVector(hit.ray, -.25);
      if (box.containsPoint(behind) && hit.reach < .5) {
        assert.ok(end(behind, hit.ray, depthOf(local)) < 0, `${name} vertex ${i}: a march starting behind the surface ends before it starts`);
        hidden++;
      }
      assert.ok(end(inFront, hit.ray, depthOf(local)) > 0, `${name} vertex ${i}: a march starting in front reaches the surface`);
      checked++;
    }
  }
  t.diagnostic(`surface points ${checked}, grazing ${grazing}, hidden ${hidden}`);
  assert.ok(checked > 250 && grazing > 0 && hidden > 0, `surface points checked ${checked}, grazing ${grazing}, hidden ${hidden}`);
});

test('a march starting just in front of a surface stops at it, and one just behind marches nothing, within the depth resolution', t => {
  const { stage, scene, camera } = cove(120);
  t.after(() => stage.dispose());
  const steam = scene.getObjectByName('Eastern steam'), rock = scene.getObjectByName('Caldera');
  const { box, aim, depthOf, end, resolution: steps } = ending(steam, camera);
  const toSteam = steam.matrixWorld.clone().invert().multiply(rock.matrixWorld), position = rock.geometry.attributes.position;
  let top, best = -Infinity;
  for (let i = 0; i < position.count; i++) {
    const p = new THREE.Vector3().fromBufferAttribute(position, i);
    const local = p.clone().applyMatrix4(toSteam);
    if (p.y > best && box.containsPoint(local) && aim(local)) { best = p.y; top = local; }
  }
  assert.ok(best > 4.1, `the dial top lies in the steam: ${best}`);
  const hit = aim(top), depth = depthOf(top), resolution = 4*steps(hit.start, hit.ray, depth);
  for (const gap of [1e-3, .05, 1]) {
    for (const side of [1, -1]) {
      const start = top.clone().addScaledVector(hit.ray, -side*gap);
      const stop = end(start, hit.ray, depth);
      assert.ok(Math.abs(stop-side*gap) <= resolution+1e-5, `gap ${side*gap}: stop ${stop}, resolution ${resolution}`);
      if (gap > resolution) assert.equal(Math.sign(stop), side);
    }
  }
  assert.ok(resolution < .2, `depth resolution at the dial top: ${resolution}`);
});

test('a march that starts at or behind the drawn surface takes no sample, and a visible span keeps every sample from its start to its end', t => {
  const { stage, scene, camera } = cove(120);
  t.after(() => stage.dispose());
  const steam = scene.getObjectByName('Eastern steam'), rock = scene.getObjectByName('Caldera');
  const { box, aim, depthOf, end, resolution } = ending(steam, camera);
  const march = program([functionSource(steam.material.fragmentShader, 'marchRange')], { STEPS: 20 });
  const range = (t0, t1, stride, s0) => march.call('marchRange', [t0, t1, stride, s0]);
  const toSteam = steam.matrixWorld.clone().invert().multiply(rock.matrixWorld), position = rock.geometry.attributes.position;
  let top, best = -Infinity;
  for (let i = 0; i < position.count; i++) {
    const p = new THREE.Vector3().fromBufferAttribute(position, i);
    const local = p.clone().applyMatrix4(toSteam);
    if (p.y > best && box.containsPoint(local) && aim(local)) { best = p.y; top = local; }
  }
  const hit = aim(top), depth = depthOf(top);
  const corner = new THREE.Vector3(hit.ray.x > 0 ? box.max.x : box.min.x, hit.ray.y > 0 ? box.max.y : box.min.y, hit.ray.z > 0 ? box.max.z : box.min.z);
  const chord = Math.min(...['x', 'y', 'z'].map(axis => Math.abs((corner[axis]-hit.start[axis])/(Math.abs(hit.ray[axis]) > 1e-6 ? hit.ray[axis] : 1e-6))));
  assert.ok(best > 4.1 && chord > hit.reach, `the dial top ${best} lies inside the march chord ${chord}`);
  const stride = chord/20;
  let behind = 0;
  for (const s0 of [.257, .5, .743]) {
    for (const gap of [1e-3, .05, 1, stride]) {
      const start = top.clone().addScaledVector(hit.ray, gap);
      if (!box.containsPoint(start)) continue;
      const t1 = end(start, hit.ray, depth);
      if (gap > 4*resolution(start, hit.ray, depth)) assert.ok(t1 < 0, `a start ${gap} behind the dial ends before it starts: ${t1}`);
      const [i0, i1] = range(0, t1, stride, s0);
      assert.ok(i0 >= i1, `start ${gap} behind the dial, s0 ${s0}: samples ${i0}..${i1}`);
      behind++;
    }
    for (const n of [0, 7, 19]) {
      const at = (n+s0)*stride;
      for (const t1 of [at, at-1e-4*stride]) {
        const [i0, i1] = range(at, t1, stride, s0);
        assert.ok(i0 >= i1, `a start at sample ${n} with the surface ${at-t1} in front takes no sample, got ${i0}..${i1}`);
      }
    }
    const expected = (t0, t1) => {
      const kept = [];
      for (let k = 0; k < 20; k++) {
        const at = (k+s0)*stride;
        if (at >= t0-1e-3*stride && at <= t1+1e-3*stride) kept.push(k);
      }
      return kept.length ? [kept[0], kept.at(-1)+1] : null;
    };
    for (const [t0, t1] of [[0, chord], [0, hit.reach], [hit.reach*.5, hit.reach], [s0*stride, (s0+1)*stride], [(3+s0)*stride, (3+s0)*stride+1e-4*stride]]) {
      const [i0, i1] = range(t0, t1, stride, s0);
      assert.deepEqual([i0, i1], expected(t0, t1), `span ${t0}..${t1}, s0 ${s0}`);
    }
  }
  assert.ok(behind >= 9, `starts behind the dial: ${behind}`);
});

test('steam never marches past the rendered springs ring, the dial or the Leading edge at the tabletop pose and the close-up', t => {
  let leaks = 0, rays = 0, open = 0;
  for (const [frames, inspect] of [[60, false], [120, true]]) {
    const { stage, scene, camera } = cove(frames, inspect);
    t.after(() => stage.dispose());
    const springs = scene.getObjectByName('Basalt springs'), { rise } = springs.material.uniforms;
    const position = springs.geometry.attributes.position, joint = springs.geometry.attributes.joint, lift = crownLift();
    const lifted = new THREE.BufferGeometry().setIndex(springs.geometry.index);
    lifted.setAttribute('position', new THREE.Float32BufferAttribute(Array.from({ length: position.count }, (_, i) => lift.call('lift', [
      [position.getX(i), position.getY(i), position.getZ(i)], [joint.getX(i), joint.getY(i), joint.getZ(i), joint.getW(i)], rise.value.toArray()])).flat(), 3));
    const solids = [new THREE.Mesh(lifted, springs.material), scene.getObjectByName('Caldera'), scene.getObjectByName('Leading edge')];
    solids[0].matrixWorld.copy(springs.matrixWorld);
    const caster = new THREE.Raycaster(), eyeWorld = camera.getWorldPosition(new THREE.Vector3());
    for (const name of ['Eastern steam', 'Western steam']) {
      const steam = scene.getObjectByName(name);
      const { box, eye, depthOf, end, resolution } = ending(steam, camera);
      const toSteam = steam.matrixWorld.clone().invert();
      for (const target of solids) {
        const position = target.geometry.attributes.position;
        for (let i = 0; i < position.count; i++) {
          const world = new THREE.Vector3().fromBufferAttribute(position, i).applyMatrix4(target.matrixWorld);
          if (!box.containsPoint(world.clone().applyMatrix4(toSteam))) continue;
          caster.set(eyeWorld, world.clone().sub(eyeWorld).normalize());
          const first = solids.flatMap(solid => caster.intersectObject(solid, false)).sort((a, b) => a.distance-b.distance)[0];
          if (!first) continue;
          const local = first.point.clone().applyMatrix4(toSteam);
          const ray = local.clone().sub(eye).normalize();
          const start = new THREE.Ray(eye, ray).intersectBox(box, new THREE.Vector3());
          if (!start || !box.containsPoint(local)) continue;
          rays++;
          const far = new THREE.Vector3(ray.x > 0 ? box.max.x : box.min.x, ray.y > 0 ? box.max.y : box.min.y, ray.z > 0 ? box.max.z : box.min.z);
          const chord = Math.min(...['x', 'y', 'z'].map(axis => Math.abs((far[axis]-start[axis])/(Math.abs(ray[axis]) > 1e-6 ? ray[axis] : 1e-6))));
          const stride = chord/20, reach = local.distanceTo(start), depth = depthOf(local), t1 = Math.min(chord, end(start, ray, depth));
          const slack = 4*resolution(start, ray, depth)+1e-3*stride+1e-4;
          if (chord > reach+slack) open++;
          for (const s0 of [.257, .743]) {
            const last = Math.min(19, Math.floor(t1/stride-s0+1e-3));
            if (last >= 0 && (s0+last)*stride > reach+slack) leaks++;
          }
        }
      }
    }
  }
  t.diagnostic(`rays ${rays}, box runs past the solid on ${open}, leaks ${leaks}`);
  assert.ok(rays > 250, `rays into the steam that meet a solid: ${rays}`);
  assert.ok(open > rays/2, `without a depth end the steam box runs past the solid on ${open} of ${rays} rays`);
  assert.equal(leaks, 0, `march samples beyond the first solid: ${leaks} of ${rays}`);
});

test('every surface drawn before the plume either writes depth or cannot hold plume behind it', t => {
  for (const [frames, inspect] of [[60, false], [120, true]]) {
    const { stage, scene } = cove(frames, inspect);
    t.after(() => stage.dispose());
    const drawn = [];
    scene.traverseVisible(node => { if ((node.isMesh || node.isPoints || node.isLine) && node.material.visible) drawn.push(node); });
    const readers = drawn.filter(node => node.material.uniforms?.sceneDepth);
    assert.deepEqual(readers.map(node => node.name).sort(), [...plumes].sort());
    const first = Math.min(...readers.map(node => node.renderOrder)), last = Math.max(...readers.map(node => node.renderOrder));
    const between = drawn.filter(node => node.material.transparent && node.renderOrder >= first && node.renderOrder <= last && !readers.includes(node));
    assert.deepEqual(between.filter(node => writesDepth(node.material)).map(node => node.name), [], 'no depth writer between the plume draws');
    const silent = drawn.filter(node => (!node.material.transparent || node.renderOrder < first) && !writesDepth(node.material));
    const overlays = silent.filter(node => !node.material.depthTest);
    const backdrop = silent.filter(node => node.material.depthTest && /gl_Position\s*=\s*p\.xyww/.test(node.material.vertexShader ?? ''));
    const underwater = silent.filter(node => ['Cove surface', 'Spotted eagle ray shadow'].includes(node.name));
    assert.deepEqual(silent.filter(node => !overlays.includes(node) && !backdrop.includes(node) && !underwater.includes(node)).map(node => node.name), []);
    assert.equal(backdrop.length, 1, 'the sky sits on the far plane');
    assert.equal(underwater.length, 2);
    const water = scene.getObjectByName('Cove surface'), toWater = water.matrixWorld.clone().invert();
    for (const name of ['Eastern steam', 'Western steam']) {
      const steam = scene.getObjectByName(name), { low, span } = steam.material.uniforms;
      for (const [x, z] of [[0, 0], [1, 0], [0, 1], [1, 1]]) {
        const floor = new THREE.Vector3(low.value.x+x*span.value.x, 0, low.value.z+z*span.value.z).applyMatrix4(steam.matrixWorld).applyMatrix4(toWater);
        assert.ok(Math.abs(floor.y) < 1e-4, `${name} floor sits on the water rest level: ${floor.y}`);
      }
      assert.match(steam.material.fragmentShader, /smoothstep\(0\.,2\.,edge\)/, 'steam fades in from its floor');
    }
  }
});

test('the steam and the eruption column end at the scene depth from one shared copy that only the browser renderer runs', () => {
  const root = new THREE.Group(), cleanup = [];
  volcanoPlume({ root, release: fn => cleanup.push(fn) }, {});
  const meshes = plumes.map(name => root.getObjectByName(name));
  const [east, west, column] = meshes.map(mesh => mesh.material);
  assert.equal(west.fragmentShader, east.fragmentShader);
  for (const material of [east, column]) {
    const shader = material.fragmentShader;
    const bound = shader.indexOf('t1 = min(t1,min(min(f2.x,f2.y),min(f2.z,f2.w)));');
    const depth = shader.indexOf('t1 = min(t1,surfaceEnd(entry,ray,texelFetch(sceneDepth,ivec2(gl_FragCoord.xy),0).r));');
    assert.ok(bound > 0 && depth > bound && depth < shader.indexOf('int i0'), 'the depth end follows the box bounds and precedes the march');
    assert.equal(shader.match(/\bsceneDepth\b/g).length, 2, 'declared once and read once at the fragment');
  }
  for (const mesh of meshes) {
    assert.equal(mesh.material.uniforms.sceneDepth, east.uniforms.sceneDepth, 'one shared depth uniform');
    assert.equal(mesh.material.onBeforeRender, east.onBeforeRender);
    assert.equal(mesh.onBeforeRender, THREE.Object3D.prototype.onBeforeRender, 'native packets keep static plume draws');
  }
  assert.ok(east.uniforms.sceneDepth.value.isExternalTexture);
  cleanup.forEach(fn => fn());
});

function dial(values, t = 1) {
  const root = new THREE.Group(), frames = [];
  const items = values.map((value, i) => ({ id: String(i), value, state: 'measured', text: String(value) }));
  caldera({
    root, phase: { enabled: true }, selected: '0', exhibit: { items, max: 100 }, style: 'cinematic',
    color: () => '#5031ef', release: () => {}, prepareView() {}, animate: fn => frames.push(fn), tick: () => {}, pick: () => {},
    label: (text, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h)),
  });
  const frame = time => {
    frames.forEach(fn => fn(time));
    root.updateMatrixWorld(true);
  };
  frame(t);
  return { root, frame };
}

function depthEnd() {
  const plume = new THREE.Group(), cleanup = [];
  volcanoPlume({ root: plume, release: fn => cleanup.push(fn) }, {});
  const surfaceEnd = functionSource(plume.getObjectByName('Eastern steam').material.fragmentShader, 'surfaceEnd');
  cleanup.forEach(fn => fn());
  return ({ root }, origin, direction, far) => {
    const writers = [];
    root.traverseVisible(node => { if (node.isMesh && node.material.visible && writesDepth(node.material)) writers.push(node); });
    const camera = new THREE.PerspectiveCamera(20, 1, .05, 1000);
    camera.position.copy(origin).addScaledVector(direction, -2);
    camera.lookAt(origin.clone().add(direction));
    camera.updateMatrixWorld(true);
    const first = new THREE.Raycaster(camera.position.clone(), direction).intersectObjects(writers, false)[0];
    const depth = first ? (first.point.clone().project(camera).z+1)/2 : 1;
    const run = program([surfaceEnd], {
      projectionMatrix: { mat: [...camera.projectionMatrix.elements] }, modelViewMatrix: { mat: [...camera.matrixWorldInverse.elements] },
    });
    return Math.min(far, run.call('surfaceEnd', [origin.toArray(), direction.toArray(), depth]));
  };
}

test('steam ends at the dial depth only where a lane is drawn: the empty quadrant of a partial lane, the undrawn sweep and the space above a lane end keep their march; drawn lanes, the finished sweep and the drawn faces at both lane ends stop it', t => {
  const end = depthEnd(), down = new THREE.Vector3(0, -1, 0);
  const from = (a, r) => new THREE.Vector3(...polar(a, r, 12));
  let drawn = 0, open = 0;
  const around = (state, radii, until, name) => {
    for (let k = 1; k < 128; k++) {
      const a = k/128*turn;
      if (Math.abs(a-until) < turn/256) continue;
      for (const r of radii) {
        const stop = end(state, from(a, r), down, 30);
        if (a < until) {
          assert.ok(stop < 9, `${name} is drawn at ${k}/128 turn, radius ${r}: the march ends at ${stop}`);
          drawn++;
        } else {
          assert.equal(stop, 30, `${name} is empty at ${k}/128 turn, radius ${r}`);
          open++;
        }
      }
    }
  };
  const sparse = dial([100, 57]);
  assert.ok(end(sparse, from(.3*turn, 19), down, 30) < 9, 'inside lane 1');
  assert.equal(end(sparse, from(.75*turn, 19), down, 30), 30, 'lane 1 is empty at 270 degrees');
  assert.ok(end(sparse, from(.75*turn, 15), down, 30) < 9, 'lane 0 covers 270 degrees');
  around(sparse, [18.3, 19.3, 20.3], .57*turn, 'lane 1');
  around(sparse, [13.8, 14.8, 15.8], turn, 'lane 0');
  const sweeping = dial([100], .31);
  assert.ok(end(sweeping, from(.2*turn, 17), down, 30) < 9, 'drawn half of the sweep');
  assert.equal(end(sweeping, from(.7*turn, 17), down, 30), 30, 'undrawn half of the sweep');
  around(sweeping, [14, 17, 20], .5*turn, 'the half sweep');
  sweeping.frame(1);
  assert.ok(end(sweeping, from(.7*turn, 17), down, 30) < 9, 'the finished sweep');
  around(sweeping, [14, 17, 20], turn, 'the finished sweep');
  const strips = Math.ceil(turn*64), closing = dial([100], .62*(1-1/(2*strips)));
  assert.ok(end(closing, from(turn*(1-3/(4*strips)), 17), down, 30) < 9, 'the drawn part of the last strip');
  assert.equal(end(closing, from(turn*(1-1/(4*strips)), 17), down, 30), 30, 'the undrawn end of the last strip');
  const partial = dial([57], .62*.3), lane = .57*turn;
  const across = new THREE.Vector3(-Math.cos(lane), 0, -Math.sin(lane)), beside = new THREE.Vector3(...polar(lane, 17, 2)).addScaledVector(across, -5);
  const onward = new THREE.Vector3(1, 0, 0), before = new THREE.Vector3(...polar(0, 17, 2)).addScaledVector(onward, -5);
  assert.ok(Math.abs(end(partial, before, onward, 30)-5) < 1e-3, 'the drawn cut face at the lane start');
  assert.equal(end(partial, beside, across, 30), 30, 'the cut face at the lane end is not drawn yet');
  partial.frame(1);
  assert.ok(Math.abs(end(partial, beside, across, 30)-5) < 1e-3, 'the drawn cut face at the lane end');
  for (const [side, origin, direction] of [['start', before, onward], ['end', beside, across]]) {
    for (let k = 0; k < 10; k++) {
      const y = -.6+.5*k, stop = end(partial, origin.clone().setY(y), direction, 30);
      assert.ok(Math.abs(stop-5) < 1e-3, `the drawn cut face at the lane ${side} is solid at height ${y.toFixed(2)}: the march ends at ${stop}`);
    }
  }
  assert.equal(end(partial, beside.clone().setY(6), across, 30), 30, 'above the drawn cut face');
  assert.ok(end(dial([100]), from(-.0002, 17), down, 30) < 9, 'a full turn has no wedge');
  assert.equal(end(dial([99.99]), from(turn*(1-.00005), 17), down, 30), 30, 'just short of a full turn keeps its wedge');
  t.diagnostic(`drawn probes ${drawn}, open probes ${open}`);
  assert.ok(drawn > 1000 && open > 300, `probes drawn ${drawn}, open ${open}`);
});

const depthImages = {
  DEPTH_COMPONENT16: { depth: 16, stencil: 0 }, DEPTH_COMPONENT24: { depth: 24, stencil: 0 }, DEPTH24_STENCIL8: { depth: 24, stencil: 8 },
  DEPTH_COMPONENT32F: { depth: 32, stencil: 0, float: true }, DEPTH32F_STENCIL8: { depth: 32, stencil: 8, float: true },
};
const backbuffers = {
  chromium: ({ depth, stencil }) => depth || stencil ? ['DEPTH24_STENCIL8'] : [],
  gecko: ({ depth, stencil }) => depth && stencil ? ['DEPTH24_STENCIL8'] : depth ? ['DEPTH_COMPONENT16', 'DEPTH24_STENCIL8'] : [],
};
const productCanvas = { depth: true, ...canvasAttributes };
function fakeGl({ images = () => 'DEPTH_COMPONENT24', canvas = productCanvas, browser = 'chromium' } = {}) {
  const calls = [], errors = [], storage = new Map(), attached = new Map();
  let next = 0;
  const gl = {
    DRAW_FRAMEBUFFER: 0x8ca9, READ_FRAMEBUFFER: 0x8ca8, DRAW_FRAMEBUFFER_BINDING: 0x8ca6, READ_FRAMEBUFFER_BINDING: 0x8caa,
    BACK: 0x405, DEPTH: 0x1801, STENCIL: 0x1802, DEPTH_ATTACHMENT: 0x8d00, STENCIL_ATTACHMENT: 0x8d20, DEPTH_STENCIL_ATTACHMENT: 0x821a,
    TEXTURE_2D: 0xde1, NEAREST: 0x2600, TEXTURE_MIN_FILTER: 0x2801, TEXTURE_MAG_FILTER: 0x2800, DEPTH_BUFFER_BIT: 0x100,
    NONE: 0, FLOAT: 0x1406, UNSIGNED_INT: 0x1405, UNSIGNED_NORMALIZED: 0x8c17, TEXTURE: 0x1702, FRAMEBUFFER_DEFAULT: 0x8218,
    INVALID_ENUM: 0x500, INVALID_OPERATION: 0x502,
    FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: 0x8cd0, FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE: 0x8216, FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE: 0x8217,
    FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE: 0x8211,
    DEPTH_COMPONENT16: 0x81a5, DEPTH_COMPONENT24: 0x81a6, DEPTH_COMPONENT32F: 0x8cac, DEPTH24_STENCIL8: 0x88f0, DEPTH32F_STENCIL8: 0x8cad,
    drawingBufferWidth: 640, drawingBufferHeight: 480, texture: null,
    bound: { [0x8ca9]: null, [0x8ca8]: null },
    getParameter(name) { return name === this.DRAW_FRAMEBUFFER_BINDING ? this.bound[this.DRAW_FRAMEBUFFER] : this.bound[this.READ_FRAMEBUFFER]; },
    getFramebufferAttachmentParameter(target, point, name) {
      const framebuffer = this.bound[target];
      calls.push(['query', framebuffer, point, name]);
      const fail = error => { errors.push(error); return null; };
      const backbuffer = framebuffer === null;
      if (![...backbuffer ? [this.BACK, this.DEPTH, this.STENCIL] : [this.DEPTH_ATTACHMENT, this.STENCIL_ATTACHMENT, this.DEPTH_STENCIL_ATTACHMENT]].includes(point)) return fail(this.INVALID_ENUM);
      const image = backbuffer ? { depth: point === this.DEPTH ? 24 : 0, stencil: point === this.STENCIL ? 8 : 0 } : depthImages[images(framebuffer)];
      const present = backbuffer ? point === this.BACK || (point === this.DEPTH ? canvas.depth : canvas.stencil) : point !== this.STENCIL_ATTACHMENT || image.stencil > 0;
      if (name === this.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE) return present ? backbuffer ? this.FRAMEBUFFER_DEFAULT : this.TEXTURE : this.NONE;
      if (!present) return fail(this.INVALID_OPERATION);
      if (name === this.FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE) return image.depth;
      if (name === this.FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE) return image.stencil;
      if (name === this.FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE) return point === this.STENCIL ? this.UNSIGNED_INT : image.float ? this.FLOAT : this.UNSIGNED_NORMALIZED;
      return fail(this.INVALID_ENUM);
    },
    createTexture: () => ({ texture: ++next }), createFramebuffer: () => ({ framebuffer: ++next }),
    deleteTexture: texture => calls.push(['deleteTexture', texture]), deleteFramebuffer: framebuffer => calls.push(['deleteFramebuffer', framebuffer]),
    texParameteri: (...args) => calls.push(['texParameteri', ...args]),
    texStorage2D(...args) { calls.push(['texStorage2D', ...args]); storage.set(this.texture, args[2]); },
    framebufferTexture2D(...args) {
      calls.push(['framebufferTexture2D', ...args]);
      const [target, point, , texture] = args, framebuffer = this.bound[target];
      if (texture) attached.set(framebuffer, texture);
      else if (point === this.DEPTH_STENCIL_ATTACHMENT) attached.delete(framebuffer);
    },
    blitFramebuffer(...args) {
      const read = this.bound[this.READ_FRAMEBUFFER], draw = this.bound[this.DRAW_FRAMEBUFFER];
      if (args[8] & this.DEPTH_BUFFER_BIT) {
        const source = (read === null ? backbuffers[browser](canvas) : [images(read)]).map(format => this[format]);
        const copy = storage.get(attached.get(draw));
        if (!source.length || copy === undefined || source.some(format => format !== copy)) {
          errors.push(this.INVALID_OPERATION);
          return;
        }
      }
      calls.push(['blit', read, draw, ...args]);
    },
  };
  return { gl, calls, errors };
}
function fakeRenderer(gl, target = null) {
  return {
    info: { render: { frame: 1 } }, getContext: () => gl, getRenderTarget: () => target,
    state: {
      bindFramebuffer(where, framebuffer) { gl.bound[where] = framebuffer; },
      bindTexture(_, texture) { gl.texture = texture; }, unbindTexture() { gl.texture = null; },
    },
  };
}

test('the browser copies the drawn depth once per render call in the source format and restores the bindings', () => {
  const cleanup = [];
  const { uniform, read } = sceneDepth({ release: fn => cleanup.push(fn) });
  const { gl, calls, errors } = fakeGl();
  const scene = { framebuffer: 'scene' }, reading = { framebuffer: 'previous read' };
  gl.bound[gl.DRAW_FRAMEBUFFER] = scene;
  gl.bound[gl.READ_FRAMEBUFFER] = reading;
  const renderer = fakeRenderer(gl, { width: 320, height: 200 });
  read(renderer);
  read(renderer);
  read(renderer);
  const blits = () => calls.filter(call => call[0] === 'blit');
  assert.equal(blits().length, 1, 'one copy for the three plume draws of one render call');
  const [blit] = blits();
  assert.equal(blit[1], scene);
  assert.deepEqual(blit.slice(3), [0, 0, 320, 200, 0, 0, 320, 200, gl.DEPTH_BUFFER_BIT, gl.NEAREST]);
  assert.deepEqual(calls.find(call => call[0] === 'texStorage2D').slice(1), [gl.TEXTURE_2D, 1, gl.DEPTH_COMPONENT24, 320, 200]);
  for (const filter of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) {
    assert.ok(calls.some(call => call[0] === 'texParameteri' && call[2] === filter && call[3] === gl.NEAREST), 'depth textures are complete only with nearest filtering');
  }
  assert.equal(gl.bound[gl.DRAW_FRAMEBUFFER], scene);
  assert.equal(gl.bound[gl.READ_FRAMEBUFFER], reading);
  assert.equal(uniform.value.sourceTexture, calls.find(call => call[0] === 'framebufferTexture2D' && call[4])[4]);
  renderer.info.render.frame = 2;
  read(renderer);
  assert.equal(blits().length, 2, 'the next render call copies again');
  assert.equal(calls.filter(call => call[0] === 'texStorage2D').length, 1, 'same size and format reuse the copy');
  assert.equal(calls.filter(call => call[0] === 'query').length, 3, 'the source format is read once per framebuffer');
  renderer.getRenderTarget = () => ({ width: 640, height: 400 });
  renderer.info.render.frame = 3;
  const old = uniform.value.sourceTexture;
  read(renderer);
  assert.deepEqual(calls.filter(call => call[0] === 'texStorage2D').at(-1).slice(3), [gl.DEPTH_COMPONENT24, 640, 400]);
  assert.ok(calls.some(call => call[0] === 'deleteTexture' && call[1] === old), 'a resized copy frees the old one');
  let disposed = 0;
  uniform.value.addEventListener('dispose', () => disposed++);
  cleanup.forEach(fn => fn());
  assert.ok(calls.some(call => call[0] === 'deleteTexture' && call[1] === uniform.value.sourceTexture));
  assert.ok(calls.some(call => call[0] === 'deleteFramebuffer'));
  assert.equal(disposed, 1, 'release announces the copy to the stage once');
  assert.deepEqual(errors, []);
});

test('the browser copy takes the exact depth format of every WebGL 2 framebuffer and of the stencilled canvas in each browser', () => {
  const target = { framebuffer: 'target' };
  for (const [format, point] of [['DEPTH_COMPONENT16', 'DEPTH_ATTACHMENT'], ['DEPTH_COMPONENT24', 'DEPTH_ATTACHMENT'],
    ['DEPTH24_STENCIL8', 'DEPTH_STENCIL_ATTACHMENT'], ['DEPTH_COMPONENT32F', 'DEPTH_ATTACHMENT'], ['DEPTH32F_STENCIL8', 'DEPTH_STENCIL_ATTACHMENT']]) {
    const { read } = sceneDepth({ release: () => {} });
    const { gl, calls, errors } = fakeGl({ images: () => format });
    gl.bound[gl.DRAW_FRAMEBUFFER] = target;
    read(fakeRenderer(gl, { width: 640, height: 480 }));
    assert.deepEqual(errors, [], `${format} copies without a GL error`);
    assert.ok(calls.filter(call => call[0] === 'query').every(call => call[1] === target && [gl.DEPTH_ATTACHMENT, gl.STENCIL_ATTACHMENT].includes(call[2])), format);
    assert.deepEqual(calls.find(call => call[0] === 'texStorage2D').slice(3), [gl[format], 640, 480], format);
    assert.equal(calls.filter(call => call[0] === 'framebufferTexture2D' && call[4]).at(-1)[2], gl[point], point);
    assert.equal(calls.filter(call => call[0] === 'blit').length, 1, format);
  }
  for (const browser of Object.keys(backbuffers)) {
    const { read } = sceneDepth({ release: () => {} });
    const { gl, calls, errors } = fakeGl({ browser });
    read(fakeRenderer(gl));
    assert.deepEqual(errors, [], `${browser} copies the canvas depth without a GL error`);
    assert.ok(calls.filter(call => call[0] === 'query').every(call => call[1] === null && [gl.DEPTH, gl.STENCIL].includes(call[2])), 'the canvas is queried at DEPTH and STENCIL');
    assert.deepEqual(calls.find(call => call[0] === 'texStorage2D').slice(3), [gl.DEPTH24_STENCIL8, 640, 480], browser);
    assert.deepEqual(calls.find(call => call[0] === 'blit').slice(3, 11), [0, 0, 640, 480, 0, 0, 640, 480]);
  }
});

test('switching between framebuffers of different depth formats re-creates the copy at the matching attachment point', () => {
  const lens = { framebuffer: 'lens' };
  const { read } = sceneDepth({ release: () => {} });
  const { gl, calls, errors } = fakeGl({ images: () => 'DEPTH_COMPONENT24' });
  const renderer = fakeRenderer(gl);
  const attachments = () => calls.filter(call => call[0] === 'framebufferTexture2D').map(call => [call[2], call[4]]);
  const queries = () => calls.filter(call => call[0] === 'query');
  read(renderer);
  assert.deepEqual(errors, [], 'the canvas copy blits without a GL error');
  const canvasCopy = attachments().at(-1);
  assert.equal(canvasCopy[0], gl.DEPTH_STENCIL_ATTACHMENT);
  gl.bound[gl.DRAW_FRAMEBUFFER] = lens;
  renderer.getRenderTarget = () => ({ width: 640, height: 480 });
  renderer.info.render.frame = 2;
  read(renderer);
  assert.deepEqual(calls.filter(call => call[0] === 'texStorage2D').map(call => call[3]), [gl.DEPTH24_STENCIL8, gl.DEPTH_COMPONENT24]);
  const [detach, attach] = attachments().slice(-2);
  assert.deepEqual(detach, [gl.DEPTH_STENCIL_ATTACHMENT, null], 'the stencil half of the old copy is detached');
  assert.equal(attach[0], gl.DEPTH_ATTACHMENT);
  assert.ok(calls.some(call => call[0] === 'deleteTexture' && call[1] === canvasCopy[1]));
  assert.equal(calls.filter(call => call[0] === 'blit').at(-1)[1], lens);
  const queried = queries().length;
  assert.deepEqual([...new Set(queries().map(call => call[1]))], [null, lens]);
  gl.bound[gl.DRAW_FRAMEBUFFER] = null;
  renderer.getRenderTarget = () => null;
  renderer.info.render.frame = 3;
  read(renderer);
  assert.equal(calls.filter(call => call[0] === 'texStorage2D').at(-1)[3], gl.DEPTH24_STENCIL8);
  assert.equal(queries().length, queried, 'each framebuffer format is read once');
  assert.equal(calls.filter(call => call[0] === 'blit').length, 3);
  assert.deepEqual(errors, []);
});
