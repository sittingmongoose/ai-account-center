import { subjectLock } from '../../ios-app/Renderer/study.js';
import { sameReadings } from './selection.js';
import { caption } from './inscription.js';
import * as THREE from 'three';
import { pigment, layoutBounds } from './layout.js';
import { lightScene, shadowInputs } from './studio.js';
import { paneShadowsOn } from './pane-shadows.js';
import { textureLibrary } from './worlds/textures.js';
import { firmament } from './worlds/firmament.js';
import { streetMirror } from './worlds/mirror.js';
import { optics } from './optics.js';
import { raster } from './raster.js';
import { beacon } from './beacon.js';
import { constellation, constellationFlight } from './constellation.js';
import { frameTimer } from './timing.js';
import { poseModel, focusTransition, poseSnapshot, manipulate } from './choreography.js';
import { setOff } from './steady-turn.js';
import { coastInset, createProjection, defaults, landscapeScale, modelSetback, projectedPan, setbackScale } from './projection.js';
import { skyline } from './worlds/skyline.js';
import { alpine } from './worlds/alpine.js';
import { snowfall } from './worlds/snowfall.js';
import { prairie } from './worlds/prairie.js';
import { twister } from './worlds/twister.js';
import { volcanic } from './worlds/volcanic.js';
import { canyon } from './worlds/canyon.js';
import { harbor } from './worlds/harbor.js';
import { lighthouse } from './worlds/lighthouse.js';
import { anchoredSea, inspection, lighthouseScale, seaRate } from './inspection.js';
import { subjectBody } from './subject.js';
import { lanterns } from './worlds/lanterns.js';
import { recess } from './recess.js';
import { depthGrid } from './depth-grid.js';
import { castRoles, dressed, lookOf, wardrobe } from './looks.js';
import { viewSpace } from './worlds/scene-view.js';
import { pathPace } from './window-eye.js';
import { sceneClock } from './scene-clock.js';

const builders = {
  skyline,
  columns(kit) { prairie(kit); twister(kit); },
  ribbon(kit) { alpine(kit); snowfall(kit); },
  ring: volcanic, stack: canyon, beams: harbor, heat: lighthouse, deck: lanterns,
};

