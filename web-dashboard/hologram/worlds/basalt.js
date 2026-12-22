import * as THREE from 'three';
import { measureBounds } from '../subject.js';

export const turn = Math.PI * 2;
export const polar = (a, r, y) => [r * Math.sin(a), y, -r * Math.cos(a)];

export function sectors(kit) {
  const { items, max } = kit.exhibit;
  const arcs = [];
  let lane = 0, start = 0;
  if (!(max > 0)) return arcs;
  items.forEach((item, i) => {
    if (item.state === 'unavailable' || !Number.isFinite(item.value) || item.value <= 0) return;
    let share = item.value / max;
    if (start >= 1 && start + share > start) {
      lane++;
      start = 0;
    }
    while (share > 0) {
      const split = start + share > 1 + 1e-12;
      const width = split ? 1 - start : share;
      arcs.push({ item, lane, start: start * turn, width: width * turn,
        color: new THREE.Color(kit.color(item, i)), active: +(kit.selected === item.id) });
      if (!split) {
        start += width;
        break;
      }
      lane++;
      start = 0;
      share -= width;
    }
  });
  const lanes = lane + 1;
  for (const arc of arcs) {
    arc.inner = 12.6 + 9 * arc.lane / lanes;
    arc.outer = arc.inner + 8.8 / lanes;
    arc.channel = arc.width < turn - 1e-12 && arc.width > .018 ? Math.min(.004,arc.width*.04) : 0;
  }
  return arcs;
}

function rockBuffer() {
  const positions = [], surface = [], dye = [], edges = [], indices = [], owners = [];
  function vertex(p, moss, shade, arc, offset, rail = 0) {
    const i = positions.length / 3;
    positions.push(...p);
    surface.push(moss, shade, rail, arc?.active ?? 0);
    dye.push(...(arc?.color ?? [0,0,0]));
    const seam = arc && arc.width < turn - 1e-12;
    edges.push(seam ? offset : 9, seam ? arc.width-offset : 9, arc ? arc.start+offset : -1);
    return i;
  }
  function quad(a,b,c,d,item) {
    indices.push(a,b,c, a,c,d);
    if (item) owners.push(item,item);
  }
  function mesh(kit, material, name, scenery = false, resolve) {
    const geo = new THREE.BufferGeometry();
    for (const [key, data, size] of [['position',positions,3],['surface',surface,4],['dye',dye,3],['edges',edges,3]]) {
      geo.setAttribute(key, new THREE.Float32BufferAttribute(data,size));
    }
    geo.setIndex(indices);
    const rock = new THREE.Mesh(geo,material);
    rock.name = name;
    rock.userData.unlit = true;
    if (scenery) {
      rock.userData.light = true;
      rock.raycast = () => {};
    } else {
      kit.pick(rock, resolve ?? (hit => owners[hit.faceIndex]));
    }
    kit.root.add(rock);
    return rock;
  }
  return { vertex, quad, mesh, indices, positions };
}

function shelf(arc, offset, buffer, dense) {
  const a=arc.start+offset;
  const seam=arc.channel && ((offset === 0 && !arc.openStart) || (offset === arc.width && !arc.openEnd));
  const surface=4.15;
  function point(t,altitude,rail,bevel=0) {
    const r=arc.inner+(arc.outer-arc.inner)*t;
    const y=seam && !rail ? -.18 : altitude;
    return buffer.vertex(polar(a,r,y),t,bevel,arc,offset,rail);
  }
  if (dense) return [
    point(.03,-.65,0),point(0,surface-.11,0),point(.018,surface,1),point(.98,surface,1),
    point(1,surface-.11,0),point(.986,-.65,0),
  ];
  return [
    point(.115,-.65,0),point(.095,.38,0,.26),point(.021,surface-.49,0,.35),
    point(0,surface-.23,0,.48),point(.019,surface-.04,0,.94),
    point(.039,surface,.98,1),point(.634,surface,1,1),point(.956,surface,1,1),
    point(.988,surface-.09,0,.94),point(1,surface-.25,0,.53),
    point(.997,surface-.45,0,.37),point(.937,.39,0,.19),point(.897,-.65,0),
  ];
}

function cut(buffer, arc, offset, row) {
  const floor = row.slice(1,-1).map(index => {
    const x = buffer.positions[index*3], z = buffer.positions[index*3+2];
    return buffer.vertex([x,-.65,z],0,.4,arc,offset);
  });
  for (let j = 1; j < floor.length; j++) {
    buffer.quad(row[j],floor[j-1],floor[j],row[j+1],arc.item);
  }
}

