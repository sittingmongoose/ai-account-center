import { sameReadings } from './selection.js';
import { caption } from './inscription.js';
import * as THREE from 'three';
import { pigment, layoutBounds } from './layout.js';
import { lightScene } from './studio.js';
import { textureLibrary } from './worlds/textures.js';
import { firmament } from './worlds/firmament.js';
import { streetMirror } from './worlds/mirror.js';
import { optics } from './optics.js';
import { raster } from './raster.js';
import { beacon } from './beacon.js';
import { constellation, constellationFlight } from './constellation.js';
import { frameTimer } from './timing.js';
import { poseModel, focusTransition, poseSnapshot, manipulate } from './choreography.js';
import { coastInset, createProjection, landscapeScale } from './projection.js';
import { skyline } from './worlds/skyline.js';
import { alpine } from './worlds/alpine.js';
import { snowfall } from './worlds/snowfall.js';
import { prairie } from './worlds/prairie.js';
import { twister } from './worlds/twister.js';
import { volcanic } from './worlds/volcanic.js';
import { canyon } from './worlds/canyon.js';
import { harbor } from './worlds/harbor.js';
import { lighthouse } from './worlds/lighthouse.js';
import { inspection } from './inspection.js';
import { lanterns } from './worlds/lanterns.js';

const builders = {
  skyline,
  columns(kit) { prairie(kit); twister(kit); },
  ribbon(kit) { alpine(kit); snowfall(kit); },
  ring: volcanic, stack: canyon, beams: harbor, heat: lighthouse, deck: lanterns,
};

export function groups(exhibit) {
  const columns = new Map();
  for (const item of exhibit.items) {
    const key = exhibit.id === 'daily' ? item.at : item.id;
    if (!columns.has(key)) columns.set(key, []);
    columns.get(key).push(item);
  }
  return [...columns.values()];
}

export function pageOf(exhibit, selected) {
  const capacity = { stack: 9, deck: 5, columns: 5, skyline: 3 }[exhibit.kind];
  if (!capacity) return exhibit;
  const all = groups(exhibit);
  const index = all.findIndex(column => column.some(item => item.id === selected));
  const start = Math.floor(Math.max(index, 0) / capacity) * capacity;
  return { ...exhibit, items: all.slice(start, start + capacity).flat(), start };
}

export { pigment, layoutBounds } from './layout.js';

function destroy(root, finishes = [], shared) {
  const resources = new Set(finishes);
  root.traverse(node => {
    if (node.isInstancedMesh) resources.add(node);
    if (node.geometry) resources.add(node.geometry);
    if (node.shadow) resources.add(node.shadow);
    if (!node.material) return;
    for (const m of [node.material].flat()) {
      if (m === shared) continue;
      if (m.map) resources.add(m.map);
      resources.add(m);
    }
  });
  root.removeFromParent();
  for (const resource of resources) resource.dispose();
  root.clear();
}

