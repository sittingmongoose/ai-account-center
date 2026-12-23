import { prepareLayout } from './scene-view.js';
import { artwork } from './artwork.js';
import * as THREE from 'three';
import { fieldNoise } from './farm-light.js';
import { legible, lettersOf, letterWidth, rowsOf, wrapped } from './lettering.js';
import { towerNames } from './skyline.js';
import { readingText } from '../guides.js';

const alloys = [
  [.88,1.01,1.13,.21],
  [1.07,.96,.79,.59],
  [.99,1.02,1.06,.36],
  [.79,.92,.98,.53],
  [1.06,1.01,.91,.28],
];

const painted = [-2.28,-1.72,-1,-.35,-.19,1.97,2.25], halfWidths = [4.22,4.83,4.83,4.83,4.83,4.83,4.56];

function enamel({ foot, divider, head }) {
  const face = new THREE.BufferGeometry(), last = painted.length-1;
  const heights = painted.map((y,i) => i<3 ? y+2.28-foot : i<5 ? y+.27+divider : y-2.25+head);
  const outline = [...painted.keys()].map(i => [i,1]).concat([...painted.keys()].reverse().map(i => [i,-1]));
  face.setAttribute('position', new THREE.Float32BufferAttribute(outline.flatMap(([i,side]) => [side*halfWidths[i],heights[i],0]),3));
  face.setAttribute('enamel', new THREE.Float32BufferAttribute(outline.flatMap(([i,side]) => [side*halfWidths[i],painted[i]]),2));
  face.setIndex(Array.from({ length:last },(_,i) => [i,i+1,2*last-i,i,2*last-i,2*last+1-i]).flat());
  return face;
}

