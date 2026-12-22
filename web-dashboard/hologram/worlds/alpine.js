import * as THREE from 'three';
import { glacier } from './alpine-ice.js';
import { measuredSide } from '../eye.js';
import { artwork } from './artwork.js';
import { illuminate } from './alpine-trace.js';

const { smoothstep } = THREE.MathUtils;
const floor = .6, reach = 31.4;
export const tallest = floor + reach;
const seatRake = .105;
const extraRelief = .17;
const back = 16;
const travel = back*extraRelief/(1+extraRelief);
const seatRise = 1+.45*seatRake;

function timeline({ items, max, unit }) {
  const lanes = new Map();
  let start = Infinity, end = -Infinity;
  for (const item of items) {
    if (!lanes.has(item.series)) lanes.set(item.series, []);
    lanes.get(item.series).push(item);
    start = Math.min(start, item.at);
    end = Math.max(end, item.end ?? item.at);
    max = Math.max(max, item.value ?? 0);
  }
  const x = t => start === end ? 0 : 70 * ((t - start) / (end - start) - .5);
  const y = v => v === null ? .12 : floor + reach * (v / max);
  const limit = unit === '%' ? Math.fround(y(100)) : 64;
  return [...lanes.values()].map((lane, index) => {
    const width = 22 / lanes.size;
    const back = -16 + width * index;
    const z = back + .33 * width;
    const points = lane.sort((a,b) => a.at - b.at).map(item => ({
      item, x: item.end == null ? x(item.at) : (x(item.at) + x(item.end)) / 2,
      y: y(item.value), z,
    }));
    const spans = [];
    for (const [i, point] of points.entries()) {
      const { item, x: px, y: py } = point;
      const prev = points[i - 1], next = points[i + 1];
      const measured = item.value !== null;
      const left = measured && prev && prev.item.value !== null;
      const right = measured && next && next.item.value !== null;
      if (item.end != null) {
        spans.push({ a: x(item.at), b: x(item.end), low: py, high: py, item });
      } else if (!left && !right) {
        const half = Math.min(.38, prev ? (px - prev.x) * .32 : Infinity, next ? (next.x - px) * .32 : Infinity);
        spans.push({ a: px - half, b: px + half, low: py, high: py, item, isolated: true });
      } else if (right) {
        const b = (px + next.x) / 2, mid = (py + next.y) / 2;
        const forecast = item.state === 'projected' || next.item.state === 'projected';
        spans.push({ a: px, b, low: py, high: mid, item, forecast },
          { a: b, b: next.x, low: mid, high: next.y, item: next.item, forecast });
      }
    }
    return { points, spans, limit, z, width, back, index, count: lanes.size };
  });
}

function rockAndIce(kit, ink, limit, focus, growth, depth) {
  return new THREE.ShaderMaterial({
    transparent: true, depthWrite: true, shadowSide: THREE.DoubleSide,
    uniforms: {
      iceSlant: { value:kit.iceSlant },
      focus, growth, viewer: { value: kit.terrainEye }, depth: { value: depth }, seconds: kit.phase.time, limit: { value: limit },
      granite: { value:kit.textures?.acquire?.('strata') ?? null },
      graniteRelief: { value:kit.textures?.acquire?.('strata-relief') ?? null },
      caustic: { value:kit.textures?.acquire?.('caustic') ?? null },
      tint: { value: new THREE.Color(ink) },
      finish: { value: ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style) },
    },
    ...artwork.alps.ice,
  });
}

function ridgePicker(mesh,rest,spans,reveal) {
  const { geometry } = mesh;
  const index = geometry.index.array;
  const ordered = spans.every(({a,b},i)=>a<=b && (!i || spans[i-1].b<=a));
  const ray = new THREE.Ray(), inverse = new THREE.Matrix4();
  const bounds = new THREE.Box3();
  function boundary(first,pad) {
    bounds.copy(geometry.boundingBox).expandByScalar(pad);
    let lo = 0, hi = index.length/3;
    while (lo < hi) {
      const mid = (lo+hi) >>> 1, i = mid*3;
      const a = rest[3*index[i]], b = rest[3*index[i+1]], c = rest[3*index[i+2]];
      if (first) bounds.max.x = Math.max(a,b,c)+pad;
      else bounds.min.x = Math.min(a,b,c)-pad;
      if (ray.intersectsBox(bounds) === first) hi = mid;
      else lo = mid+1;
    }
    return lo*3;
  }
  return (caster,hits) => {
    reveal?.();
    const { start,count } = geometry.drawRange;
    if (!ordered || start !== 0 || count !== Infinity) return THREE.Mesh.prototype.raycast.call(mesh,caster,hits);
    ray.copy(caster.ray).applyMatrix4(inverse.copy(mesh.matrixWorld).invert());
    if (!ray.intersectsBox(geometry.boundingBox)) return;
    const pad = 64*Number.EPSILON*(ray.origin.length()+geometry.boundingSphere.radius);
    const left = boundary(true,pad), right = boundary(false,pad);
    if (left >= right) return;
    geometry.setDrawRange(left,right-left);
    try { THREE.Mesh.prototype.raycast.call(mesh,caster,hits); }
    finally { geometry.setDrawRange(start,count); }
  };
}