function limits(root, kind, mode, lanternSpan) {
  const points = [];
  if (kind === 'ring') {
    for (const x of [-33,33]) points.push(new THREE.Vector3(x,5,26));
    points.push(new THREE.Vector3(0,68,-60),new THREE.Vector3(0,0,52));
    for (let i=0;i<24;i++) {
      const a=i*Math.PI/12;
      points.push(new THREE.Vector3(22.5*Math.sin(a),0,31.5+22.5*Math.cos(a)));
    }
    return points;
  }
  if (kind === 'heat') {
    if (mode==='day' || mode==='dial') {
      points.push(new THREE.Vector3(-5,40.3,17),new THREE.Vector3(-5,0,17));
      for (const side of [-1,1]) {
        points.push(new THREE.Vector3(35*side,1,23));
        if (mode==='dial') {
          points.push(new THREE.Vector3(34.2*side,2,38.8),new THREE.Vector3(33*side,3.5,41.3));
          points.push(new THREE.Vector3(9*side,0,57.9));
        } else {
          points.push(new THREE.Vector3(35.8*side,-.7,47.8),new THREE.Vector3(33*side,1.9,48.3));
          points.push(new THREE.Vector3(0,0,48));
        }
      }
    } else {
      for (const x of [-35.5,35.5]) for (const y of [0,39.7]) for (const z of [14,49]) points.push(new THREE.Vector3(x,y,z));
    }
    return points;
  }
  if (kind === 'skyline' || kind === 'columns') {
    const sky = kind === 'skyline';
    for (const x of sky ? [-37.2, 36.9] : [-31, 34]) {
      for (const y of [0, sky ? 42 : 39]) {
        for (const z of [12, sky ? 40 : 34]) points.push(new THREE.Vector3(x,y,z));
      }
    }
    return points;
  }
  for (const x of [-20,20]) for (const y of [0,20]) for (const z of [12,40]) points.push(new THREE.Vector3(x,y,z));
  if (kind === 'ribbon') {
    for (const x of [-35.5,35.5]) for (const z of [15,37]) points.push(new THREE.Vector3(x,41,z));
  }
  if (kind === 'deck' && lanternSpan) {
    const edge = lanternSpan / 2 + .6;
    for (const x of [-edge,edge]) for (const y of [4,34.8]) for (const z of [19,33]) points.push(new THREE.Vector3(x,y,z));
    return points;
  }
  root.updateMatrixWorld(true);
  root.traverseVisible(node => {
    if (!node.isMesh || node.userData.light) return;
    const object = node.isInstancedMesh ? node : node.geometry;
    if (!object.boundingBox) object.computeBoundingBox();
    const box = object.boundingBox;
    if (!box || box.isEmpty()) return;
    for (const x of [box.min.x, box.max.x]) {
      for (const y of [box.min.y, box.max.y]) {
        for (const z of [box.min.z, box.max.z]) points.push(new THREE.Vector3(x, y, z).applyMatrix4(node.matrixWorld));
      }
    }
  });
  return points;
}

export function assembly(exhibit, selected, finish, dark, label = caption, textures, vertexMotion = false) {
  const cinematic = finish === 'cinematic';
  const style = finish;
  const root = new THREE.Group();
  const expanded = new THREE.Group();
  expanded.visible = false;
  let arrange;
  root.position.set(0, 0, 26);
  const phase = { sweep: { value: 1 }, scale: { value: 1 }, time: { value: 0 }, enabled: true };
  const callbacks = [];
  const followers = [];
  const sightlines = [];
  const localViewer = new THREE.Vector3();
  const targets = new Map();
  const selections = [];
  const ticks = [];
  const details = [];
  const cleanup = [];
  const page = pageOf(exhibit, selected);
  const kit = {
    root, exhibit: page, selected, style, dark, label, phase, cinematic, textures, vertexMotion,
    color: (item, index) => pigment(item, index + (['columns','skyline'].includes(exhibit.kind) ? page.start : 0), dark, exhibit.kind),
    onSelection: fn => selections.push(fn),
    retire(node,shared) {
      node.traverse(part=>targets.delete(part));
      destroy(node,[],shared);
    },
    tick: fn => ticks.push(fn),
    detail: fn => details.push(fn),
    release: fn => cleanup.push(fn),
    animate: fn => callbacks.push(fn),
    follow: fn => followers.push(fn),
    prepareView: fn => sightlines.push(fn),
    pick: (node, item) => targets.set(node, item),
  };
  function dispose() {
    destroy(root);
    destroy(expanded);
    targets.clear();
    callbacks.length = selections.length = 0;
    followers.length = 0;
    sightlines.length = 0;
    ticks.length = details.length = 0;
    for (const fn of cleanup.splice(0)) fn();
  }
  try {
    const builder = builders[exhibit.id === 'models' && exhibit.kind === 'stack' ? 'beams' : exhibit.kind];
    if (!builder) throw new Error('Unregistered scene ' + exhibit.kind);
    builder(kit);
    for (const fn of ticks) fn(0);
    for (const fn of callbacks) fn(1);
    root.traverse(node => {
      if (node.isMesh && !node.userData.light && !node.userData.unlit && !node.material.transparent && !node.material.isMeshBasicMaterial) {
        node.castShadow = true;
        node.receiveShadow = true;
      }
    });
  } catch (error) {
    dispose();
    throw error;
  }
  function locate(projection, x, y) {
    const hit = projection.pick(x, y, expanded.visible ? [expanded, root] : [root]);
    for (let node = hit?.object; node; node = node.parent) {
      const target = targets.get(node);
      if (target) return { item: typeof target === 'function' ? target(hit) : target, point: hit.point };
    }
    return null;
  }
  return {
    root, expanded, phase, dark, cinematic, style, heatView: exhibit.heatView,
    kind: exhibit.id === 'models' ? 'beams' : exhibit.kind, points: limits(root, exhibit.kind,exhibit.heatView,kit.lanternSpan), mirror: kit.mirror, sky: kit.sky,
    liveShadows: !!kit.liveShadows,
    hours: kit.hours,
    retarget(chart,id) {
      if (!sameReadings(chart,exhibit)) return false;
      if (kit.hours) {
        if (!kit.hours.select(exhibit,id)) return false;
      } else {
        if (!selections.length || !page.items.some(item=>item.id===id)) return false;
        for (const choose of selections) choose(id);
      }
      if (arrange) {
        for (const child of [...expanded.children]) kit.retire(child);
        arrange = undefined;
      }
      kit.selected=id;
      return true;
    },
    tick() {
      for (const fn of ticks) fn(phase.time.value);
    },
    placed() {
      for (const fn of followers) fn();
    },
    frame(t) {
      for (const fn of callbacks) fn(t);
    },
    prepareView(eye,quality = 1,pixels = 1600) {
      for (const fn of details) fn(quality,pixels);
      if (!sightlines.length) return;
      root.worldToLocal(localViewer.copy(eye));
      for (const fn of sightlines) fn(localViewer);
    },
    unfold(spread, angle, eye, flight, progress) {
      expanded.visible = spread > 0;
      if (!expanded.visible) return;
      arrange ??= constellation({ ...kit, root: expanded, exhibit, color: (item, i) => pigment(item, i, dark, exhibit.kind) });
      arrange(spread, angle, eye, flight, progress);
    },
    locate,
    pick: (projection, x, y) => locate(projection, x, y)?.item ?? null,
    dispose,
  };
}

