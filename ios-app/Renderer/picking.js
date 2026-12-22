import {PerspectiveCamera, Vector4} from 'three';

function copyPanel(source, target) {
  if (!target) {
    const camera = new PerspectiveCamera();
    camera.matrixAutoUpdate = camera.matrixWorldAutoUpdate = false;
    const mw = camera.matrixWorld.elements = new Float64Array(16);
    const mwi = camera.matrixWorldInverse.elements = new Float64Array(16);
    const pm = camera.projectionMatrix.elements = new Float64Array(16);
    const pmi = camera.projectionMatrixInverse.elements = new Float64Array(16);
    target = {camera, mw, mwi, pm, pmi, curve: new Float64Array(8), rim: new Vector4()};
  }
  const sc = source.camera;
  target.mw.set(sc.matrixWorld.elements);
  target.mwi.set(sc.matrixWorldInverse.elements);
  target.pm.set(sc.projectionMatrix.elements);
  target.pmi.set(sc.projectionMatrixInverse.elements);
  target.y = source.y;
  target.height = source.height;
  target.widthMm = source.widthMm;
  target.heightMm = source.heightMm;
  target.halfWidthMm = source.halfWidthMm;
  target.nearMm = source.nearMm;
  target.farMm = source.farMm;
  target.unitsPerMm = source.unitsPerMm;
  target.frameDepth = source.frameDepth;
  if (source.mitre) {
    target.joint ??= new Float32Array(source.mitre.length);
    target.joint.set(source.mitre);
    target.mitre = target.joint;
  } else target.mitre = null;
  if (source.frameDepth) {
    const sr = source.rim, tr = target.rim;
    tr.x = sr.x; tr.y = sr.y; tr.z = sr.z; tr.w = sr.w;
    target.crown = source.crown;
  }
  if (source.arc) {
    target.arc = target.curve;
    target.curve.set(source.arc);
  } else {
    target.arc = source.arc;
  }
  return target;
}

function byType(a, b) {
  return a.type < b.type ? -1 : a.type > b.type ? 1 : 0;
}

function releaseFrame(frame) {
  const list = frame?.instances;
  if (!list || list.length === 0) return;
  for (let i = 0; i < list.length; i++) {
    const entry = list[i];
    if (entry) entry.refs--;
  }
  list.length = 0;
}