function range(kit, lane, budget) {
  const { index, limit } = lane;
  const ink = kit.color({ ...lane.points[0].item, state: 'measured' }, index);
  const { geometry, rest, lines, pick, reveal } = glacier(lane,budget);
  kit.envelope.include(rest);
  geometry.boundingSphere.radius *= 1.06;
  const focus = { value: 1 };
  const growth = { value: 1 };
  const mountain = new THREE.Mesh(geometry, rockAndIce(kit,ink,limit,focus,growth,lane.z));
  mountain.name = 'Alpine ridge';
  mountain.renderOrder = -1;
  kit.terrain.add(mountain);
  mountain.castShadow = mountain.receiveShadow = true;
  kit.pick(mountain,pick);
  const trace = illuminate(kit,lane,lines,ink,focus,growth);
  const delay = .065*index;
  const rise = x => smoothstep((kit.vertexMotion ? growth.value : replay) - .59 * Math.max(0,(x+35)/70), 0, .38);
  let replay = 1, previous;
  if (kit.vertexMotion) {
    mountain.pickInputs=[growth];
    const hits = geometry.attributes.position;
    geometry.setAttribute('position',new THREE.BufferAttribute(rest,3));
    mountain.getVertexPosition = (index,point) => point.fromBufferAttribute(hits,index);
  }
  mountain.raycast = ridgePicker(mountain,rest,lane.spans,kit.vertexMotion ? ()=>reveal(rise) : null);
  kit.animate(t => {
    replay = (t-delay)/(1-delay);
    mountain.visible = replay > 0;
    if (kit.vertexMotion) growth.value = replay;
    else if (previous!==replay) {
      reveal(rise);
      previous=replay;
    }
    trace(rise,replay);
  });
}

function iceEnvelope() {
  const radii = new Float64Array(36);
  const bands = Array.from(radii,()=>new THREE.Box3());
  const point = new THREE.Vector3();
  const roof = [];
  return {
    roof,
    include(vertices) {
      for (let i = 0; i < vertices.length; i += 3) {
        const h = vertices[i+1];
        const j = Math.ceil(seatRise*h);
        bands[j].expandByPoint(point.fromArray(vertices,i));
        const x = vertices[i]-seatRake*h, z = vertices[i+2]+.424*seatRake*h;
        const reach = Math.max(Math.abs(z),z+travel);
        radii[j] = Math.max(radii[j],x*x+reach*reach);
      }
    },
    settle() {
      for (const band of bands) {
        if (band.isEmpty()) continue;
        const {min,max} = band;
        for (let i=0;i<4;i++) roof.push(new THREE.Vector3(i&1 ? max.x:min.x,max.y,i&2 ? max.z:min.z));
      }
      bands.length=0;
      for (let i=0;i<radii.length;i++) radii[i] = Math.sqrt(radii[i]);
    },
    gain(phase) {
      const { config, floorExtent, reservedTop } = phase;
      const scale = phase.scale.value;
      const half = config.widthMm*.482;
      const lean = (measuredSide+half)/150;
      let across = 1, radius = 1;
      for (let h=0;h<radii.length;h++) {
        radius = Math.max(radius,radii[h]);
        if (radii[h]) across = Math.max(across,radii[h]+lean*h);
      }
      const ceiling = config.heightMm*config.hinge-reservedTop-1.5;
      const tilt = (config.angle-90)*Math.PI/180;
      const s = Math.sin(tilt), c = Math.cos(tilt);
      const room = (y,z) => (ceiling*(y*s+z*c)/scale+18.8*(y-ceiling*c)) /
        (34.6*(z+ceiling*s)+radius*(y-ceiling*c));
      const upper = Math.min(room(150,120),room(150,680),room(680,120),room(680,680));
      const width = half/(scale*across);
      const depth = (floorExtent-20)/radius;
      return Math.max(0,Math.min(extraRelief,width-1,depth-1,upper-1))*(1-(phase.closeup ?? 0));
    },
  };
}

export function alpine(kit) {
  const lanes = timeline(kit.exhibit);
  const group = new THREE.Group(), terrain = new THREE.Group(), overlays = new THREE.Group();
  const terrainEye = new THREE.Vector3(0,28,100);
  const iceSlant = new THREE.Vector4(0,0,0,1);
  const envelope = iceEnvelope();
  const field = kit.phase.iceScale = { value:new THREE.Vector2(1,0) };
  terrain.matrixAutoUpdate = false;
  kit.prepareView(view => {
    const {folded,config}=kit.phase;
    const rake = folded && config?.tabletop ? (config.seat ? -seatRake : -.203) : 0;
    const natural = folded && config?.tabletop && config.seat;
    const gain = natural && kit.phase.floorExtent ? envelope.gain(kit.phase) : 0;
    const scale = 1+gain;
    terrain.matrix.makeScale(scale,scale,scale);
    const e = terrain.matrix.elements;
    e[4] = rake;
    e[5] = 1 - .45 * rake;
    e[6] = -.424 * rake;
    iceSlant.set(e[4],e[5]-1,e[6],1/e[5]);
    e[4] *= scale;
    e[5] *= scale;
    e[6] *= scale;
    e[14] = gain*back;
    field.value.set(1/scale,e[14]);
    terrain.matrixWorldNeedsUpdate = true;
    const y = view.y/e[5];
    terrainEye.set((view.x-y*e[4])/scale,y,(view.z-y*e[6]-e[14])/scale);
  });
  kit.root.add(group);
  group.add(terrain,overlays);
  group.raycast = (caster, hits) => {
    const traces = caster.intersectObjects(overlays.children);
    const visible = traces.filter(hit => hit.object.visible);
    visible.sort((a,b) => b.object.renderOrder - a.object.renderOrder);
    if (visible.length) hits.push(visible[0]);
    else caster.intersectObjects(terrain.children,true,hits);
    return false;
  };
  for (const lane of lanes) range({ ...kit, terrain, terrainEye, iceSlant, overlays, envelope },lane,Math.floor(42000/lanes.length));
  envelope.settle();
}
