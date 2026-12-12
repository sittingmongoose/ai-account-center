import * as THREE from 'three';
import { lightField } from './constellation-light.js';

function captionLines(value) {
  const symbols = Array.from(value);
  if (symbols.length <= 17) return [value];
  const count = Math.min(4, Math.ceil(symbols.length / 17));
  const lines = [];
  while (lines.length < count - 1) {
    const width = Math.ceil(symbols.length / (count - lines.length));
    let cut = width;
    while (cut > width * 0.65 && !/\s/.test(symbols[cut])) cut--;
    if (cut <= width * 0.65) cut = width;
    lines.push(symbols.splice(0, cut).join(''));
  }
  lines.push(symbols.join(''));
  return lines;
}

function lettering(group, label, item, exhibit) {
  const value = String(item.text ?? '');
  const lines = captionLines(value);
  const series = (exhibit.id === 'daily' || exhibit.kind === 'ribbon') && item.series;
  const title = exhibit.id?.startsWith('home-') && item.series ? item.series
    : [series, item.label].filter(Boolean).join(' · ');
  const subtitle = title && title !== value;
  const longest = Math.max(...lines.map(line => Array.from(line).length), 1);
  const height = Math.min(6.3, (subtitle ? 6.8 : 10) / lines.length, 53 / longest);
  const words = [];
  function write(text, y, width, lineHeight, exact) {
    const word = label(text, width, lineHeight, { color: exact ? '#fff7e9' : '#b5eaff', fit: true });
    const canvas = word.material.map?.image;
    if (canvas?.getContext) {
      const ctx = canvas.getContext('2d');
      const fit = canvas.width - 18;
      const font = size => (exact ? '480 ' : '560 ') + size + 'px "Instrument Sans", system-ui, sans-serif';
      const size = Math.round(canvas.height * .73);
      ctx.font = font(size);
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      ctx.font = font(Math.max(12, Math.floor(size * Math.min(1, fit / Math.max(1, ctx.measureText(text).width)))));
      ctx.fillText(text, canvas.width / 2, canvas.height / 2 + 3, fit);
      word.material.map.needsUpdate = true;
    }
    word.material.depthTest = false;
    word.material.depthWrite = false;
    word.renderOrder = 60;
    word.position.set(0, y, exact ? .85 : -.95);
    word.name = exact ? 'Measurement' : 'Caption';
    group.add(word);
    words.push(word);
  }
  lines.forEach((line, i) => {
    const y = (subtitle ? 1.34 : 0) + ((lines.length - 1) / 2 - i) * height * 0.88;
    write(line, y, 19.6, height, true);
  });
  if (subtitle) write(title, -3.38, 18.5, 3.05, false);
  return words;
}

export function constellationFlight(previousExpandedGroup) {
  if (!previousExpandedGroup?.visible) return null;
  const flight = new Map();
  for (const group of previousExpandedGroup.children) {
    const { readingId, side, opacity, focus } = group.userData;
    if (readingId === undefined || !group.visible) continue;
    flight.set(readingId, { position: group.position.clone(), scale: group.scale.x, side, opacity, focus });
  }
  return flight.size ? flight : null;
}

function exchange(group, start, side, count, t, spread) {
  const { position, scale } = group;
  if (!start) {
    const entrance = THREE.MathUtils.smoothstep(t, 0.08, 1);
    position.x += side * 11 * (1 - entrance);
    position.y -= 8 * (1 - entrance) * spread;
    position.z += (38 - position.z) * (1 - entrance) * spread;
    scale.multiplyScalar(entrance);
    return entrance;
  }
  const travel = Math.min(1, start.position.distanceTo(position) / 24);
  const arc = 4 * t * (1 - t) * travel * spread;
  const sweep = arc * (2 - arc);
  position.lerpVectors(start.position, position, t);
  scale.setScalar(start.scale + (scale.x - start.scale) * t);
  if (side && start.side && side !== start.side) {
    const overpass = sweep + (1 - sweep) * arc;
    position.y += (38 - position.y) * overpass;
    position.z += (11 - position.z) * arc;
    scale.multiplyScalar(1 - 0.68 * overpass);
  } else if (count === 2) {
    position.y += ((side ? 17 : 33) - position.y) * sweep;
    position.z += ((side ? 34 : 22) - position.z) * arc;
    scale.multiplyScalar(1 - 0.32 * sweep);
  } else {
    const height = side ? 20.5 : count === 3 ? 22 : 28;
    position.y += (height - position.y) * arc;
    position.z += (side ? -2.8 : 2.8) * arc;
  }
  return 1;
}