function structure(model) {
  const rNodes = [], eNodes = [];
  const rInst = [], eInst = [];
  const rVals = [], rValKind = [], eVals = [], eValKind = [];
  const rOpac = [], eOpac = [], invalidators = [];

  function classifyVal(v) {
    if (typeof v.toArray !== 'function') return 0;
    if (v.isVector3) return 3;
    if (v.isVector4) return 4;
    if (v.isVector2) return 2;
    return 1;
  }

  function visit(node, selectable, inExpanded) {
    if (node.userData.twin) return;
    selectable ||= model.targets.has(node);
    (inExpanded ? eNodes : rNodes).push(node);
    if (node.isInstancedMesh && (selectable || node.userData.overlay)) {
      const ud = node.userData;
      (inExpanded ? eInst : rInst).push({node, ud, hasCells: ud.cells !== undefined, attr: null, version: -1, cells: null, state: null});
    }
    if (node.pickInputs) {
      const dstV = inExpanded ? eVals : rVals;
      const dstK = inExpanded ? eValKind : rValKind;
      for (let i = 0; i < node.pickInputs.length; i++) {
        const v = node.pickInputs[i];
        dstV.push(v);
        dstK.push(classifyVal(v));
      }
    }
    if (node.invalidatePick) invalidators.push(node.invalidatePick);
    if (node.userData.readingId !== undefined && 'opacity' in node.userData) {
      (inExpanded ? eOpac : rOpac).push(node.userData);
    }
    const kids = node.children;
    const nextExp = inExpanded || node === model.expanded;
    for (let i = 0; i < kids.length; i++) visit(kids[i], selectable, nextExp);
  }

  visit(model.root, false, false);
  visit(model.expanded, false, false);

  rNodes.sort(byType);
  eNodes.sort(byType);

  const nR = rNodes.length, nE = eNodes.length;
  const nRVals = rVals.length, nEVals = eVals.length;
  const nROpac = rOpac.length, nEOpac = eOpac.length;
  const nRInst = rInst.length, nEInst = eInst.length;
  const nTotInst = nRInst + nEInst;

  const rValOff = nR * 17;
  const rOpacOff = rValOff + nRVals * 4;
  const eOff = rOpacOff + nROpac;
  const eValOff = eOff + nE * 17;
  const eOpacOff = eValOff + nEVals * 4;
  const spacing = eOpacOff + nEOpac;

  const swapInst = new Array(nTotInst);
  for (let i = 0; i < nTotInst; i++) swapInst[i] = {array: null, count: 0, items: undefined, sphere: null};

  function snapshotInst(list, baseIdx, frameInst) {
    for (let i = 0, n = list.length; i < n; i++) {
      const slot = list[i], mesh = slot.node, attr = mesh.instanceMatrix;
      const count = mesh.count, st = slot.state;
      const idx = baseIdx + i;
      const prev = frameInst[idx];
      if (st && slot.version === attr.version && slot.attr === attr && st.count === count && (!slot.hasCells || slot.cells === slot.ud.cells)) {
        if (prev !== st) {
          if (prev) prev.refs--;
          st.refs++;
          frameInst[idx] = st;
        }
        continue;
      }
      if (prev) prev.refs--;
      const needed = 16 * count;
      let nextEntry;
      if (prev && prev.refs === 0 && prev.cap >= needed && prev.cap <= needed * 2 + 1024) {
        nextEntry = prev;
        nextEntry.count = count;
        nextEntry.sphere = null;
        nextEntry.refs = 1;
      } else {
        nextEntry = {count, cap: needed, array: new Float32Array(needed), items: undefined, sphere: null, refs: 1};
      }
      if (needed > 0) {
        const src = attr.array;
        if (needed === src.length) nextEntry.array.set(src);
        else nextEntry.array.set(src.subarray(0, needed));
      }
      const curCells = slot.ud.cells;
      if (curCells !== undefined) slot.hasCells = true;
      nextEntry.items = curCells ? curCells.slice() : undefined;
      slot.attr = attr;
      slot.version = attr.version;
      slot.cells = curCells;
      slot.state = nextEntry;
      frameInst[idx] = nextEntry;
    }
  }

  function snapshotVals(vals, kinds, data, baseOff) {
    for (let i = 0, n = vals.length; i < n; i++) {
      const v = vals[i], k = kinds[i], o = baseOff + i * 4;
      if (k === 0) data[o] = v.value;
      else if (k === 3) { data[o] = v.x; data[o + 1] = v.y; data[o + 2] = v.z; }
      else if (k === 4) { data[o] = v.x; data[o + 1] = v.y; data[o + 2] = v.z; data[o + 3] = v.w; }
      else if (k === 2) { data[o] = v.x; data[o + 1] = v.y; }
      else {
        const tmp = v.toArray(data, o);
        if (tmp && tmp !== data) data.set(tmp, o);
      }
    }
  }

  function snapshot(frame) {
    const data = frame.data ??= new Float64Array(spacing);
    for (let i = 0; i < nROpac; i++) data[rOpacOff + i] = rOpac[i].opacity;
    for (let i = 0, off = 0; i < nR; i++, off += 17) {
      const n = rNodes[i];
      data.set(n.matrixWorld.elements, off);
      data[off + 16] = n.layers.mask * 2 + (n.visible ? 1 : 0);
    }
    if (nRVals > 0) snapshotVals(rVals, rValKind, data, rValOff);
    if (nRInst > 0) snapshotInst(rInst, 0, frame.instances);
    const expVis = model.expanded.visible;
    frame.expandedVisible = expVis;
    if (expVis) {
      for (let i = 0; i < nEOpac; i++) data[eOpacOff + i] = eOpac[i].opacity;
      for (let i = 0, off = eOff; i < nE; i++, off += 17) {
        const n = eNodes[i];
        data.set(n.matrixWorld.elements, off);
        data[off + 16] = n.layers.mask * 2 + (n.visible ? 1 : 0);
      }
      if (nEVals > 0) snapshotVals(eVals, eValKind, data, eValOff);
      if (nEInst > 0) snapshotInst(eInst, nRInst, frame.instances);
    } else if (nEInst > 0 && frame.instances.length > nRInst) {
      for (let i = nRInst; i < frame.instances.length; i++) {
        const entry = frame.instances[i];
        if (entry) { entry.refs--; frame.instances[i] = undefined; }
      }
      frame.instances.length = nRInst;
    }
  }

  function swapNodes(nodes, data, baseOff) {
    for (let i = 0, n = nodes.length, k = baseOff; i < n; i++) {
      const node = nodes[i], elements = node.matrixWorld.elements;
      for (let j = 0; j < 16; j++, k++) {
        const tmp = elements[j];
        elements[j] = data[k];
        data[k] = tmp;
      }
      const f = data[k];
      data[k] = node.layers.mask * 2 + (node.visible ? 1 : 0);
      node.visible = !!(f & 1);
      node.layers.mask = Math.floor(f / 2);
      k++;
    }
  }

  function swapVals(vals, kinds, data, baseOff) {
    for (let i = 0, n = vals.length; i < n; i++) {
      const v = vals[i], k = kinds[i], o = baseOff + i * 4;
      if (k === 0) {
        const tmp = v.value;
        v.value = data[o];
        data[o] = tmp;
      } else if (k === 3) {
        const x = v.x, y = v.y, z = v.z;
        v.x = data[o]; v.y = data[o + 1]; v.z = data[o + 2];
        data[o] = x; data[o + 1] = y; data[o + 2] = z;
      } else if (k === 4) {
        const x = v.x, y = v.y, z = v.z, w = v.w;
        v.x = data[o]; v.y = data[o + 1]; v.z = data[o + 2]; v.w = data[o + 3];
        data[o] = x; data[o + 1] = y; data[o + 2] = z; data[o + 3] = w;
      } else if (k === 2) {
        const x = v.x, y = v.y;
        v.x = data[o]; v.y = data[o + 1];
        data[o] = x; data[o + 1] = y;
      } else {
        const tmp = v.toArray();
        v.fromArray(data, o);
        data.set(tmp, o);
      }
    }
  }

  function swapOpacs(opacs, data, baseOff) {
    for (let i = 0, n = opacs.length; i < n; i++) {
      const op = opacs[i].opacity;
      opacs[i].opacity = data[baseOff + i];
      data[baseOff + i] = op;
    }
  }

  function swapInstIn(list, baseIdx, frameInst) {
    for (let i = 0, n = list.length; i < n; i++) {
      const mesh = list[i].node, attr = mesh.instanceMatrix;
      const idx = baseIdx + i;
      const state = frameInst[idx], saved = swapInst[idx];
      saved.array = attr.array;
      saved.count = mesh.count;
      saved.items = mesh.userData.cells;
      saved.sphere = mesh.boundingSphere;
      mesh.boundingSphere = state.sphere ?? null;
      attr.array = state.array;
      mesh.count = state.count;
      if (state.items) mesh.userData.cells = state.items;
    }
  }

  function swapInstOut(list, baseIdx, frameInst) {
    for (let i = 0, n = list.length; i < n; i++) {
      const mesh = list[i].node, attr = mesh.instanceMatrix;
      const idx = baseIdx + i;
      const state = frameInst[idx], saved = swapInst[idx];
      state.sphere = mesh.boundingSphere;
      mesh.boundingSphere = saved.sphere;
      attr.array = saved.array;
      mesh.count = saved.count;
      if (state.items) mesh.userData.cells = saved.items;
      saved.array = saved.items = saved.sphere = null;
    }
  }

  function swapIn(frame) {
    const data = frame.data;
    if (nROpac > 0) swapOpacs(rOpac, data, rOpacOff);
    swapNodes(rNodes, data, 0);
    if (nRVals > 0) swapVals(rVals, rValKind, data, rValOff);
    if (nRInst > 0) swapInstIn(rInst, 0, frame.instances);
    if (frame.expandedVisible) {
      if (nEOpac > 0) swapOpacs(eOpac, data, eOpacOff);
      if (nE > 0) swapNodes(eNodes, data, eOff);
      if (nEVals > 0) swapVals(eVals, eValKind, data, eValOff);
      if (nEInst > 0) swapInstIn(eInst, nRInst, frame.instances);
    }
    for (let i = 0; i < invalidators.length; i++) invalidators[i]();
  }

  function swapOut(frame) {
    const data = frame.data;
    if (nROpac > 0) swapOpacs(rOpac, data, rOpacOff);
    swapNodes(rNodes, data, 0);
    if (nRVals > 0) swapVals(rVals, rValKind, data, rValOff);
    if (nRInst > 0) swapInstOut(rInst, 0, frame.instances);
    if (frame.expandedVisible) {
      if (nEOpac > 0) swapOpacs(eOpac, data, eOpacOff);
      if (nE > 0) swapNodes(eNodes, data, eOff);
      if (nEVals > 0) swapVals(eVals, eValKind, data, eValOff);
      if (nEInst > 0) swapInstOut(eInst, nRInst, frame.instances);
    }
    for (let i = 0; i < invalidators.length; i++) invalidators[i]();
  }

  return {model, expanded: model.expanded.children.length, snapshot, swapIn, swapOut};
}