const exhibitKind = exhibit => exhibit?.id === 'models' ? 'beams' : exhibit?.kind;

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
  return { ...exhibit, items: all.slice(start, start + capacity).flat(), whole: exhibit.items, start };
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
  if (kind === 'stack') {
    for (const x of [-39,39]) for (const z of [8,44]) points.push(new THREE.Vector3(x,0,z));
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

export function assembly(exhibit, selected, style, dark, label = caption, textures, vertexMotion = false) {
  const root = new THREE.Group();
  const expanded = new THREE.Group();
  expanded.visible = false;
  let arrange;
  root.position.set(0, 0, 26);
  const phase = { sweep: { value: 1 }, scale: { value: 1 }, time: { value: 0 }, watched: 0, enabled: true, captions: 1 };
  const callbacks = [];
  const followers = [];
  const sightlines = [];
  const rests = [];
  const source=new THREE.Vector3(), screen=new THREE.Vector3();
  const space = viewSpace();
  const targets = new Map();
  const selections = [];
  const ticks = [];
  const veils = [];
  const details = [];
  const cleanup = [];
  let entered = 1;
  const enter = t => { for (const fn of callbacks) fn(t); };
  const page = pageOf(exhibit, selected);
  const orbit = exhibit.kind === 'heat' && exhibit.heatView === 'dial' ? new THREE.Group() : undefined;
  if (orbit) root.add(orbit);
  const kit = {
    root: orbit ?? root, axis: root, space, exhibit: page, selected, dark, label, phase, textures, vertexMotion,
    color: (item, index) => pigment(item, index + (['columns','skyline'].includes(exhibit.kind) ? page.start : 0), dark, exhibit.kind),
    onSelection: fn => selections.push(fn),
    soundPoint(node,x,y,z) {
      if(!phase.passes?.length) return;
      const pan=projectedPan(phase.passes,source.set(x,y,z).applyMatrix4(node.matrixWorld),screen);
      screen.z=pan;
      return screen;
    },
    soundAt(index,node,x,y,z) {
      if(!phase.passes?.length) return;
      const pan=phase.soundPan??=[0,0];
      space.toWorld(node, source.set(x,y,z));
      pan[index]=projectedPan(phase.passes,source,screen);
    },
    retire(node,shared) {
      node.traverse(part=>targets.delete(part));
      destroy(node,[],shared);
    },
    tick: fn => ticks.push(fn),
    detail: fn => details.push(fn),
    release: fn => cleanup.push(fn),
    animate: fn => callbacks.push(fn),
    atRest: fn => rests.push(fn),
    fullGrown(look) {
      enter(1);
      const back = rests.map(rest => rest());
      const seen = look();
      for (const moveBack of back) moveBack();
      enter(entered);
      return seen;
    },
    follow: fn => followers.push(fn),
    prepareView: fn => sightlines.push(fn),
    pick(node, item) {
      node.userData.reads = true;
      targets.set(node, item);
    },
  };
  function dispose() {
    destroy(root);
    destroy(expanded);
    targets.clear();
    callbacks.length = selections.length = 0;
    followers.length = 0;
    sightlines.length = rests.length = 0;
    ticks.length = details.length = 0;
    for (const fn of cleanup.splice(0)) fn();
  }
  const kind = exhibitKind(exhibit);
  try {
    const builder = builders[exhibit.id === 'models' && exhibit.kind === 'stack' ? 'beams' : exhibit.kind];
    if (!builder) throw new Error('Unregistered scene ' + exhibit.kind);
    builder(kit);
    for (const fn of ticks) fn(0);
    enter(1);
    if (anchoredSea(kit)) {
      const subject = subjectBody({ root, kind });
      if (subject.length) {
        phase.settledSubject = subject.map(node => ({
          node, position: node.position.clone(), scale: node.scale.clone(), quaternion: node.quaternion.clone(),
        }));
      }
    }
    root.traverse(node => {
      if (node.material?.blendDstAlpha === THREE.OneFactor) veils.push(node);
      if (!node.isMesh || node.material.transparent || node.material.isMeshBasicMaterial) return;
      if (!node.userData.light && !node.userData.unlit) {
        node.castShadow = true;
        node.receiveShadow = true;
      } else node.userData.paneCaster = true;
    });
    root.userData.world = expanded.userData.world = true;
    castRoles(root);
  } catch (error) {
    dispose();
    throw error;
  }
  function locate(projection, x, y, frame, touch) {
    const objects = expanded.visible ? [expanded, root] : [root];
    const hit = projection.pick(x, y, objects, frame);
    for (let node = hit?.object; node; node = node.parent) {
      const target = targets.get(node);
      if (target) return { item: typeof target === 'function' ? target(hit) : target, point: hit.point, subject: hit.object };
    }
    const close = touch && kit.hours && projection.nearby(x, y, objects, targets, frame);
    if (!close) return null;
    const target = targets.get(close.object);
    return { item: typeof target === 'function' ? target(close) : target, point: close.point, subject: close.object };
  }
  return {
    root, orbit, expanded, phase, dark, style, look: lookOf(style), targets, heatView: exhibit.heatView,
    get veiled() { return veils.some(({ visible }) => visible); },
    kind, points: limits(root, exhibit.kind,exhibit.heatView,kit.lanternSpan), mirror: kit.mirror, sky: kit.sky, weather: kit.weather,
    hours: kit.hours,
    shows: (chart,id) => id === kit.selected && sameReadings(chart,exhibit),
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
      entered = t;
      enter(t);
    },
    prepareView(eye,quality = 1,pixels = 1600) {
      for (const fn of details) fn(quality,pixels);
      if (!sightlines.length) return;
      space.prepare(kit.root, eye, sightlines);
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

export const canvasAttributes = { antialias: true, alpha: true, stencil: true, powerPreference: 'high-performance' };

export function createStage(canvas, invalidate, failed, surround) {
  const renderer = new THREE.WebGLRenderer({ canvas, ...canvasAttributes });
  renderer.setClearColor(0x000000, 0);
  renderer.autoClear = false;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFShadowMap;
  renderer.shadowMap.autoUpdate = false;
  const textures = textureLibrary(invalidate, failed);
  const timer = frameTimer(renderer.getContext());
  let reflection, lens, mirror, stageScene;
  let firstDraw = true;
  function drawScene(scene, camera, mainCamera = camera) {
    if (firstDraw) {
      scene.traverseVisible(node => {
        if (!node.material || node.material.visible === false) return;
        const firstCamera = node.layers.test(camera.layers) ? camera : mainCamera;
        if (node.layers.test(firstCamera.layers)) renderer.compile(node, firstCamera, scene);
      });
      firstDraw = false;
    }
    renderer.render(scene, camera);
  }
  const lights = {}, looks = wardrobe();
  const shadowsChanged = shadowInputs(lights);
  let firstPass, shadowDirty = false;
  const paneCasting = on => stageScene.traverse(node => {
    if (node.userData.paneCaster) node.castShadow = on;
  });
  return createWorld({
    textures, timer, label: caption, surround,
    init(scene) {
      stageScene = scene;
      reflection = lightScene(scene, renderer, lights);
      mirror = streetMirror(renderer, drawScene);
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
    begin(size, passes, dirty, dissolve, defocus, retainField, config) {
      const onPanes = paneShadowsOn(config);
      const aimed = lights.aim(onPanes);
      if (aimed || onPanes && dirty) paneCasting(onPanes);
      firstPass = passes[0];
      shadowDirty ||= aimed || dirty;
      renderer.setScissorTest(false);
      if (passes.length) lens?.begin(size.bufferWidth, size.bufferHeight, size.bufferWidth / size.width, size.outputWidth, size.outputHeight, dissolve, defocus, retainField);
      renderer.clear();
      if (passes.length) renderer.setScissorTest(true);
    },
    reflect(scene, rig, viewer, quality, mainCamera) { mirror.render(scene, rig, viewer, quality, mainCamera); },
    draw(scene, pass) {
      if (lens) lens.region(pass);
      else {
        const { x, y, width, height } = pass;
        renderer.setViewport(x, y, width, height);
        renderer.setScissor(x, y, width, height);
      }
      if (pass === firstPass) {
        renderer.shadowMap.needsUpdate = shadowsChanged(scene, pass.camera, shadowDirty);
        shadowDirty = false;
      }
      drawScene(scene, pass.camera);
    },
    dress(model) { if (lens) looks.dress(model); },
    undress: looks.putBack,
    present(passes, scale, strength, quality, display, wear, config, veiled) {
      const extended = !!lens && display?.active;
      lens?.present(passes, scale, strength, quality, extended ? display.limit : 0, wear,
        config?.contactShading, paneShadowsOn(config) ? lights.key.shadow : null, veiled);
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

const { widthMm, heightMm, hinge } = defaults;
const restyleTime = 420;

function measured(config) {
  return 'widthMm' in config && 'heightMm' in config && 'hinge' in config ? config : { widthMm, heightMm, hinge, ...config };
}

export function createWorld(view) {
  const scene = new THREE.Scene();
  scene.matrixWorldAutoUpdate = false;
  const world = new THREE.Group();
  scene.add(world);
  const projection = createProjection();
  const illuminate = beacon(scene);
  const stabilize=subjectLock();
  let anchoring=false;
  const viewer = new THREE.Vector3();
  const localEye = new THREE.Vector3();
  let model, outgoing, size, progress, transition, disposed = false;
  const { textures, label, timer } = view;
  const sky = firmament(textures);
  scene.add(sky.group);
  const room = recess(), lines = depthGrid();
  const settle = () => { lines.putBack(); view.undress?.(); };
  const inspect = inspection();
  let flight, flightTime = 0, quality = 1, gpu;
  let pose = {}, departure, pendingSea, strip, seatY, seatZ;
  let direction = 1, start = 1, current = 0, cut = 0, dissolve = 0, defocus = 0;
  let blendPending=false, retainField=false;
  const partingLook = lookOf(), wear = { look: lookOf(), model: undefined };
  let restyling = 0;
  const lookNow = world => wear.look.copy(world?.look ?? partingLook)
    .lerp(partingLook, Math.max(0, dissolve, THREE.MathUtils.smootherstep(restyling, 0, 1)));
  function restyle(style) {
    if (!outgoing) {
      partingLook.copy(wear.look);
      restyling = 1;
    }
    Object.assign(model, { style, look: lookOf(style) });
    return true;
  }
  const sceneTime = sceneClock();
  let seen;
  const finishExit = () => {
    if (departure) partingLook.copy(departure.look);
    outgoing?.dispose();
    outgoing = departure = undefined;
  };
  function dispose() {
    if (disposed) return;
    disposed = true;
    finishExit();
    model?.dispose();
    sky.restore();
    room.dispose();
    lines.dispose();
    view.undress?.();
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

  const moving = () => Boolean(transition || flight || restyling || inspect.changing || model?.hours?.changing);

  function pickable() {
    return !inspect.progress && size && !outgoing && current > 0.15 ? model : null;
  }

  function point(x, y, frame, touch=false) {
    const source = frame ? frame.model : pickable();
    return source ? source.locate(projection, x * size.width, y * size.height, frame, touch) : null;
  }

  function frame(config, eye, t, clock = 0, effects = true, delta = 0, control = {}, display) {
    if (disposed || !size) return false;
    gpu = timer?.begin(quality);
    try {
      return render(measured(config), eye, t, clock, effects, delta, control, display);
    } finally {
      timer?.end();
    }
  }

  function worldScale(config, focus, angle, lift, spread, detail, inset, limit) {
    const base = landscapeScale(config, focus, size, spread, detail, inset);
    if(focus?.phase.harborScale) return focus.phase.harborScale(config,base,detail,lift,angle);
    if (focus?.kind !== 'heat' || config.mode !== 'duo' || !config.tabletop) return base;
    const close = detail ? Math.min(base, limit) : base;
    if (detail === 1) return close;
    const stand = Math.min(base, focus.phase.clockScale?.(config, size, angle) ?? lighthouseScale(config, size, lift, inset));
    return THREE.MathUtils.lerp(stand, close, close > stand ? detail * detail : detail);
  }

  function render(config, eye, t, clock, effects, delta, control, display) {
    const exit = outgoing && t < cut ? departure : null;
    restyling = Math.max(0, restyling - delta / restyleTime);
    const engaged=control.wave===3 || !!eye?.focusOffset;
    if (anchoring && !engaged) stabilize.change();
    anchoring=engaged;
    const state = exit ?? control;
    const angle = state.angle ?? 0;
    const lift = state.lift ?? 0;
    if(exit){
      exit.played=exit.origin+(1-exit.origin)*t/cut;
      exit.firstClock??=clock;
      clock=exit.clock+Math.max(0,clock-exit.firstClock);
    }
    const remaining = exit ? 1 - THREE.MathUtils.smootherstep(exit.played,0,1) : 1;
    const spread = (state.spread ?? 0) * remaining;
    const wasClose = inspect.progress;
    const wasSea = exit ? exit.rawSea : inspect.sea;
    const wantHold = Boolean(control.inspect && !(control.spread > 0));
    const handoff = !exit && outgoing && anchoredSea(outgoing) ? departure.rawSea : pendingSea;
    if (!exit) pendingSea = undefined;
    const detail=exit ? exit.detail*remaining : inspect.advance(model,wantHold,delta,t<1,handoff) || 0;
    if (exit) {
      if (exit.promote) {
        if (exit.sameSea && wantHold) exit.rawSea = 1;
        exit.promote = false;
      }
      if (exit.sameSea && exit.rawSea > 0) {
        const step = seaRate(wantHold, delta);
        exit.rawSea = wantHold ? Math.min(1, exit.rawSea + step) : Math.max(0, exit.rawSea - step);
      }
    }
    const sea = exit ? THREE.MathUtils.smootherstep(exit.rawSea, 0, 1) : inspect.sea;
    const location=exit ? exit.view : inspect.view;
    const focus = exit ? outgoing : model;
    const inset = coastInset(config, focus, angle, spread, detail);
    const back = Math.max(inset, modelSetback(config) * (1 - Math.max(spread, detail)));
    const limit = (detail > 0 || sea > 0) && focus?.kind === 'heat' && config.mode === 'duo' && config.tabletop
      ? lighthouseScale(config, size, lift) : 0;
    const scale = setbackScale(config, size, worldScale(config, focus, angle, lift, spread, detail, inset, limit), back - inset);
    if (sea && focus && config.mode === 'duo' && config.tabletop) {
      const settledInset = coastInset(config, focus, angle, spread, 1);
      focus.phase.settledInset = settledInset;
      focus.phase.settledScale = worldScale(config, focus, angle, lift, spread, 1, settledInset, limit);
    }
    const turned = angle !== (pose.angle ?? 0) || lift !== (pose.lift ?? 0) || spread !== (pose.spread ?? 0);
    const leaning = eye && seen?.distanceTo(eye) > pathPace * delta;
    if (eye) seen = (seen ?? new THREE.Vector3()).copy(eye);
    if (!exit) clock = sceneTime.advance(clock, delta, t === 1 && effects && !!model, !turned && !leaning && !moving());
    let changed = detail>0 || wasClose>0 || sea>0 || wasSea>0 || turned;
    const seat=config.seat;
    changed ||= strip!==config.stripMm || seatY!==seat?.y || seatZ!==seat?.z;
    strip=config.stripMm;
    seatY=seat?.y;
    seatZ=seat?.z;
    pose = state;
    for (const rig of [model, outgoing]) {
      if (!rig) continue;
      if (rig.phase.enabled !== effects) progress = undefined;
      rig.phase.enabled = effects;
      rig.phase.swing = angle * (1 - spread);
      rig.phase.config = config;
      rig.phase.folded = config.mode === 'duo';
      const extent = rig.phase.folded && (config.tabletop || rig.kind==='stack') ? ((size.bottom??size.height)/size.height-config.hinge)*config.heightMm/scale : 0;
      changed ||= extent!==rig.phase.floorExtent;
      rig.phase.floorExtent = extent;
      rig.phase.expanded = spread > .35;
      const moment = effects ? clock : 0;
      rig.phase.held = rig.phase.time.value === moment;
      rig.phase.time.value = moment;
      rig.phase.watched += delta / 1000;
      rig.phase.setback = (back - inset) * scale;
    }
    let dirty = false;
    const advancing = progress !== t || world.scale.x !== scale || world.position.z !== -back * scale;
    if (advancing || changed) {
      world.scale.setScalar(scale);
      world.position.z = -back * scale;
      if (outgoing) {
        if (t >= cut) finishExit();
        else {
          outgoing.phase.scale.value = scale;
          poseModel(outgoing, start * (1 - exit.played), direction, true);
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
    const overflight = config.mode === 'flat' && visible?.phase.overflight;
    const airspace = overflight && {
      overflight, rotation: angle * (1 - spread),
      scale: visible.root.scale.x / visible.stance.width, lift: visible.root.position.y,
    };
    if (detail>0 || wasClose>0 || sea>0 || wasSea>0) location?.place(detail,config.mode==='duo',sea);
    sky.set(visible, clock, effects, config.mode === 'duo');
    const framing = visible && {
      detail, airspace, inspection: location, land: visible.phase.land, kind: visible.kind, heatView: visible.heatView, points: visible.points, top: size.top, bottom: size.bottom, spread,
      turn: visible.kind === 'ring' ? lift * 0.52
        : Math.min(1, setOff(Math.abs(Math.sin(angle * 0.5))) * 1.35 + lift),
    };
    const passes = projection.update({ ...size, config, eye, framing });
    dissolve = !cut || !effects || !passes.length ? 0 : exit ? exit.cover>0 ? exit.cover : -1 : Math.max(0,1-current/.15);
    if (detail || location?.holding) location?.incline(passes);
    defocus = exit && dissolve ? THREE.MathUtils.smootherstep(exit.played,exit.cover>0 ? 0 : .63,.957) : 0;
    if (passes.length && sceneTime.renewing) {
      ({ dissolve, defocus } = sceneTime);
      partingLook.copy(model.look);
    }
    retainField = !exit && blendPending && dissolve>0;
    if (!exit) blendPending=false;
    view.begin(size, passes, dirty, dissolve, defocus, retainField, config);
    if (!passes.length) return false;
    viewer.copy(passes[0].camera.position);
    localEye.copy(viewer).sub(world.position).divideScalar(scale);
    if (flight) {
      flightTime += delta;
      if (!spread || flightTime >= 485 || !effects) flight = null;
    }
    if (visible) {
      visible.root.updateWorldMatrix(true,false);
      visible.phase.passes = passes;
      const step = passes[0].hero ?? 0, rise = passes[0].heroRise ?? 0;
      if (step !== (visible.phase.heroStep ?? 0) || rise !== (visible.phase.heroRise ?? 0)) {
        visible.phase.heroStep = step;
        visible.phase.heroRise = rise;
        visible.tick();
      }
      visible.phase.captionScale = airspace?.captionScale ?? 1;
      visible.phase.reservedTop = (size.top || 0) * config.heightMm / size.height;
      visible.phase.pointsPerPixel = size.height / size.bufferHeight;
      visible.unfold(spread, angle, localEye, exit ? null : flight, flightTime / 485);
      visible.phase.unsettled = false;
      visible.prepareView(viewer,quality,Math.min(size.bufferWidth,size.bufferHeight));
      if (anchoring) stabilize(visible,passes,eye?.focusOffset,delta);
    }
    if (dirty) scene.updateMatrixWorld(true);
    else {
      visible?.root.updateMatrixWorld(true);
      if (model?.expanded.visible) model.expanded.updateMatrixWorld(true);
    }
    sky.anchor(visible);
    room.update(scene,passes,config);
    view.surround?.(scene,passes,config,size,visible,detail,spread,settle);
    lines.update(scene,visible,config);
    if (exit) wear.look.copy(exit.look);
    else lookNow(visible);
    wear.model = visible;
    if (visible && dressed(wear.look)) view.dress?.(visible);
    else view.undress?.();
    view.startDrawing?.();
    if (visible?.mirror) view.reflect(scene, visible, viewer, quality, passes[0].camera);
    const hover = control.pointer && point(control.pointer.x, control.pointer.y);
    illuminate(projection, size, scale, viewer, control, clock, hover, visible?.dark, back);
    if(view.pair && passes.length===2) view.pair(scene,passes[0],passes[1]);
    else for (const pass of passes) view.draw(scene, pass);
    view.present(passes, scale, !effects ? 0 : visible?.dark ? 0.64 : 0.36, quality, display, wear, config, visible?.veiled);
    view.remember?.(pickable(), passes, size.bufferHeight, visible, sky.group.material.uniforms);
    return true;
  }

  return {
    get dissolve() { return dissolve; },
    get defocus() { return defocus; },
    get retainField() { return retainField; },
    get soundKind() { return (outgoing ?? model)?.kind; },
    get soundTime() { return (outgoing ?? model)?.phase.time.value; },
    get soundPan() { return (outgoing ?? model)?.phase.soundPan; },
    get soundLevels() { return (outgoing ?? model)?.phase.soundLevels; },
    get supportsExtended() { return view.supportsExtended; },
    get changing() { return moving() || sceneTime.renewing || Boolean(model?.phase.held && model.phase.unsettled); },
    get settled() { return !!model && current===1 && !outgoing && !this.changing; },
    get exitPose() { return outgoing && !model ? {cut,direction,current,blendPending,look:departure.look.toArray(),sea:anchoredSea(outgoing) ? departure.rawSea : undefined} : null; },
    get pagePose() { return model?.kind==='beams' && !inspect.progress && !this.changing ? this.entryPose : null; },
    get entryPose() {
      return model && !outgoing && !transition && !flight && !model.hours?.changing
        ? {cut, direction, current, restyling, look: partingLook.toArray(), inspection: inspect.state, time: sceneTime.state} : null;
    },
    set entryPose(pose) {
      ({cut, direction, current, restyling = 0, sea: pendingSea}=pose);
      if (pose.look) partingLook.fromArray(pose.look);
      if (pose.time) sceneTime.state=pose.time;
      blendPending=!!pose.blendPending;
      inspect.resume(model,pose.inspection);
      progress=undefined;
    },
    get inspected() { return inspect.progress; },
    set inspected(on) {
      if (on) inspect.advance(model,true,500);
      else if (inspect.progress || inspect.sea) {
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
    set(exhibit, selected, style, dark, reason, dir = 1, deferEntry = false) {
      if (reason === 'style' && model?.dark === dark && model.shows(exhibit, selected)) return restyle(style);
      stabilize.change(selected,reason==='selection');
      if (reason === 'selection' && !outgoing && !inspect.progress && model && model.dark === dark && model.style === style) {
        const before = current === 1 && model.kind === 'deck' ? poseSnapshot(model) : null;
        const exchange = constellationFlight(model.expanded);
        if (model.retarget(exhibit,selected)) {
          flight = exchange;
          flightTime = 0;
          inspect.reset();
          transition = before ? focusTransition(before,model) : null;
          if (!model.hours) progress = undefined;
          return true;
        }
      }
      const exchange = exhibit && ['exhibit', 'style'].includes(reason);
      const sameSea = (from, to) => anchoredSea(from) && (to ? anchoredSea(to) : exhibitKind(exhibit) === from.kind);
      if (exchange && outgoing) {
        departure.origin=departure.played;
        departure.clock=outgoing.phase.time.value;
        departure.firstClock=undefined;
        if (deferEntry) {
          departure.sameSea = sameSea(outgoing, null);
          return;
        }
      } else if (exchange && model) {
        blendPending=dissolve>0 && dissolve<.99;
        departure = { cover: dissolve, look: lookNow(model).clone(), origin:0, played:0, clock:model.phase.time.value, angle: pose.angle, lift: pose.lift, spread: pose.spread,
          turn: model.stance?.turn ?? 0, detail: inspect.progress, rawSea: inspect.rawSea, view: inspect.view,
          promote: inspect.progress === 1 };
      }
      if (reason!=='refresh') {
        inspect.reset();
        pendingSea = undefined;
      }
      const next = deferEntry ? null : exhibit && assembly(exhibit, selected, style, dark, label, textures, view.vertexMotion);
      flight = reason === 'selection' && model?.expanded.visible ? constellationFlight(model.expanded) : null;
      flightTime = 0;
      transition = reason === 'selection' && current === 1 ? focusTransition(model, next) : null;
      if (exchange && (outgoing || model)) departure.sameSea = sameSea(outgoing || model, next);
      if (exchange && model && !outgoing) {
        outgoing = model;
        start = current;
        direction = dir;
        cut = Math.max(departure.cover > 0 ? .105 : 0, Math.min(0.22, 0.35 * start));
      } else {
        model?.dispose();
        if (!next || reason === 'filter') {
          finishExit();
          cut = dissolve = defocus = 0;
          blendPending=false;
        }
      }
      stabilize.detach();
      model = next;
      progress = undefined;
      if (model) world.add(model.root, model.expanded);
    },
    restart() {
      stabilize.change();
      inspect.reset();
      pendingSea = undefined;
      transition = null;
      flight = null;
      finishExit();
      current = 0;
      direction = 1;
      cut = dissolve = defocus = 0;
      blendPending=false;
      progress = undefined;
    },
    pick: (x, y) => !inspect.progress && !outgoing && current > 0.15 ? model?.pick(projection, x, y) : null,
    point(x,y,frame,touch) {
      const hit=point(x,y,frame,touch);
      if (anchoring) stabilize.aim(model,hit);
      return hit && {item:hit.item,point:hit.point};
    },
    resize, frame, dispose,
  };
}