function nameplate(face,focused) {
  const material = new THREE.ShaderMaterial({
    uniforms: { focused },
    transparent: true, blending: THREE.NoBlending, depthWrite: true,
    vertexShader: `
      attribute vec2 enamel;
      varying vec2 panel;
      void main(){
        panel=enamel;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader: `
      uniform float focused;
      varying vec2 panel;
      void main(){
        float x=abs(panel.x), y=panel.y;
        float edge=min(min(4.83-x,min(2.25-y,2.28+y)),min(6.81-x-y,6.51-x+y)*.71);
        float aa=max(.012,fwidth(y));
        vec3 lacquer=mix(vec3(.02,.06,.09),vec3(.2,.04,.014),focused);
        vec3 title=mix(vec3(.8,.69,.51),vec3(.96,.68,.29),focused)*(.96+.06*y);
        vec3 paint=mix(lacquer*(.94+.18*y),title,smoothstep(-.27-aa,-.27+aa,y));
        vec3 trim=mix(vec3(.28,.18,.09),vec3(1.26,.87,.4),smoothstep(.01,.092,edge));
        paint=mix(paint,trim*.8,(1.-smoothstep(.02,.02+aa,abs(y+.27)))*.7);
        vec3 color=mix(trim,paint,smoothstep(.126-aa,.126+aa,edge));
        float rivet=length(vec2(x-4.32,y+1.23));
        color=mix(color,trim*(1.2+3.*(y+1.23)),1.-smoothstep(.08,.13+aa,rivet));
        gl_FragColor=vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const plate = new THREE.Mesh(face,material);
  plate.renderOrder = -9;
  plate.position.z = -.055;
  plate.name = 'Enamel nameplate';
  Object.assign(plate.userData,{ unlit:true, crosses:true });
  return plate;
}

export const catwalkLamp = { x: -5, z: -2.1, width: .24, height: .28, base: 28.22, stanchion: .13, seat: .025, stringer: { y: 27.57, z: .74 } };

function steelwork(style) {
  const positions = [], normals = [], surfaces = [], indices = [];
  const box = new THREE.BoxGeometry();
  const matrix = new THREE.Matrix4(), vector = new THREE.Vector3();
  function add(shape, surface, x, y, z, w = 1, h = 1, d = 1, tilt = 0, yaw = 0) {
    const first = surfaces.length;
    const { position, normal } = shape.attributes;
    matrix.makeRotationFromEuler(new THREE.Euler(0, yaw, tilt, 'YXZ'));
    for (let i = 0; i < position.count; i++) {
      vector.set(position.getX(i)*w, position.getY(i)*h, position.getZ(i)*d).applyMatrix4(matrix);
      positions.push(vector.x+x, Math.max(0,vector.y+y), vector.z+z);
      vector.fromBufferAttribute(normal, i).transformDirection(matrix);
      normals.push(vector.x, vector.y, vector.z);
      surfaces.push(surface);
    }
    for (const i of shape.index.array) indices.push(first+i);
  }
  const sides = style === 'sculpted' ? 24 : 48;
  function course(surface, bottom, top, r, upper = r, open = false) {
    const gap = surface === 4 ? .54 : 0;
    const shape = new THREE.CylinderGeometry(upper, r, top-bottom, sides, 1, open, gap, 2*Math.PI-2*gap);
    add(shape, surface, 0, (bottom+top)/2, 0);
    shape.dispose();
  }
  course(1, 0, .74, 4.62, 4.54);
  course(2, .74, 1, 4.47);
  course(0, 1, 24.3, 4.3, 4.3, true);
  course(2, 24.27, 24.56, 4.56);
  course(3, 24.56, 26.68, 4.52, .86, true);
  course(2, 26.68, 27.13, .91);
  course(3, 27.13, 27.32, 1.03, .66);
  for (let i = 0; i < 16; i++) {
    const a = (i+.5)*Math.PI/8;
    add(box, 2, 2.69*Math.sin(a), 25.64, 2.69*Math.cos(a), 4.22, .07, .067, -.524, a-Math.PI/2);
    if (Math.abs(Math.sin(a)) < .3 && Math.cos(a) > 0) continue;
    add(box, 2, 4.32*Math.sin(a), 12.64, 4.32*Math.cos(a), .11, 23.3, .14, 0, a);
  }
  for (const side of [-1,1]) {
    add(box, 2, side*1.19, 11.4, 4.14, .13, 20.9, .22);
    add(box, 7, side*2.1, 24.18, 4.63, .12, .15, 1.96);
    add(box, 6, side*2.1, 24.965, 5.48, .09, 1.57, .09);
    add(box, 2, 0, catwalkLamp.stringer.y, side*catwalkLamp.stringer.z, 10.4, .29, .16);
    add(box, 4, 0, 28.66, side*.74, 10.4, .081, .08);
    for (let i = -4; i <= 4; i+=2) add(box, 4, i, 28.1, side*.74, .066, 1.1, .066);
  }
  add(box, 2, 0, 27.47, 0, 10.4, .2, 1.48);
  const climb = Math.atan2(3.25, 3.39), reach = 4.75, gauge = .4, pitch = 3;
  const frame = (radial, lateral) => [
    radial*Math.sin(climb)+lateral*Math.cos(climb), radial*Math.cos(climb)-lateral*Math.sin(climb),
  ];
  for (const side of [-1,1]) {
    const [x, z] = frame(reach, side*gauge);
    add(box, 4, x, 12.7, z, .082, 25.4, .1, 0, climb);
  }
  const [rungX, rungZ] = frame(reach, 0);
  for (let i = 0; i < 43; i++) add(box, 2, rungX, .99+i*.57, rungZ, .84, .072, .09, 0, climb);
  const anchor = 4.22, [supportX, supportZ] = frame((anchor+reach)/2, 0);
  for (let i = 0; i < 8; i++) add(box, 2, supportX, 1.5+i*pitch, supportZ, .82, .11, reach-anchor, 0, climb);
  for (let i = 0; i < 8; i++) add(box, 2, i-3.5, 26.99, -.65, 1.43, .095, .11, i%2 ? .7 : -.7);
  if (style === 'mechanical') {
    for (let i = 0; i < 8; i++) course(4, 2+i*pitch, 2.16+i*pitch, 4.43, 4.43, true);
  }
  const { x: lampX, z: lampZ, width, height, base, stanchion, seat, stringer } = catwalkLamp;
  const foot = stringer.y-stanchion/2, crown = base+seat, rail = Math.sign(lampZ)*stringer.z;
  add(box, 2, lampX, stringer.y, (rail+lampZ)/2, stanchion, stanchion, Math.abs(rail-lampZ));
  add(box, 2, lampX, (foot+crown)/2, lampZ, stanchion, crown-foot, stanchion);
  add(box, 5, lampX, base+height/2, lampZ, width, height, width);
  box.dispose();
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geometry.setAttribute('normal', new THREE.Float32BufferAttribute(normals, 3));
  geometry.setAttribute('surface', new THREE.Float32BufferAttribute(surfaces, 1));
  geometry.setIndex(indices);
  return geometry;
}

const pitch = 10.4;
const board = { width: 9.66, foot: 2.28, head: 2.25, margin: .12, trim: .1 };
const title = { width: 9.3, rooms: [15,16,17,18,19,20], rows: 3 }, reading = { width: 7.9 }, single = 1.8;
const rowsIn = (words, room) => words.flatMap(part => wrapped(part,room).split('\n'));

function lettering({ items, label }, readings) {
  const names = towerNames(items.map(i => i.label ? i : { ...i, label: '' }), label);
  const headings = items.map((item,i) => {
    const { name, window: limit } = item.owner || item.accountId && item.label?.includes(' · ')
      ? names[i] : { name:item.label };
    return { words: [name,limit].filter(Boolean), limited: !!limit };
  });
  const room = title.rooms.find(room => headings.every(({ words }) => rowsIn(words,room).length <= title.rows)) ?? title.rooms.at(-1);
  const row = title.width/(letterWidth*room*.85), readingRoom = Math.floor(reading.width/(letterWidth*.85*row));
  const heightOf = rows => rows>1 ? rows*row : single;
  const texts = headings.map(({ words, limited }, i) => {
    const lines = rowsIn(words,room), amount = wrapped(readings[i],readingRoom), secondary = limited && lines.at(-1);
    const above = heightOf(lines.length), below = heightOf(rowsOf(amount));
    return {
      heading: lines.slice(0,secondary ? -1 : lines.length).join('\n'), secondary, amount, above, below,
      letters: Math.min(lettersOf(lines.join('\n'),title.width,above,secondary ? .85 : .95),lettersOf(amount,reading.width,below,.95)),
    };
  });
  const [upper,lower] = ['above','below'].map(half => Math.max(...texts.map(text => text[half]))+board.margin);
  const tall = (upper+lower)/(board.foot+board.head), foot = board.foot*tall, head = board.head*tall;
  return { texts, tall, foot, head, divider: lower-foot, letters: Math.min(...texts.map(text => text.letters)) };
}

function boardRow(kit, centers, sign) {
  const spot = new THREE.Vector3(), scales = centers.map(() => 1), middle = (centers.length-1)/2;
  const room = (i,j) => (scales[i]+scales[j])*board.width*.51;
  const meet = (i,j) => scales[j] ? THREE.MathUtils.smoothstep(room(i,j)/pitch,.97,1.02) : 0;
  const aside = i => {
    const inner = i-2*Math.sign(i-middle), missing = inner !== i && inner in scales ? Math.max(0,room(i,inner)-2*pitch) : 0;
    return (i-middle)*(inner-middle) < 0 ? missing/2 : missing && missing+aside(inner);
  };
  let storey = 0;
  kit.prepareView(() => {
    centers.forEach((x,i) => { scales[i] = legible(kit, spot.set(x,25.75,3.61), sign.letters); });
    centers.map((x,i) => x+Math.sign(i-middle)*aside(i)).forEach((x,i) => { scales[i] = legible(kit, spot.set(x,25.75,3.61), sign.letters); });
    storey = (sign.foot+sign.head)*Math.max(...scales)+.25;
  });
  return i => ({
    scale: scales[i],
    aside: Math.sign(i-middle)*aside(i),
    rise: i%2 ? storey*Math.max(meet(i,i-1),meet(i,i+1)) : 0,
  });
}

export function granary(kit, centers, grainMap) {
  const { exhibit, style, selected, root, phase } = kit;
  const structure = steelwork(style);
  const {vertexShader}=artwork.elevator;
  const quota = exhibit.unit === '%';
  const valid = item => item.state !== 'unavailable' && Number.isFinite(item.value) && item.value >= 0;
  const sign = lettering(exhibit,exhibit.items.map(item =>
    readingText(item.text || (valid(item) ? quota ? item.value+'%' : '$'+item.value : 'Unavailable'),item)));
  const position=artwork.elevator.signRack({Vector3:THREE.Vector3,Matrix4:THREE.Matrix4,MathUtils:THREE.MathUtils},kit,centers.length,sign,
    spot=>legible(kit,spot,sign.letters));
  const inRow=boardRow(kit,centers,sign);
  const fragmentShader=fieldNoise+artwork.elevator.fragmentShader;
  const face = enamel(sign);
  const projection = new THREE.Matrix4(), crease = new THREE.Plane();
  const max = Math.max(quota ? 100 : 0, exhibit.max || 0, ...exhibit.items.filter(valid).map(i => i.value)) || 1;
  return exhibit.items.map((item, i) => {
    const silo = new THREE.Group();
    silo.name = 'Grain elevator';
    silo.position.set(centers[i], 0, -2);
    silo.userData.motionId = 'column:' + item.id;
    root.add(silo);
    kit.pick(silo, item);
    const focused = item.id === selected;
    const known = valid(item);
    const cached = item.state === 'cached' || item.cached === true;
    const over = quota && known && item.value > 100;
    const height = known ? item.value/max*20.8 : 0;
    const uniforms = {
      mast:{value:new THREE.Vector3()},rail:{value:new THREE.Vector3()},
      signRise: { value: 0 }, grainMap, alloy: { value: new THREE.Vector4(...alloys[i%alloys.length]) },
      level: { value: height }, limit: { value: quota ? 100/max*20.8 : -1 },
      known: { value: +known }, cached: { value: +cached }, focused: { value: +focused },
      finish: { value: ({ sculpted: 1, mechanical: 2, holographic: 3 })[style] ?? 0 },
      eye: { value: new THREE.Vector3(0, 55, 140) }, time: phase.time,
      tint: { value: new THREE.Color(kit.color(item,i)) }, seed: { value: 13.71*i },
    };
    kit.onSelection?.(id=>{ uniforms.focused.value=+(item.id===id); });
    const body = new THREE.Mesh(structure, new THREE.ShaderMaterial({ uniforms, vertexShader, fragmentShader }));
    body.name = 'Galvanized bin';
    if (!structure.boundingSphere) structure.computeBoundingSphere();
    body.boundingSphere = structure.boundingSphere.clone();
    artwork.elevator.postPicking(body,uniforms);
    const post = new THREE.Vector3();
    Object.assign(body.userData,{ unlit:true, crosses:true });
    silo.add(body);
    const plate = new THREE.Group();
    plate.position.set(0, 25.75, 5.61);
    const { heading, secondary, amount, above, below } = sign.texts[i];
    const name = kit.label(heading, title.width, above, {
      weight: 780, size: .95, color: '#0d1316', fit: true,
      ...(secondary && { secondary, secondaryColor: '#21313a' }),
    });
    const figure = kit.label(amount, reading.width, below, {
      weight: 780, size: .95, fit: true,
      color: over ? '#ffae93' : cached ? '#ffda82' : known ? '#ffffff' : '#dae3ea',
    });
    name.userData.inscription = figure.userData.inscription = true;
    name.position.y = (sign.head+sign.divider-board.trim)/2;
    figure.position.y = (sign.divider-sign.foot)/2;
    plate.add(nameplate(face,uniforms.focused), name, figure);
    silo.add(plate);
    prepareLayout(kit,(seat,eye) => {
      const local = uniforms.eye.value.copy(eye).sub(silo.position);
      local.y/=body.scale.y;
      if(phase.config?.tabletop && phase.folded) {
        position(plate,silo,uniforms,i);
        body.boundingSphere.copy(structure.boundingSphere)
          .expandByPoint(post.copy(uniforms.mast.value).sub(uniforms.rail.value))
          .expandByPoint(post.copy(uniforms.mast.value).add(uniforms.rail.value));
        body.boundingSphere.radius+=.12;
        return;
      }
      uniforms.mast.value.set(0,0,0);
      const { scale, aside, rise } = inRow(i), foot = sign.foot*scale;
      plate.position.set(aside,25.75,5.61);
      plate.rotation.set(0,0,0);
      plate.scale.setScalar(scale);
      const slope = ((seat.y-silo.position.y)/body.scale.y-21.8)/Math.max(1,seat.z-silo.position.z-4.3);
      plate.rotation.x = -THREE.MathUtils.clamp(Math.atan(slope),-.3,.66);
      plate.position.y = 25.75+THREE.MathUtils.clamp(2.4*(slope-.76),0,2.4)+(foot-1.915+rise)/Math.cos(plate.rotation.x);
      if (phase.config?.stripMm>0 && phase.passes?.length===2) {
        const {camera} = phase.passes[0];
        silo.updateWorldMatrix(true,false);
        const m = projection.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse)
          .multiply(silo.matrixWorld).elements;
        crease.setComponents(m[3]+m[1],m[7]+m[5],m[11]+m[9],m[15]+m[13]).normalize();
        const n = crease.normal, tilt = plate.rotation.x;
        const radius = .5*board.width*scale*Math.abs(n.x)+(foot+.025)*Math.abs(n.y*Math.cos(tilt)+n.z*Math.sin(tilt))+.26;
        if (n.y>.1) plate.position.y += Math.max(0,(radius-crease.distanceToPoint(plate.position))/n.y);
      }
      uniforms.signRise.value = plate.position.y-25.75;
      body.boundingSphere.copy(structure.boundingSphere)
        .expandByPoint(post.set(-2.15,plate.position.y,5.53))
        .expandByPoint(post.set(2.15,plate.position.y,5.53));
    });
    kit.animate(t => {
      uniforms.level.value = height*(phase.enabled ? THREE.MathUtils.smootherstep(t,0,1) : 1);
    });
    return body;
  });
}