export function pickHistory() {
  const frames = new Array(16);
  let next = 0, shape, held, spare;

  function reset() {
    for (let i = 0; i < frames.length; i++) {
      releaseFrame(frames[i]);
      frames[i] = undefined;
    }
    releaseFrame(held);
    if (spare !== held) releaseFrame(spare);
    next = 0;
    shape = held = spare = undefined;
  }

  function remember(id, model, passes, rows) {
    if (!id) return;
    let frame = frames[next];
    if (held && frame === held) {
      frame = spare;
      spare = undefined;
      if (!model) {
        if (!frame) frame = {passes: [], instances: [], shape: undefined, expandedVisible: false};
        else if (frame.instances.length > 0) releaseFrame(frame);
        frames[next] = frame;
        next = (next + 1) & 15;
        frame.id = id;
        frame.model = null;
        return;
      }
    } else if (!model) {
      if (!frame) frames[next] = frame = {passes: [], instances: [], shape: undefined, expandedVisible: false};
      else if (frame.instances.length > 0) releaseFrame(frame);
      next = (next + 1) & 15;
      frame.id = id;
      frame.model = null;
      return;
    }
    if (shape?.model !== model || shape.expanded !== model.expanded.children.length) shape = structure(model);
    if (!frame || frame.shape !== shape) {
      releaseFrame(frame);
      frames[next] = frame = {passes: [], instances: [], shape, expandedVisible: false};
    } else {
      frames[next] = frame;
    }
    next = (next + 1) & 15;
    frame.id = id;
    frame.model = model;
    frame.rows = rows;
    const fp = frame.passes, np = passes.length;
    for (let i = 0; i < np; i++) {
      const t = fp[i];
      if (t) copyPanel(passes[i], t);
      else fp[i] = copyPanel(passes[i], undefined);
    }
    fp.length = np;
    shape.snapshot(frame);
  }

  function pin(id) {
    if (held && !frames.includes(held)) {
      releaseFrame(spare);
      spare = held;
    }
    held = id ? frames.find(f => f?.id === id) : undefined;
  }

  function point(resolve, x, y, id, touch = false) {
    if (id == null) return resolve(x, y, undefined, touch);
    if (!id) return null;
    const frame = held?.id === id ? held : frames.find(f => f?.id === id);
    if (!frame?.model || frame.model !== shape?.model) return null;
    frame.shape.swapIn(frame);
    try { return resolve(x, y, frame, touch); }
    finally { frame.shape.swapOut(frame); }
  }

  return {remember, pin, point, reset};
}
