import { prepareLayout } from './scene-view.js';
import { artwork } from './artwork.js';
import * as THREE from 'three';
import { fieldNoise } from './farm-light.js';
import { towerNames } from './skyline.js';
import { readingText } from '../guides.js';

const alloys = [
  [.88,1.01,1.13,.21],
  [1.07,.96,.79,.59],
  [.99,1.02,1.06,.36],
  [.79,.92,.98,.53],
  [1.06,1.01,.91,.28],
];

function enamel() {
  const face = new THREE.BufferGeometry();
  const outline = [[-4.22,-2.28],[4.22,-2.28],[4.83,-1.72],[4.83,1.97],[4.56,2.25],[-4.56,2.25],[-4.83,1.97],[-4.83,-1.72]];
  face.setAttribute('position', new THREE.Float32BufferAttribute(outline.flatMap(([x,y]) => [x,y,0]),3));
  face.setAttribute('enamel', new THREE.Float32BufferAttribute(outline.flat(),2));
  face.setIndex([0,1,2,0,2,3,0,3,4,0,4,5,0,5,6,0,6,7]);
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

export function granary(kit, centers, grainMap) {
  const { exhibit, style, selected, root, phase } = kit;
  const structure = steelwork(style);
  const {vertexShader}=artwork.elevator;
  const position=artwork.elevator.signRack({Vector3:THREE.Vector3,Matrix4:THREE.Matrix4,MathUtils:THREE.MathUtils},kit,centers.length);
  const fragmentShader=fieldNoise+artwork.elevator.fragmentShader;
  const face = enamel();
  const projection = new THREE.Matrix4(), crease = new THREE.Plane();
  const quota = exhibit.unit === '%';
  const valid = item => item.state !== 'unavailable' && Number.isFinite(item.value) && item.value >= 0;
  const max = Math.max(quota ? 100 : 0, exhibit.max || 0, ...exhibit.items.filter(valid).map(i => i.value)) || 1;
  const names = towerNames(exhibit.items.map(i => i.label ? i : { ...i, label: '' }), exhibit.label);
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
    const board = new THREE.Group();
    board.position.set(0, 25.75, 5.61);
    const { name, window: secondary } = item.owner || item.accountId && item.label?.includes(' · ')
      ? names[i] : { name:item.label };
    const title = kit.label(name, 9.04, 2.38, {
      weight: 780, size: secondary ? .98 : .74, color: '#0d1316', fit: true,
      ...(secondary && { secondary, secondaryColor: '#21313a' }),
    });
    const value = item.text || (known ? quota ? item.value+'%' : '$'+item.value : 'Unavailable');
    const reading = kit.label(readingText(value,item), 7.9, 1.83, {
      weight: 780, size: .95, fit: true,
      color: over ? '#ffae93' : cached ? '#ffda82' : known ? '#ffffff' : '#dae3ea',
    });
    title.userData.inscription = reading.userData.inscription = true;
    title.position.y = .97;
    reading.position.y = -1.23;
    board.add(nameplate(face,uniforms.focused), title, reading);
    silo.add(board);
    prepareLayout(kit,(seat,eye) => {
      const local = uniforms.eye.value.copy(eye).sub(silo.position);
      local.y/=body.scale.y;
      if(phase.config?.tabletop && phase.folded) {
        position(board,silo,uniforms);
        body.boundingSphere.copy(structure.boundingSphere)
          .expandByPoint(post.copy(uniforms.mast.value).sub(uniforms.rail.value))
          .expandByPoint(post.copy(uniforms.mast.value).add(uniforms.rail.value));
        body.boundingSphere.radius+=.12;
        return;
      }
      uniforms.mast.value.set(0,0,0);
      board.position.set(0,25.75,5.61);
      board.rotation.set(0,0,0);
      board.scale.set(1,.84,1);
      const slope = ((seat.y-silo.position.y)/body.scale.y-21.8)/Math.max(1,seat.z-silo.position.z-4.3);
      board.position.y = 25.75+THREE.MathUtils.clamp(2.4*(slope-.76),0,2.4);
      board.rotation.x = -THREE.MathUtils.clamp(Math.atan(slope),-.3,.66);
      if (phase.config?.stripMm>0 && phase.passes?.length===2) {
        const {camera} = phase.passes[0];
        silo.updateWorldMatrix(true,false);
        const m = projection.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse)
          .multiply(silo.matrixWorld).elements;
        crease.setComponents(m[3]+m[1],m[7]+m[5],m[11]+m[9],m[15]+m[13]).normalize();
        const n = crease.normal, tilt = board.rotation.x;
        const radius = 4.83*Math.abs(n.x)+1.94*Math.abs(n.y*Math.cos(tilt)+n.z*Math.sin(tilt))+.26;
        if (n.y>.1) board.position.y += Math.max(0,(radius-crease.distanceToPoint(board.position))/n.y);
      }
      uniforms.signRise.value = board.position.y-25.75;
      body.boundingSphere.copy(structure.boundingSphere)
        .expandByPoint(post.set(-2.15,board.position.y,5.53))
        .expandByPoint(post.set(2.15,board.position.y,5.53));
    });
    kit.animate(t => {
      uniforms.level.value = height*(phase.enabled ? THREE.MathUtils.smootherstep(t,0,1) : 1);
    });
    return body;
  });
}