function reading(kit, index, side) {
  const { root, exhibit, pick, label } = kit;
  const item = exhibit.items[index];
  const group = new THREE.Group();
  group.name = side ? 'Adjacent reading' : 'Reading core';
  group.userData = { readingId: item.id, side, opacity: 1, focus: +!side };
  root.add(group);
  pick(group, item);
  const words = lettering(group, label, item, exhibit);
  const direction = new THREE.Vector3();
  const inverse = new THREE.Matrix4();
  const ray = new THREE.Ray();
  const plane = new THREE.Plane(new THREE.Vector3(0, 0, 1), 0);
  const point = new THREE.Vector3();
  group.raycast = (caster, hits) => {
    if (!group.visible || !group.userData.opacity) return;
    ray.copy(caster.ray).applyMatrix4(inverse.copy(group.matrixWorld).invert());
    if (!ray.intersectPlane(plane, point) || Math.abs(point.x) > 10 || Math.abs(point.y) > 6.2) return;
    point.applyMatrix4(group.matrixWorld);
    const distance = point.distanceTo(caster.ray.origin);
    if (distance >= caster.near && distance <= caster.far) hits.push({ distance, point: point.clone(), object: group });
  };
  function position(rise, spread, eye, flight, t) {
    const lift = side ? spread : rise;
    group.visible = lift > 0;
    if (!group.visible) return;
    group.scale.setScalar(lift * (side ? .59 : 1));
    group.position.set(0, 16 + rise * 6, 14 + rise * 12);
    if (side) {
      const arch = Math.sin(spread * Math.PI);
      const oblique = -side * eye.x / Math.hypot(eye.x, eye.z - 26);
      const clearance = 12.5 * THREE.MathUtils.smoothstep(oblique, .16, .67);
      group.position.x = side * spread * 25.6;
      group.position.y += arch * 6 - spread * 2;
      group.position.z += (clearance - 5) * spread - arch * 8;
    }
    let focus = +!side;
    let opacity = side ? THREE.MathUtils.smoothstep(spread, .6, .87) : 1;
    if (flight) {
      const start = flight.get(item.id);
      const entrance = exchange(group, start, side, exhibit.items.length, t, spread);
      if (start) {
        focus = start.focus + (focus - start.focus) * t;
        opacity = start.opacity + (opacity - start.opacity) * t;
      } else opacity *= THREE.MathUtils.smoothstep(entrance, .02, .8);
    }
    group.visible = opacity > 0;
    direction.subVectors(eye, group.position).normalize();
    group.rotation.set(-Math.asin(direction.y), Math.atan2(direction.x, direction.z), 0, 'YXZ');
    group.userData.opacity = opacity;
    group.userData.focus = focus;
    for (const word of words) {
      word.position.x = -direction.x * word.position.z * .48;
      word.material.opacity = opacity * (.84 + .16 * focus);
    }
  }
  return { group, side, position };
}

export function constellation(kit) {
  const { root, exhibit, selected, style, phase } = kit;
  const count = exhibit.items.length;
  const index = exhibit.items.findIndex(item => item.id === selected);
  if (index < 0) return () => {};
  const uniforms = {
    turn: { value: 0 }, clockTime: phase.time, motion: { value: 1 }, scan: { value: 1 },
  };
  const objects = [reading(kit, index, 0)];
  if (count > 2) objects.push(reading(kit, (index + count - 1) % count, -1));
  if (count > 1) objects.push(reading(kit, (index + 1) % count, 1));
  const field = lightField(root, objects, uniforms, style);
  return function update(expansion, spin, eye, flight, progress = 1) {
    const rise = THREE.MathUtils.smoothstep(expansion, 0, .82);
    const spread = THREE.MathUtils.smoothstep(expansion, .17, 1);
    uniforms.turn.value = spin;
    const t = phase.enabled && flight && progress < 1 ? THREE.MathUtils.smoothstep(progress, 0, 1) : 1;
    for (const object of objects) object.position(rise, spread, eye, t < 1 ? flight : null, t);
    field(expansion, t, phase.enabled);
  };
}
