import * as THREE from 'three';
import { assets } from './assets.js';
import { stageCaptions } from './labels.js';
import { constants } from './constants.js';
import { resolveStorm, smallStorm } from './volume.js';
import { mirrorCamera } from '../../web-dashboard/hologram/worlds/mirror.js';
import { surfaceMap } from '../../web-dashboard/hologram/worlds/textures.js';
import { createFeed } from './feed.mjs';
import { dressed, measure, pattern } from '../../web-dashboard/hologram/looks.js';

const defaultRender = THREE.Object3D.prototype.onBeforeRender;
const aligned = k => (k + 3) & ~3;
const maxWords = 4194304;
export const costumeWords = 44;

function order(a, b) {
  return a.layer - b.layer || a.groupOrder - b.groupOrder || a.order - b.order
    || (a.layer ? b.depth - a.depth : a.material - b.material || a.depth - b.depth)
    || a.node.id - b.node.id;
}

function hasTinyPass(passes) {
  if (!passes) return false;
  const n = passes.length;
  if (n === 2) return passes[0].height < 64 || passes[1].height < 64;
  if (n === 1) return passes[0].height < 64;
  for (let i = 0; i < n; i++) if (passes[i].height < 64) return true;
  return false;
}

function keepsStormSmall(passes) {
  const small = !hasTinyPass(passes);
  smallStorm.drawn = small && !passes?.some(({ width }) => width < 64);
  return small;
}

function passSignature(passes, hasReflect, quality, light) {
  if (!passes) return '';
  let sig = (light ? 'l' + light.side + ':' : '') + (hasReflect ? (quality < .86 ? 'm384:' : 'm640:') : 'm0:');
  for (let i = 0; i < passes.length; i++) {
    const p = passes[i];
    sig += p.width + 'x' + p.height + '@' + p.y + ';';
  }
  return sig;
}

export function scenePacket(layouts, label, bind) {
  const view = framePacket(layouts, label, bind);
  const {present, result} = view;
  const edge = globalThis.__aacClock;
  const pane = pattern(), costumes = new Float32Array(2 * costumeWords);
  function sew(wear, passes) {
    const rows = view.measure().bufferHeight;
    for (const [i, pass] of passes.entries()) {
      const { frame, facing, eye, look, ground, recede, front, focal, stride } = measure(pane, wear, pass, rows, true);
      frame.toArray(costumes, i * costumeWords);
      for (let column = 0; column < 3; column++) costumes.set(facing.elements.slice(3 * column, 3 * column + 3), i * costumeWords + 16 + 4 * column);
      eye.toArray(costumes, i * costumeWords + 28);
      look.toArray(costumes, i * costumeWords + 32);
      costumes.set([ground, recede, front, focal, stride], i * costumeWords + 36);
    }
    return costumes.subarray(0, passes.length * costumeWords);
  }
  let brightness, costume;
  if (edge) view.startDrawing = () => edge(0);
  view.present = (passes, _scale, strength, _quality, _display, wear) => {
    brightness = strength;
    costume = wear && dressed(wear.look) ? sew(wear, passes) : undefined;
    present();
    if (edge) edge(1);
  };
  view.result = changing => {
    if (edge) edge(2);
    const frame = result(changing);
    if (brightness !== undefined) frame.brightness = brightness;
    if (costume) frame.costume = costume;
    if (edge) edge(3);
    return frame;
  };
  return view;
}

