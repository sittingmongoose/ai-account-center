import * as THREE from 'three';
import { scenery, scenerySet } from './scenery.js';
import { streetscape, automobile, streetLamps } from './boulevard-art.js';
import { artwork } from './artwork.js';
import { carvedGeometry, finishMaterial } from './sculpture.js';
import { distantFastback } from './boulevard-distance.js';
import { reflections } from './mirror.js';
import { launch, sheets } from './tyre-water.js';

const routes = [
  [1, 0, 12.4, [-.65, 6.4, 11.3, 18.2]],
  [-1, 0, 9.6, [.5, 5.3, 12.6, 17.4]],
  [0, 1, 30.1, [3, 15]],
  [0, -1, 32.9, [9, 21]],
];

const vertexShader = `
  attribute vec3 pigment;
  attribute vec2 part;
  ${launch}
  varying vec3 ink, eye;
  varying float fade, category;
  varying vec2 coord;
  void main() {
    vec3 route = traffic[int(part.x)];
    vec3 p = position + vec3(route.x,0.,route.y);
    float kind = part.y;
    category = kind;
    ink = pigment;
    fade = route.z;
    coord = uv;
    if (kind == 2.) {
      p.x += .029 * sin(clock*1.94+p.z+2.*p.y) + .014 * sin(clock*4.2+p.x*3.);
    }
    if (kind == 7.) {
      float age = uv.x*.39;
      float crest = sin((clock-age)*34.+part.x*7.+position.x*3.+position.z);
      vec3 fan = vec3(.18-.26*uv.y,1.04+1.57*uv.y+.23*crest, .65+1.32*uv.y+.17*crest);
      vec3 tangent;
      p = ejectWater(int(part.x),position.xz,age,fan,fade,tangent);
    }
    vec4 view = modelViewMatrix * vec4(p,1.);
    if (kind == 5.) view.xy += uv * length(modelViewMatrix[0].xyz);
    eye = view.xyz;
    gl_Position = projectionMatrix * view;
  }
`;

const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const surface = `
  vec3 n = normalize(cross(dFdx(eye),dFdy(eye)));
  vec3 v = normalize(-eye);
  vec3 r = reflect(-v,n);
  float rim = pow(1.-clamp(dot(n,v),0.,1.),3.);
  float sky = smoothstep(-.16,.8,r.y);
  float windows = pow(max(0.,cos(17.*r.x+3.*r.z)),12.) * smoothstep(-.4,.2,r.y);
  vec3 light = vec3(.13,.21,.32)*sky + vec3(.66,.32,.084)*windows;
  vec3 rgb = ink*(.27+.73*max(0.,dot(n,vec3(-.42,.76,.49))));
  if (kind == 1.) rgb += light*(.21+.67*rim);
  if (kind == 2.) rgb += vec3(.041,.057,.05)*rim;
  if (kind == 3.) rgb = ink;
  if (fade <= fract(dot(floor(gl_FragCoord.xy),vec2(.75487766,.5698403)))) discard;
  gl_FragColor = vec4(rgb,1.);
`;

const haze = `
  float a = max(0.,1.-dot(coord,coord));
  float alpha = a*a*a;
  if (kind == 5.) alpha = exp(-length(coord)*6.)*a;
  if (kind == 7.) {
    float lip = smoothstep(.71,.96,coord.y)*(1.-smoothstep(.96,1.,coord.y));
    float breakup = sin((clock-coord.x*.39)*76.+coord.y*5.);
    float veil = smoothstep(.0,.26,coord.y)*(1.-smoothstep(.75,1.,coord.y));
    alpha = (.15*veil+.42*lip)*(.78+.22*breakup)*(1.-smoothstep(.43,1.,coord.x));
  }
  gl_FragColor = vec4(ink,alpha*fade);
`;

function batch() {
  const positions = [], pigments = [], parts = [], coords = [], indices = [];
  function face(id, kind, color, points, uvs) {
    const first = positions.length/3;
    for (let i = 0; i < points.length; i++) {
      positions.push(...points[i]);
      pigments.push(...color);
      parts.push(id,kind);
      coords.push(...(uvs?.[i] ?? [0,0]));
      if (i > 1) indices.push(first,first+i-1,first+i);
    }
  }
  function build() {
    const geometry = new THREE.BufferGeometry();
    for (const [key,data,size] of [['position',positions,3],['pigment',pigments,3],['part',parts,2],['uv',coords,2]]) {
      geometry.setAttribute(key,new THREE.Float32BufferAttribute(data,size));
    }
    geometry.setIndex(indices);
    return geometry;
  }
  return { face, build };
}