export function createStage(canvas, invalidate, failed) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'high-performance' });
  renderer.setClearColor(0x000000, 0);
  renderer.autoClear = false;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFShadowMap;
  renderer.shadowMap.autoUpdate = false;
  const textures = textureLibrary(invalidate, failed);
  const timer = frameTimer(renderer.getContext());
  let reflection, lens, mirror;
  return createWorld({
    textures, timer, label: caption,
    init(scene) {
      reflection = lightScene(scene, renderer);
      mirror = streetMirror(renderer);
      lens = optics(renderer);
    },
    measure(quality) {
      const bounds = layoutBounds(canvas);
      if (!bounds) return null;
      const pixels = raster(bounds.width, bounds.height, devicePixelRatio, globalThis.aacNativeHinge?.nativeScale, quality, !!lens);
      if (canvas.width !== pixels.outputWidth || canvas.height !== pixels.outputHeight)
        renderer.setSize(pixels.outputWidth, pixels.outputHeight, false);
      return { ...bounds, ...pixels };
    },
    begin(size, passes, dirty) {
      if (dirty) renderer.shadowMap.needsUpdate = true;
      renderer.setScissorTest(false);
      if (passes.length) lens?.begin(size.bufferWidth, size.bufferHeight, size.bufferWidth / size.width, size.outputWidth, size.outputHeight);
      renderer.clear();
      if (passes.length) renderer.setScissorTest(true);
    },
    reflect(scene, rig, viewer, quality) { mirror.render(scene, rig, viewer, quality); },
    draw(scene, pass) {
      if (lens) lens.region(pass);
      else {
        const { x, y, width, height } = pass;
        renderer.setViewport(x, y, width, height);
        renderer.setScissor(x, y, width, height);
      }
      renderer.render(scene, pass.camera);
    },
    present(passes, scale, strength, quality, display, cinematic) {
      const extended = !!lens && display?.active;
      lens?.present(passes, scale, strength, quality, extended ? display.limit : 0, cinematic);
      if (extended) {
        display.present();
        if (!display.visible) lens.standardRange();
      }
    },
    get supportsExtended() { return !!lens; },
    dispose() {
      reflection?.dispose();
      lens?.dispose();
      mirror?.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
    },
  });
}