export function island(kit, arcs, material) {
  const buffer = rockBuffer(), strips = [];
  const dense = arcs.length > 700;
  const ends = new Map(arcs.map(arc => [arc.lane,arc.start+arc.width]));
  for (const arc of arcs) {
    arc.firstVertex = buffer.positions.length / 3;
    const count = Math.max(1, Math.ceil(arc.width * 64));
    const open = ends.get(arc.lane) < turn - 1e-12;
    arc.openStart = open && arc.start === 0;
    arc.openEnd = open && arc.start+arc.width === ends.get(arc.lane);
    let last = shelf(arc,0,buffer,dense);
    if (arc.openStart) cut(buffer,arc,0,last);
    let previous = 0;
    const offsets = Array.from({length:count},(_,i) => arc.channel+(arc.width-2*arc.channel)*(i+1)/count);
    offsets[count-1] = arc.width-arc.channel;
    if (arc.channel) {
      offsets.unshift(arc.channel);
      offsets.push(arc.width);
    }
    for (const offset of offsets) {
      const row = shelf(arc,offset,buffer,dense);
      for (let j = 1; j < row.length; j++) buffer.quad(last[j-1],row[j-1],row[j],last[j],arc.item);
      strips.push({ arc, start: arc.start+previous, end: arc.start+offset, row, last, stop: buffer.indices.length });
      previous = offset;
      last = row;
    }
    if (arc.openEnd) cut(buffer,arc,arc.width,last);
    arc.endVertex = buffer.positions.length / 3;
  }
  const rock = buffer.mesh(kit,material,'Caldera');
  rock.userData.crosses = rock.userData.wades = true;
  const geo = rock.geometry;
  measureBounds(geo);
  geo.computeBoundingSphere();
  const { position, edges, surface } = geo.attributes;
  kit.onSelection?.(id=>{
    for (const arc of arcs) {
      const selected = +(arc.item.id===id);
      if (selected===arc.active) continue;
      arc.active=selected;
      for (let i=arc.firstVertex; i<arc.endVertex; ++i) surface.setW(i,selected);
      surface.needsUpdate=true;
    }
  });
  const originals = [position,edges].map(attr => attr.array.slice());
  const tipBuffer = rockBuffer();
  const tipRow = shelf(arcs[0],0,tipBuffer,dense);
  cut(tipBuffer,arcs[0],0,tipRow);
  let moving;
  const tip = tipBuffer.mesh(kit,material,'Leading edge',false,() => moving?.arc.item);
  tip.frustumCulled = false;
  const attrs = tip.geometry.attributes;
  function adjust(strip, angle) {
    const ratio = (angle-strip.start)/(strip.end-strip.start);
    for (let j = 0; j < strip.row.length; j++) {
      const from = strip.last[j]*3, to = strip.row[j]*3;
      const [xyz, limits] = originals;
      const r = Math.hypot(xyz[to],xyz[to+2]);
      const y = THREE.MathUtils.lerp(xyz[from+1],xyz[to+1],ratio);
      position.setXYZ(strip.row[j],r*Math.sin(angle),y,-r*Math.cos(angle));
      for (let k = 0; k < 2; k++) edges.array[to+k] = THREE.MathUtils.lerp(limits[from+k],limits[to+k],ratio);
      edges.setZ(strip.row[j],Math.fround(angle));
      attrs.position.copyAt(j,position,strip.row[j]);
      const lower = strip.row.length+j-1;
      const base = j > 0 && j < strip.row.length-1;
      if (base) attrs.position.setXYZ(lower,r*Math.sin(angle),-.65,-r*Math.cos(angle));
      for (const name of ['edges','dye','surface']) {
        attrs[name].copyAt(j,geo.attributes[name],strip.row[j]);
        if (base && name !== 'surface') attrs[name].copyAt(lower,geo.attributes[name],strip.row[j]);
      }
      if (base) attrs.surface.setW(lower,strip.arc.active);
    }
    for (const attr of Object.values(attrs)) attr.needsUpdate = true;
    tip.geometry.computeBoundingSphere();
    position.needsUpdate = edges.needsUpdate = true;
  }
  kit.animate(t => {
    if (moving) {
      const start = moving.row[0]*3, end = start+moving.row.length*3;
      position.array.set(originals[0].subarray(start,end),start);
      edges.array.set(originals[1].subarray(start,end),start);
      position.needsUpdate = edges.needsUpdate = true;
    }
    const sweep = Math.min(1,t/.62)*turn;
    moving = sweep < turn ? strips.find(s => s.end >= sweep && s.start < sweep) : undefined;
    tip.visible = !!moving;
    tip.geometry.setDrawRange(0,moving ? tip.geometry.index.count : 0);
    if (moving) {
      adjust(moving,sweep);
      geo.setDrawRange(0,moving.stop);
    } else {
      geo.setDrawRange(0,sweep <= 0 ? 0 : geo.index.count);
    }
  });
}