function garage(kit,cars,uniforms) {
  const shape = carvedGeometry(kit,'Fastback',artwork.fastback);
  shape.setDrawRange(0,shape.index.count);
  const material = finishMaterial(kit,'STREET',uniforms);
  const paint = [], drive = [];
  const colors = [0x4b6374,0x842929,0x9b9995,0x35383c,0xe5dbbe,0x1c2f38,0x9e6537];
  const matrices = cars.map(({dx,dz},i) => {
    const matrix = new THREE.Matrix4().makeRotationY(-Math.atan2(dz,dx));
    const rgb = colors[(i*5+1)%colors.length];
    paint.push(rgb>>16,(rgb>>8)&255,rgb&255);
    drive.push(i+1,dx ? 5 : 3.5);
    return matrix.scale(new THREE.Vector3(.803,.803,.803));
  });
  function fleet(name,geometry) {
    geometry.setAttribute('enamel',new THREE.InstancedBufferAttribute(Uint8Array.from(paint),3,true));
    geometry.setAttribute('drive',new THREE.InstancedBufferAttribute(Float32Array.from(drive),2));
    const mesh = new THREE.InstancedMesh(geometry,material,cars.length);
    const layout = scenery(name,() => {
      matrices.forEach((matrix,i) => mesh.setMatrixAt(i,matrix));
      mesh.computeBoundingSphere();
      const data = new THREE.BufferGeometry();
      data.boundingSphere = mesh.boundingSphere;
      return data.setAttribute('matrix',new THREE.BufferAttribute(mesh.instanceMatrix.array,16));
    });
    mesh.instanceMatrix.array = layout.attributes.matrix.array;
    mesh.boundingSphere = layout.boundingSphere;
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    mesh.frustumCulled = false;
    kit.root.add(mesh);
    return mesh;
  }
  const distant = scenery('fastback',distantFastback).clone();
  distant.name = 'Distant fastback';
  return [fleet('Grand touring cars',shape),fleet('Distant traffic',distant)];
}

export function boulevard(kit) {
  const cars = [];
  const traffic = [new THREE.Vector3(0,0,1)];
  const velocity = [new THREE.Vector2()];
  const uniforms = {
    traffic:{value:traffic}, velocity:{value:velocity}, moving:{value:1},
    grain:{value:kit.textures?.acquire('grain') ?? null}, clock:kit.phase.time,
  };
  for (const [dx,dz,lane,times] of routes) {
    for (const crossing of times) {
      const car = { dx,dz,lane,crossing,x:0,z:0,fade:0 };
      cars.push(car);
      traffic.push(new THREE.Vector3());
      velocity.push(new THREE.Vector2(dx*5,dz*3.5));
    }
  }
  const get = scenerySet('boulevard',() => {
    const solids = batch(), distant = batch(), lights = batch(), contacts = batch();
    streetscape(solids.face,lights.face,contacts.face,null,distant.face);
    cars.forEach((car,i) => {
      automobile((id,kind,...args) => {
        if (kind<6) lights.face(id,kind,...args);
      },contacts.face,i+1,car);
      sheets(lights.face,i+1);
    });
    return [solids.build(),lights.build(),contacts.build(),distant.build()];
  });
  function mount(index,name,transparent,additive = false) {
    const material = new THREE.ShaderMaterial({
      uniforms,
      vertexShader, side: THREE.DoubleSide, transparent, depthWrite: !transparent,
      blending: additive ? THREE.AdditiveBlending : THREE.NormalBlending,
      fragmentShader: `
        uniform float clock;
        varying vec3 ink, eye;
        varying float fade, category;
        varying vec2 coord;
        void main() {
          float kind = floor(category+.5);
          ${transparent ? haze : surface}
          ${finish}
        }
      `,
    });
    material.forceSinglePass = true;
    const mesh = new THREE.Mesh(get(index),material);
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    mesh.frustumCulled = false;
    kit.root.add(mesh);
    return mesh;
  }
  const street = mount(0,'Boulevard',false);
  const glow = mount(1,'Boulevard mist',true,true);
  const shade = mount(2,'Boulevard shadows',true);
  const [fleet,trafficModel] = garage(kit,cars,uniforms);
  const farStreet = mount(3,'Distant boulevard',false);
  const objects = [street,farStreet,fleet,trafficModel,shade,glow];
  const nearModels = [fleet,street], farModels = [trafficModel,farStreet];
  shade.renderOrder = -1;
  function detail() {
    const close = kit.phase.closeup > .25;
    for (const mesh of nearModels) {
      mesh.layers.set(0);
      if (!close) mesh.layers.disable(0);
    }
    for (const mesh of farModels) {
      mesh.layers.set(reflections);
      if (!close) mesh.layers.enable(0);
    }
  }
  detail();
  kit.detail?.(detail);
  kit.animate(t => {
    for (const mesh of objects) {
      mesh.visible = t > 0;
      mesh.scale.y = Math.max(.001,t);
    }
  });
  function drive(seconds) {
    uniforms.moving.value = kit.phase.enabled === false ? 0 : 1;
    for (let i = 0; i < cars.length; i++) {
      const car = cars[i];
      const { dx,dz,lane,crossing } = car;
      const span = dx ? 120 : 84;
      const start = dx ? 31.5 : 5;
      const distance = (seconds%24-crossing)*span/24;
      const position = THREE.MathUtils.euclideanModulo(start+(dx+dz)*distance+span/2,span)-span/2;
      car.x = dx ? position : lane;
      car.z = dz ? position+6 : lane;
      car.fade = THREE.MathUtils.smoothstep(span/2-Math.abs(position),8,13);
      traffic[i+1].set(car.x,car.z,car.fade);
    }
  }
  drive(0);
  kit.tick(drive);
  return { cars, lamps:streetLamps(), uniforms };
}