export function createWorld(view) {
  const scene = new THREE.Scene();
  scene.matrixWorldAutoUpdate = false;
  const world = new THREE.Group();
  scene.add(world);
  const projection = createProjection();
  const illuminate = beacon(scene);
  const viewer = new THREE.Vector3();
  const localEye = new THREE.Vector3();
  let model, outgoing, size, progress, transition, disposed = false;
  const { textures, label, timer } = view;
  const sky = firmament(textures);
  scene.add(sky.group);
  const inspect = inspection();
  let flight, flightTime = 0, quality = 1, gpu, shadowTime;
  let pose = {}, departure;
  let direction = 1, start = 1, current = 0, cut = 0;
  const finishExit = () => {
    outgoing?.dispose();
    outgoing = departure = undefined;
  };
  function dispose() {
    if (disposed) return;
    disposed = true;
    finishExit();
    model?.dispose();
    sky.restore();
    destroy(scene);
    textures.dispose();
    timer?.dispose();
    view.dispose();
  }
  try {
    view.init(scene);
  } catch (error) {
    dispose();
    throw error;
  }

  function resize() {
    size = view.measure(quality);
  }

  function point(x, y) {
    return !inspect.progress && size && !outgoing && current > 0.15 ? model?.locate(projection, x * size.width, y * size.height) : null;
  }

  function frame(config, eye, t, clock = 0, effects = true, delta = 0, control = {}, display) {
    if (disposed || !size) return false;
    gpu = timer?.begin();
    try {
      return render(config, eye, t, clock, effects, delta, control, display);
    } finally {
      timer?.end();
    }
  }

  function render(config, eye, t, clock, effects, delta, control, display) {
    const exit = outgoing && t < cut ? departure : null;
    const state = exit ?? control;
    const angle = state.angle ?? 0;
    const lift = state.lift ?? 0;
    const remaining = exit ? 1 - THREE.MathUtils.smootherstep(t,0,cut) : 1;
    const spread = (state.spread ?? 0) * remaining;
    const wasClose = inspect.progress;
    const detail=exit ? exit.detail*remaining : inspect.advance(model,control.inspect && spread===0,delta) || 0;
    const location=exit ? exit.view : inspect.view;
    const focus = exit ? outgoing : model;
    const inset = coastInset(config, focus, angle, spread, detail);
    const scale = landscapeScale(config, focus, size, spread, detail, inset);
    const changed = detail>0 || wasClose>0 || angle !== pose.angle || lift !== pose.lift || spread !== pose.spread;
    pose = state;
    for (const rig of [model, outgoing]) {
      if (!rig) continue;
      if (rig.phase.enabled !== effects) progress = undefined;
      rig.phase.enabled = effects;
      rig.phase.folded = config.mode === 'duo';
      rig.phase.expanded = spread > .35;
      rig.phase.time.value = effects ? clock : 0;
    }
    let dirty = false;
    const advancing = progress !== t || world.scale.x !== scale || world.position.z !== -inset * scale;
    if (advancing || changed) {
      world.scale.setScalar(scale);
      world.position.z = -inset * scale;
      if (outgoing) {
        if (t >= cut) finishExit();
        else {
          outgoing.phase.scale.value = scale;
          poseModel(outgoing, start * (1 - t / cut), direction, true);
          if (start < 1) outgoing.stance.turn += (exit.turn - outgoing.stance.turn) * remaining;
          manipulate(outgoing, angle, lift, spread, config.mode === 'duo');
        }
      }
      if (model) {
        model.phase.scale.value = scale;
        model.root.visible = !outgoing;
        current = Math.max(0, (t - cut) / (1 - cut));
        if (model.root.visible) {
          if (advancing) poseModel(model, current, direction, false);
          manipulate(model, angle, lift, spread, config.mode === 'duo');
        }
      }
      progress = t;
      dirty = true;
    }
    if (transition) {
      if (!transition(delta)) transition = null;
      dirty = true;
    }
    const visible = outgoing ?? model;
    if (visible) visible.phase.closeup = detail;
    visible?.hours?.advance(delta);
    visible?.tick();
    if (detail>0 || wasClose>0) location?.place(detail,config.mode==='duo');
    sky.set(visible, clock, effects, config.mode === 'duo');
    if (visible?.liveShadows && effects && shadowTime !== clock) dirty = true;
    shadowTime = clock;
    const framing = visible && {
      detail, inspection: location, kind: visible.kind, heatView: visible.heatView, points: visible.points, top: size.top, bottom: size.bottom, spread,
      turn: visible.kind === 'ring' ? lift * 0.52
        : Math.min(1, Math.abs(Math.sin(angle * 0.5)) * 1.35 + lift),
    };
    const passes = projection.update({ ...size, config, eye, framing });
    view.begin(size, passes, dirty);
    if (!passes.length) return false;
    viewer.copy(passes[0].camera.position);
    localEye.copy(viewer).sub(world.position).divideScalar(scale);
    if (flight) {
      flightTime += delta;
      if (!spread || flightTime >= 485 || !effects) flight = null;
    }
    visible?.unfold(spread, angle, localEye, exit ? null : flight, flightTime / 485);
    if (dirty) scene.updateMatrixWorld(true);
    else {
      visible?.root.updateMatrixWorld(true);
      if (model?.expanded.visible) model.expanded.updateMatrixWorld(true);
    }
    if (visible) {
      visible.phase.passes = passes;
      visible.phase.config = config;
      visible.prepareView(viewer,quality,Math.min(size.bufferWidth,size.bufferHeight));
    }
    if (visible) visible.root.updateMatrixWorld();
    sky.anchor(visible);
    if (visible?.mirror) view.reflect(scene, visible, viewer, quality);
    const hover = control.pointer && point(control.pointer.x, control.pointer.y);
    illuminate(projection, size, scale, viewer, control, clock, hover, visible?.dark, inset);
    for (const pass of passes) view.draw(scene, pass);
    view.present(passes, scale, !effects ? 0 : visible?.dark ? 0.64 : 0.36, quality, display, visible?.cinematic);
    return true;
  }

  return {
    get supportsExtended() { return view.supportsExtended; },
    get changing() { return Boolean(transition || flight || inspect.changing || model?.hours?.changing); },
    get settled() { return !!model && current===1 && !outgoing && !this.changing; },
    get pagePose() {
      return model?.kind==='beams' && !inspect.progress && !outgoing && !this.changing
        ? {cut, direction, current} : null;
    },
    set pagePose(pose) {
      ({cut, direction, current}=pose);
      progress=undefined;
    },
    get inspected() { return inspect.progress; },
    set inspected(on) {
      if (on) inspect.advance(model,true,500);
      else if (inspect.progress) {
        inspect.reset();
        progress = undefined;
      }
    },
    get gpu() { return gpu; },
    get pixels() { return size && [size.bufferWidth, size.bufferHeight, size.outputWidth, size.outputHeight]; },
    resetTiming() { timer?.reset(); },
    resolution(value) {
      if (quality === value || disposed) return;
      quality = value;
      resize();
    },
    set(exhibit, selected, style, dark, reason, dir = 1) {
      if (reason === 'selection' && !outgoing && !inspect.progress && model && model.dark === dark && model.style === style) {
        const before = current === 1 && model.kind === 'deck' ? poseSnapshot(model) : null;
        const exchange = constellationFlight(model.expanded);
        if (model.retarget(exhibit,selected)) {
          flight = exchange;
          flightTime = 0;
          inspect.reset();
          transition = before ? focusTransition(before,model) : null;
          if (!model.hours) progress = undefined;
          return;
        }
      }
      const exchange = exhibit && ['exhibit', 'style'].includes(reason);
      if (exchange && model && !outgoing) {
        departure = { angle: pose.angle, lift: pose.lift, spread: pose.spread,
          turn: model.stance?.turn ?? 0, detail: inspect.progress, view: inspect.view };
      }
      if (reason!=='refresh') inspect.reset();
      const next = exhibit && assembly(exhibit, selected, style, dark, label, textures, view.vertexMotion);
      flight = reason === 'selection' && model?.expanded.visible ? constellationFlight(model.expanded) : null;
      flightTime = 0;
      transition = reason === 'selection' && current === 1 ? focusTransition(model, next) : null;
      if (exchange && model && !outgoing) {
        outgoing = model;
        start = current;
        direction = dir;
        cut = Math.min(0.22, 0.35 * start);
      } else {
        model?.dispose();
        if (!next || reason === 'filter') {
          finishExit();
          cut = 0;
        }
      }
      model = next;
      progress = undefined;
      if (model) world.add(model.root, model.expanded);
    },
    restart() {
      inspect.reset();
      transition = null;
      flight = null;
      finishExit();
      direction = 1;
      cut = 0;
      progress = undefined;
    },
    pick: (x, y) => !inspect.progress && !outgoing && current > 0.15 ? model?.pick(projection, x, y) : null,
    point,
    resize, frame, dispose,
  };
}