function framePacket(layouts, label, bind) {
  const storage = assets(layouts, bind);
  const constantsTable = constants();
  const seen = new Map();
  const textures = {
    acquire(name) {
      if (!seen.has(name)) seen.set(name, surfaceMap(name));
      return seen.get(name);
    },
    dispose() {
      for (const map of seen.values()) map.dispose();
      seen.clear();
    },
  };
  const reflect = mirrorCamera();
  const planar = new THREE.Texture();
  planar.isRenderTargetTexture = true;
  const viewport = new THREE.Vector4();
  const queried = { getCurrentViewport: target => target.copy(viewport) };
  let words = null;
  let floats = null;
  let next = 0;
  let frame = 0;
  let size;
  let reduceStorm;
  let jx = 0, jy = 0;
  function ensureWords() {
    if (!words) {
      words = new Uint32Array(65536);
      floats = new Float32Array(words.buffer);
    }
  }
  function reserve(length) {
    if (next + length <= words.length) return;
    if (next + length > maxWords) throw Error('Landscape command storage limit exceeded');
    const larger = new Uint32Array(Math.max(next + length, words.length * 2));
    larger.set(words);
    words = larger;
    floats = new Float32Array(larger.buffer);
  }
  function panel() {
    return { rows: [], pool: [], projection: new THREE.Matrix4(), frustum: new THREE.Frustum(), mask: 0 };
  }
  const first = panel(), second = panel();
  const sphere = new THREE.Sphere();
  function prepare(panel, camera) {
    panel.mask = camera.layers.mask;
    panel.projection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    panel.frustum.setFromProjectionMatrix(panel.projection);
    panel.rows.length = 0;
  }
  function add(panel, node, groupOrder) {
    if (node.frustumCulled && !panel.frustum.intersectsSphere(sphere)) return;
    const rows = panel.rows;
    const row = panel.pool[rows.length] ??= {};
    const { x, y, z } = sphere.center, m = panel.projection.elements;
    row.depth = (m[2] * x + m[6] * y + m[10] * z + m[14]) * (1 / (m[3] * x + m[7] * y + m[11] * z + m[15]));
    row.node = node;
    row.order = node.renderOrder;
    row.groupOrder = groupOrder;
    row.layer = +node.material.transparent;
    row.material = node.material.id;
    rows.push(row);
  }
  function visit(node, topOrder, bottomOrder, both) {
    if (!node.visible) return;
    const mask = node.layers.mask;
    const top = mask & first.mask;
    const bottom = both && (mask & second.mask);
    if (top || bottom) {
      if (node.isGroup) {
        if (top) topOrder = node.renderOrder;
        if (bottom) bottomOrder = node.renderOrder;
      }
      if (node.geometry && node.material?.visible) {
        const source = node.boundingSphere !== undefined ? node : node.geometry;
        if (!source.boundingSphere) source.computeBoundingSphere();
        sphere.center.copy(source.boundingSphere.center).applyMatrix4(node.matrixWorld);
        if (node.frustumCulled) sphere.radius = source.boundingSphere.radius * node.matrixWorld.getMaxScaleOnAxis();
        if (top) add(first, node, topOrder);
        if (bottom) add(second, node, bottomOrder);
      }
    }
    const children = node.children;
    for (let i = 0; i < children.length; i++) visit(children[i], topOrder, bottomOrder, both);
  }
  function write(node, draw, cull, count, instances, shared) {
    const { material, geometry } = node;
    const { layout } = draw;
    reserve(12 + layout.textures.length + (layout.bytes >> 2));
    const stable = shared && layout.panel && draw.material === material && !material.uniformsNeedUpdate;
    if (stable && draw.frame === frame) {
      words.copyWithin(next, draw.start, draw.end);
      words[next + 1] = geometry.drawRange.start;
      words[next + 2] = count;
      words[next + 3] = instances;
      words[next + 4] = cull;
      constantsTable.write(floats, words, next + draw.constants, node, draw, true);
      next += draw.end - draw.start;
      return;
    }
    const start = next;
    words[next++] = draw.id;
    words[next++] = geometry.drawRange.start;
    words[next++] = count;
    words[next++] = instances;
    words[next++] = cull;
    const m = node.matrixWorld.elements;
    words[next++] = +(m[0] * (m[5] * m[10] - m[9] * m[6]) + m[4] * (m[9] * m[2] - m[1] * m[10]) + m[8] * (m[1] * m[6] - m[5] * m[2]) < 0);
    for (let i = 0; i < layout.textures.length; i++) {
      const name = layout.textures[i].name;
      const texture = material.isShaderMaterial ? material.uniforms[name]?.value : material.map;
      const id = storage.texture(texture);
      if (id === 0 && name !== 'planar') throw new Error('Unexpected landscape render target');
      words[next++] = id;
    }
    next = aligned(next);
    constantsTable.write(floats, words, next, node, draw);
    next += layout.bytes >> 2;
    if (stable) {
      draw.frame = frame;
      draw.start = start;
      draw.end = next;
      draw.constants = next - start - (layout.bytes >> 2);
    }
  }
  function encode(scene, camera, width, height, top, kind, panel) {
    if (!panel) {
      prepare(first, camera);
      visit(scene, 0, 0, false);
      panel = first;
    }
    const { projection, rows } = panel;
    const totalHeight = kind ? height : size.bufferHeight;
    viewport.set(0, totalHeight - top - height, width, height);
    constantsTable.prepare(camera, totalHeight, width, height, kind ? 0 : jx, kind ? 0 : jy);
    rows.sort(order);
    words[0]++;
    const start = next;
    reserve(24);
    words[next++] = kind;
    words[next++] = width;
    words[next++] = height;
    words[next++] = top;
    let countDraws = 0;
    let stormStart = 0, stormEnd = 0;
    floats.set(projection.elements, next + 4);
    next += 20;
    for (let i = 0; i < rows.length; i++) {
      const row = rows[i];
      const node = row.node;
      row.node = null;
      const { geometry, material } = node;
      const staticInputs = node.onBeforeRender === defaultRender;
      if (!staticInputs) node.onBeforeRender(queried, scene, camera, geometry, material, null);
      const { start: first, count: desired } = geometry.drawRange;
      const available = geometry.index?.count ?? geometry.attributes.position?.count ?? desired;
      const count = Math.min(available - first, desired);
      const instances = node.isInstancedMesh ? node.count : geometry.isInstancedBufferGeometry ? geometry.instanceCount : 1;
      if (!(count > 0 && instances > 0)) continue;
      if (!Number.isSafeInteger(count) || !Number.isSafeInteger(instances)) throw Error('Invalid geometry ' + node.name);
      const storm = reduceStorm && node.name === 'Supercell' && !stormStart && width >= 64 && height >= 64;
      const shared = staticInputs && !storm;
      const draw = storage.draw(node, shared);
      const split = material.side === THREE.DoubleSide && material.transparent && !material.forceSinglePass;
      if (split) {
        write(node, draw, 2, count, instances, shared);
        countDraws++;
      }
      const cull = material.side === THREE.BackSide ? 2 : split || material.side === THREE.FrontSide ? 1 : 0;
      const source = next;
      write(node, draw, cull, count, instances, shared);
      countDraws++;
      if (storm) {
        stormStart = source;
        stormEnd = next;
        words[3] |= 1;
        const mesh = resolveStorm(node, planar, viewport, totalHeight, draw.layout, floats, next);
        write(mesh, storage.draw(mesh), cull, count, instances, false);
        countDraws++;
      }
    }
    words[start + 4] = countDraws;
    words[start + 5] = stormStart;
    words[start + 6] = stormEnd;
    words[start + 7] = next;
  }
  function beginView(passes, advanceStorage) {
    ensureWords();
    frame++;
    words[0] = 0;
    words[3] = 0;
    reduceStorm = keepsStormSmall(passes);
    next = 4;
    if (passes?.length === 2 && passes[0].arc && passes[1].arc) {
      words[3] = 2;
      floats.set(passes[0].arc, 4);
      floats.set(passes[1].arc, 12);
      next = 20;
    }
    if (advanceStorage) storage.next();
  }
  const view = {
    label, textures, vertexMotion: true,
    stageEntry: storage.stage,
    init() {},
    size(bounds, dx, dy) { size = bounds; jx = dx; jy = dy; },
    measure() { return size; },
    begin(_bounds, passes) {
      beginView(passes, true);
    },
    pair(scene, a, b) {
      prepare(first, a.camera);
      prepare(second, b.camera);
      visit(scene, 0, 0, true);
      encode(scene, a.camera, a.width, a.height, size.bufferHeight - a.y - a.height, 0, first);
      encode(scene, b.camera, b.width, b.height, size.bufferHeight - b.y - b.height, 0, second);
    },
    draw(scene, { camera, width, height, y }) {
      encode(scene, camera, width, height, size.bufferHeight - y - height, 0);
    },
    light(scene, camera, side) {
      encode(scene, camera, side, side, 0, 2);
    },
    reflect(scene, rig, viewer, quality) {
      reduceStorm = smallStorm.drawn = false;
      const width = quality < .86 ? 384 : 640;
      encode(scene, reflect(rig, viewer, planar), width, width * 5 / 8, 0, 1);
    },
    present() {
      stageCaptions(storage);
      storage.trim();
    },
    result(changing) {
      ensureWords();
      words[1] = next;
      words[2] = +changing;
      return words.subarray(0, next);
    },
    dispose() {
      storage.dispose();
      planar.dispose();
      words = floats = null;
      first.rows.length = first.pool.length = second.rows.length = second.pool.length = 0;
    },
  };

  const step = globalThis.__aacKernelStep;
  if (typeof step !== 'function') return view;

  let feed = null;
  let latestScene = null;
  let fallbackScene = null;
  let fallbackSig = '';
  let passesArg = null;
  let pendingScene = null;
  let pendingLight = null;
  let pendingReflect = null;
  let pendingPair = null;
  let pendingDraw = null;
  let presentPending = false;
  let eagerFallback = false;
  let viewBegun = false;
  let stormEnabled = false;
  let packet = null;
  let lastPath = 'js';
  const directCarrier = { __aacDirectPacket: 0 };
  const lightBox = { camera: null, side: 0 };
  const reflectBox = { scene: null, rig: null, viewer: null, quality: 0 };
  const pairBox = { a: null, b: null };
  const feedArg = { size: null, passes: null, light: null, reflect: null, jx: 0, jy: 0, changing: false, reduceStorm: false };

  function ensureViewBegun() {
    if (viewBegun) return;
    viewBegun = true;
    beginView(passesArg, false);
  }

  function resetDirectCarrier(gen) {
    directCarrier.__aacDirectPacket = gen;
    directCarrier.skyMotion = undefined;
    directCarrier.dissolve = undefined;
    directCarrier.defocus = undefined;
    directCarrier.retainField = undefined;
    directCarrier.soundKind = undefined;
    directCarrier.soundTime = undefined;
    directCarrier.soundPan = undefined;
    directCarrier.soundLevels = undefined;
    directCarrier.contact = undefined;
    directCarrier.costume = undefined;
    directCarrier.paneShadow = undefined;
    return directCarrier;
  }

  function flushDeferredToView() {
    ensureViewBegun();
    if (pendingLight) {
      const l = pendingLight;
      pendingLight = null;
      view.light(pendingScene, l.camera, l.side);
    }
    if (pendingReflect) {
      const r = pendingReflect;
      pendingReflect = null;
      view.reflect(r.scene, r.rig, r.viewer, r.quality);
    }
    if (pendingPair) {
      const p = pendingPair;
      pendingPair = null;
      view.pair(pendingScene, p.a, p.b);
    } else if (pendingDraw) {
      const d = pendingDraw;
      pendingDraw = null;
      view.draw(pendingScene, d);
    }
  }

  function fallbackResult(changing) {
    feed?.dispose();
    feed = null;
    flushDeferredToView();
    if (presentPending) {
      presentPending = false;
      view.present();
    }
    lastPath = 'js';
    return view.result(changing);
  }

  function runBufferedKernel(stable, frameBlob, frameBytes) {
    if (!packet) packet = new Uint32Array(65536);
    let n = step(stable, frameBlob, frameBytes, packet);
    let tries = 0;
    while (n === -3 && packet.length < maxWords && tries++ < 6) {
      packet = new Uint32Array(Math.min(maxWords, packet.length * 2));
      n = step(null, frameBlob, frameBytes, packet);
    }
    return n;
  }

  return {
    ...view,
    get lastPath() { return lastPath; },
    begin(_bounds, passes) {
      passesArg = passes;
      pendingScene = null;
      pendingLight = null;
      pendingReflect = null;
      pendingPair = null;
      pendingDraw = null;
      presentPending = false;
      viewBegun = false;
      eagerFallback = !(passes && passes.length >= 1 && passes.length <= 2);
      stormEnabled = keepsStormSmall(passes);
      storage.next();
    },
    light(scene, camera, side) {
      if (eagerFallback || (pendingScene && pendingScene !== scene)) {
        flushDeferredToView();
        eagerFallback = true;
        view.light(scene, camera, side);
        return;
      }
      pendingScene = scene;
      lightBox.camera = camera;
      lightBox.side = side;
      pendingLight = lightBox;
    },
    reflect(scene, rig, viewer, quality) {
      stormEnabled = smallStorm.drawn = false;
      if (eagerFallback || (fallbackScene === scene && passSignature(passesArg, true, quality, pendingLight) === fallbackSig)) {
        eagerFallback = true;
        flushDeferredToView();
        view.reflect(scene, rig, viewer, quality);
        return;
      }
      pendingScene = scene;
      reflectBox.scene = scene;
      reflectBox.rig = rig;
      reflectBox.viewer = viewer;
      reflectBox.quality = quality;
      pendingReflect = reflectBox;
    },
    pair(scene, a, b) {
      if (eagerFallback || !passesArg || passesArg.length !== 2 || (pendingScene && pendingScene !== scene)
          || (fallbackScene === scene && passSignature(passesArg, !!pendingReflect, pendingReflect?.quality ?? 0, pendingLight) === fallbackSig)) {
        flushDeferredToView();
        eagerFallback = true;
        view.pair(scene, a, b);
        return;
      }
      pendingScene = scene;
      pairBox.a = a;
      pairBox.b = b;
      pendingPair = pairBox;
    },
    draw(scene, p) {
      if (eagerFallback || !passesArg || passesArg.length !== 1 || pendingPair || pendingDraw || (pendingScene && pendingScene !== scene)
          || (fallbackScene === scene && passSignature(passesArg, !!pendingReflect, pendingReflect?.quality ?? 0, pendingLight) === fallbackSig)) {
        flushDeferredToView();
        eagerFallback = true;
        view.draw(scene, p);
        return;
      }
      pendingScene = scene;
      pendingDraw = p;
    },
    present() {
      if (eagerFallback || (!pendingPair && !pendingDraw)) {
        view.present();
        return;
      }
      presentPending = true;
    },
    result(changing) {
      if (eagerFallback || (!pendingPair && !pendingDraw)) {
        ensureViewBegun();
        lastPath = 'js';
        return view.result(changing);
      }
      if (!feed || pendingScene !== latestScene) {
        feed?.dispose();
        latestScene = pendingScene;
        fallbackScene = null;
        fallbackSig = '';
        feed = createFeed({ layouts, storage, scene: latestScene });
      }
      feedArg.size = size;
      feedArg.passes = passesArg;
      feedArg.light = pendingLight;
      feedArg.reflect = pendingReflect;
      feedArg.jx = jx;
      feedArg.jy = jy;
      feedArg.changing = changing;
      feedArg.reduceStorm = stormEnabled;
      const out = feed.frame(feedArg);
      if (out.stats.hazard) {
        fallbackScene = pendingScene;
        fallbackSig = passSignature(passesArg, !!pendingReflect, pendingReflect?.quality ?? 0, pendingLight);
        return fallbackResult(changing);
      }
      if (globalThis.__aacDirectOutput === true) {
        const gen = step(out.stable, out.frame, out.frameBytes, null);
        if (gen > 0) {
          if (presentPending) {
            presentPending = false;
            stageCaptions(storage);
            storage.trim();
          }
          lastPath = 'cpp-direct';
          return resetDirectCarrier(gen);
        }
        return fallbackResult(changing);
      }
      const n = runBufferedKernel(out.stable, out.frame, out.frameBytes);
      if (n <= 0) {
        return fallbackResult(changing);
      }
      if (presentPending) {
        presentPending = false;
        stageCaptions(storage);
        storage.trim();
      }
      lastPath = 'cpp';
      return packet.subarray(0, n);
    },
    dispose() {
      feed?.dispose();
      feed = null;
      latestScene = null;
      fallbackScene = null;
      fallbackSig = '';
      passesArg = null;
      pendingScene = null;
      pendingLight = null;
      pendingReflect = null;
      pendingPair = null;
      pendingDraw = null;
      lightBox.camera = null;
      reflectBox.scene = reflectBox.rig = reflectBox.viewer = null;
      pairBox.a = pairBox.b = null;
      feedArg.size = feedArg.passes = feedArg.light = feedArg.reflect = null;
      packet = null;
      globalThis.__aacKernelReset?.();
      view.dispose();
    },
  };
}
