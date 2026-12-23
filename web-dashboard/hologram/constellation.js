import * as THREE from 'three';
import { lightField } from './constellation-light.js';
import { readingText } from './guides.js';

function captionLines(value) {
  if (value.length <= 17) return [value];
  const symbols = Array.from(value);
  if (symbols.length <= 17) return [value];
  const count = Math.min(4, Math.ceil(symbols.length / 17));
  const lines = [];
  while (lines.length < count - 1 && symbols.length) {
    const width = Math.ceil(symbols.length / (count - lines.length));
    const stops = symbols.flatMap((symbol, i) => i && /\s/.test(symbol) ? [i] : []).concat(symbols.length);
    const cut = stops.findLast(i => i <= width) ?? stops.find(i => i <= 18) ?? width;
    lines.push(symbols.splice(0, cut).join(''));
  }
  return symbols.length ? [...lines, symbols.join('')] : lines;
}

function lettering(group, label, item, exhibit) {
  const value = String(item.text ?? '');
  const lines = captionLines(readingText(value, item));
  const series = (exhibit.id === 'daily' || exhibit.kind === 'ribbon') && item.series;
  const title = exhibit.id?.startsWith('home-') && item.series ? item.series
    : [series, item.label].filter(Boolean).join(' · ');
  const subtitle = title && title !== value;
  const longest = lines.length === 1 && !/[\uD800-\uDFFF]/.test(lines[0])
    ? Math.max(lines[0].length, 1)
    : Math.max(...lines.map(line => Array.from(line).length), 1);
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

function exchange(group, start, side, count, t, spread, hanging) {
  const { position, scale } = group;
  if (!start) {
    const entrance = THREE.MathUtils.smoothstep(t, 0.08, 1);
    position.x += side * (hanging ? 3.8 : 11) * (1 - entrance);
    position.y -= 8 * (1 - entrance) * spread;
    position.z += ((hanging ? 30 : 38) - position.z) * (1 - entrance) * spread;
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
    position.y += ((hanging ? 6 : 38) - position.y) * overpass;
    position.z += (11 - position.z) * arc;
    scale.multiplyScalar(1 - 0.68 * overpass);
  } else if (count === 2) {
    const level = hanging ? (side ? 25 : 11) : (side ? 17 : 33);
    position.y += (level - position.y) * sweep;
    position.z += ((side ? 34 : 22) - position.z) * arc;
    scale.multiplyScalar(1 - 0.32 * sweep);
  } else {
    const height = side ? 20.5 : count === 3 ? 22 : hanging ? 16 : 28;
    position.y += (height - position.y) * arc;
    position.z += (side ? -2.8 : 2.8) * arc;
  }
  return 1;
}

const rayInverse = new THREE.Matrix4();
const rayLocal = new THREE.Ray();
const rayPlane = new THREE.Plane(new THREE.Vector3(0, 0, 1), 0);
const rayPoint = new THREE.Vector3();

function reading(kit, index, side) {
  const { root, exhibit, pick, label } = kit;
  const item = exhibit.items[index];
  const group = new THREE.Group();
  group.name = side ? 'Adjacent reading' : 'Reading core';
  group.userData = { readingId: item.id, side, opacity: 1, focus: +!side };
  root.add(group);
  pick(group, item);
  const words = lettering(group, label, item, exhibit);
  const plate=words.find(word=>word.name==='Caption')??words[0];
  group.pickInputs=[plate.position];
  const direction = new THREE.Vector3();
  group.raycast = (caster, hits) => {
    if (!group.visible || !group.userData.opacity) return;
    rayLocal.copy(caster.ray).applyMatrix4(rayInverse.copy(group.matrixWorld).invert());
    rayPlane.constant=-plate.position.z;
    for(let i=0;i<3;i++){
      if(!rayLocal.intersectPlane(rayPlane,rayPoint)) return;
      const x=rayPoint.x-plate.position.x;
      rayPlane.constant=.009*x*x+.006*rayPoint.y*rayPoint.y-plate.position.z;
    }
    const dx=Math.max(0,Math.abs(rayPoint.x-plate.position.x)-8.9);
    const dy=Math.max(0,Math.abs(rayPoint.y)-4.64);
    if(dx*dx+dy*dy>1.55*1.55) return;
    rayPoint.applyMatrix4(group.matrixWorld);
    const distance = rayPoint.distanceTo(caster.ray.origin);
    if (distance >= caster.near && distance <= caster.far) hits.push({ distance, point: rayPoint.clone(), object: group });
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
      group.position.y += arch * (kit.phase.folded && kit.phase.config ? -6 : 6) - spread * 2;
      group.position.z += (clearance - 5) * spread - arch * 8;
    }
    let focus = +!side;
    let opacity = side ? THREE.MathUtils.smoothstep(spread, .6, .87) : 1;
    if (flight) {
      const start = flight.get(item.id);
      const entrance = exchange(group, start, side, exhibit.items.length, t, spread, kit.phase.folded && kit.phase.config);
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
    const wordOpacity = opacity * (.84 + .16 * focus);
    const shiftX = -direction.x * .48;
    for (let i = 0; i < words.length; i++) {
      const word = words[i];
      word.position.x = shiftX * word.position.z;
      word.material.opacity = wordOpacity;
    }
  }
  return { group, side, direction, position, ink:kit.color?.(item,index) ?? '#598dbb' };
}

function inPanel(root,phase,eye,local,objects,rise,spread,flight,t,corner) {
  const frame=phase.config;
  if(!phase.folded || !frame){
    if(frame){
      root.rotation.x=0;
      root.scale.setScalar(1);
      root.position.set(0,10,9);
      eye=local.copy(eye).sub(root.position);
    }
    for(let i=0;i<objects.length;i++) objects[i].position(rise,spread,eye,flight,t);
    return;
  }
  const world=phase.scale.value;
  const tilt=(frame.angle-90)*Math.PI/180;
  const c=Math.cos(tilt),s=Math.sin(tilt);
  const b=(frame.stripMm||0)*.5+1;
  const top=Math.max(b+6,frame.heightMm*frame.hinge-(phase.reservedTop||0)-1);
  const half=frame.widthMm*.5-1;
  const {camera:{position},unitsPerMm}=phase.passes[0];
  const view={x:position.x/unitsPerMm,y:position.y/unitsPerMm,z:position.z/unitsPerMm};
  const h=frame.seat?.y??frame.eyeY??260, d=frame.seat?.z??frame.eyeZ??350;
  const depth=h*s+d*c, normal=view.y*s+view.z*c;
  const x=view.x, v=view.y*c-view.z*s;
  const center=b+(top-b)*.792;
  const n=Math.min(.06*depth,23,.12*normal);
  const k=n/normal, limit=half*.15*(1-k);
  const u=THREE.MathUtils.clamp(0,x*k-limit,x*k+limit);
  const y=THREE.MathUtils.clamp(center+(h*c-d*s-center)*n/depth,
    v*k+(center-.08*(top-b))*(1-k),v*k+(center+.05*(top-b))*(1-k));
  let scale=Math.min(1.53,frame.widthMm*.01195,(top-b)/32);
  const relief=1/Math.max(1,Math.hypot(x-u,v-y)/(.41*(normal-n)));
  local.set((x-u)/scale,22+(v-y)/scale,26+(normal-n)/(scale*relief));
  const rn=relief/normal;
  const cR=(half-x)*rn, cL=(half+x)*rn, cU=(top-v)*rn, cD=(v-b)*rn;
  const nR=half*(1-k)-u+x*k, nL=half*(1-k)+u-x*k, nU=top*(1-k)-y+v*k, nD=y-v*k-b*(1-k);
  const affine=nR>=0 && nL>=0 && nU>=0 && nD>=0;
  for(let oi=0;oi<objects.length;oi++){
    const item=objects[oi];
    item.position(rise,spread,local,flight,t);
    const group=item.group;
    if(!group.visible) continue;
    if(affine){
      const sc=group.scale.x;
      const gx=group.position.x, gy=group.position.y, gz=group.position.z;
      const dx=item.direction.x, dy=item.direction.y, dz=item.direction.z;
      const horiz=Math.hypot(dx,dz);
      let xx, xz, yx, yy, yz, zx, zy, zz;
      if(horiz>0){
        const ih=1/horiz;
        xx=dz*ih; xz=-dx*ih;
        yx=-dx*dy*ih; yy=horiz; yz=-dz*dy*ih;
        zx=dx; zy=dy; zz=dz;
      } else if(dy!==0){
        xx=1; xz=0; yx=0; yy=0; yz=-dy; zx=0; zy=dy; zz=0;
      } else {
        xx=1; xz=0; yx=0; yy=1; yz=0; zx=0; zy=0; zz=1;
      }
      const cx=gx-.55*sc*zx, cy=gy-.55*sc*zy, cz=gz-.55*sc*zz;
      const hx=10.52*sc, hy=6.3*sc, hz=1.55*sc;
      const uxx=hx*xx, uxz=hx*xz;
      const uyx=hy*yx, uyy=hy*yy, uyz=hy*yz;
      const uzx=hz*zx, uzy=hz*zy, uzz=hz*zz;
      const cz26=cz-26;
      const rMax=cx+cR*cz26+Math.abs(uxx+cR*uxz)+Math.abs(uyx+cR*uyz)+Math.abs(uzx+cR*uzz);
      if(rMax>0) scale=Math.min(scale,nR/rMax);
      const lMax=-cx+cL*cz26+Math.abs(-uxx+cL*uxz)+Math.abs(-uyx+cL*uyz)+Math.abs(-uzx+cL*uzz);
      if(lMax>0) scale=Math.min(scale,nL/lMax);
      const uMax=cy-22+cU*cz26+Math.abs(cU*uxz)+Math.abs(uyy+cU*uyz)+Math.abs(uzy+cU*uzz);
      if(uMax>0) scale=Math.min(scale,nU/uMax);
      const dMax=22-cy+cD*cz26+Math.abs(cD*uxz)+Math.abs(-uyy+cD*uyz)+Math.abs(-uzy+cD*uzz);
      if(dMax>0) scale=Math.min(scale,nD/dMax);
    } else {
      for(let i=0;i<8;i++){
        corner.set(i&1?10.52:-10.52,i&2?6.3:-6.3,i&4?1:-2.1);
        corner.multiplyScalar(group.scale.x).applyQuaternion(group.quaternion).add(group.position);
        const r=rn*(corner.z-26);
        const dx=corner.x-x*r, dy=corner.y-22-v*r;
        const right=dx+half*r, left=-dx+half*r, up=dy+top*r, down=-dy-b*r;
        if(right>0) scale=Math.min(scale,nR/right);
        if(left>0) scale=Math.min(scale,nL/left);
        if(up>0) scale=Math.min(scale,nU/up);
        if(down>0) scale=Math.min(scale,nD/down);
      }
    }
  }
  root.rotation.x=-tilt;
  root.scale.set(scale,scale,relief*scale).multiplyScalar(unitsPerMm/world);
  root.position.set(u,y*c+n*s-(22*c+26*s*relief)*scale,-y*s+n*c-(26*c*relief-22*s)*scale).multiplyScalar(unitsPerMm/world);
  root.position.z+=eye.z-position.z/world;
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
  const local=new THREE.Vector3(), corner=new THREE.Vector3();
  let cached = false;
  let pExp, pEnabled, pFolded, pHasFrame, pEx, pEy, pEz;
  let pWorld, pAngle, pStrip, pHeight, pHinge, pTop, pWidth, pVx, pVy, pVz, pUnits, pH, pD;
  return function update(expansion, spin, eye, flight, progress = 1) {
    uniforms.turn.value = spin;
    const enabled = !!phase.enabled;
    const t = enabled && flight && progress < 1 ? THREE.MathUtils.smoothstep(progress, 0, 1) : 1;
    const frame = phase.config;
    const folded = !!phase.folded;
    const hasFrame = !!frame;
    const ex = eye.x, ey = eye.y, ez = eye.z;
    if (t === 1) {
      if (folded && hasFrame) {
        const world = phase.scale.value;
        const angle = frame.angle;
        const strip = frame.stripMm || 0;
        const height = frame.heightMm;
        const hinge = frame.hinge;
        const reserved = phase.reservedTop || 0;
        const width = frame.widthMm;
        const {camera:{position:view},unitsPerMm} = phase.passes[0];
        const vx = view.x, vy = view.y, vz = view.z;
        const h = frame.seat?.y ?? frame.eyeY ?? 260;
        const d = frame.seat?.z ?? frame.eyeZ ?? 350;
        if (cached && pExp === expansion && pEnabled === enabled && pFolded && pHasFrame
          && pEx === ex && pEy === ey && pEz === ez
          && pWorld === world && pAngle === angle && pStrip === strip && pHeight === height
          && pHinge === hinge && pTop === reserved && pWidth === width
          && pVx === vx && pVy === vy && pVz === vz && pUnits === unitsPerMm && pH === h && pD === d) return;
        pWorld = world; pAngle = angle; pStrip = strip; pHeight = height;
        pHinge = hinge; pTop = reserved; pWidth = width;
        pVx = vx; pVy = vy; pVz = vz; pUnits = unitsPerMm; pH = h; pD = d;
      } else if (cached && pExp === expansion && pEnabled === enabled && pFolded === folded && pHasFrame === hasFrame
        && pEx === ex && pEy === ey && pEz === ez) {
        return;
      }
      pExp = expansion; pEnabled = enabled; pFolded = folded; pHasFrame = hasFrame;
      pEx = ex; pEy = ey; pEz = ez;
    } else {
      cached = false;
    }
    const rise = THREE.MathUtils.smoothstep(expansion, 0, .82);
    const spread = THREE.MathUtils.smoothstep(expansion, .17, 1);
    inPanel(root,phase,eye,local,objects,rise,spread,t < 1 ? flight : null,t,corner);
    field(expansion, t, enabled);
    if (t === 1) cached = true;
  };
}
