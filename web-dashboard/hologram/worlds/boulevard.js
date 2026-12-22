import * as THREE from 'three';
import { scenery, scenerySet } from './scenery.js';
import { shaderFloat } from './motion-phase.js';
import { streetscape, automobile, streetLamps, frontLamp, rearLamp, spillHeight } from './boulevard-art.js';
import { artwork } from './artwork.js';
import { carvedGeometry, finishMaterial } from './sculpture.js';
import { distantFastback } from './boulevard-distance.js';
import { reflections } from './mirror.js';
import { launch, sheets, roadSound, roadWater, trafficUniform } from './tyre-water.js';
import { routes, laneSpan, laneSpeed, lanePosition, avenueCenter } from './traffic-routes.js';
import { layers } from './crossing.js';

const contactDepthBias = 2 * 4 / 2**24;
const vertexShader = (lit,contact) => `
  attribute vec3 pigment;
  attribute vec2 part;
  ${lit ? launch : `${trafficUniform}
  uniform float clock;`}
  ${lit ? `varying vec2 paving;` : ''}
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
    ${lit ? `if (kind == 7.) {
      float age = uv.x*.39;
      float crest = sin((clock-age)*34.+part.x*7.+position.x*3.+position.z);
      vec3 fan = vec3(.18-.26*uv.y,1.04+1.57*uv.y+.23*crest, .65+1.32*uv.y+.17*crest);
      vec3 tangent;
      p = ejectWater(int(part.x),position.xz,age,fan,fade,tangent);
    }` : ''}
    vec4 view = modelViewMatrix * vec4(p,1.);
    ${lit ? 'if (kind == 5.) view.xy += uv * length(modelViewMatrix[0].xyz);' : ''}
    eye = view.xyz;
    ${lit ? `paving=p.xz;
    if (kind == 5. || kind > 7.) {
      vec2 f = vec2(1.,0.);
      if (part.x > 0.) f = normalize(velocity[int(part.x)])*sign(dot(position.xz,velocity[int(part.x)]));
      vec3 sight = (cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix)/dot(modelMatrix[0].xyz,modelMatrix[0].xyz);
      eye = vec3(dot(sight.xz,f),sight.y,dot(sight.xz,vec2(-f.y,f.x)));
      if (kind == 5. && part.x > 0.) {
        float facing = normalize(eye).x;
        float clearance = smoothstep(-.12,.36,facing);
        ink *= (.3+1.15*smoothstep(-.3,.62,facing))*(.49+.51*clearance);
        view.xyz *= 1.-min(.16,.25*clearance*length(modelViewMatrix[0].xyz)/max(.001,-view.z));
      }
    }` : ''}
    gl_Position = kind != 7. && fade <= 0. ? vec4(2.,2.,2.,1.) : projectionMatrix * view;${contact ? `
    gl_Position.z -= ${shaderFloat(contactDepthBias)} * gl_Position.w;` : ''}
  }
`;

const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const surface = `
  vec2 footprint=fwidth(coord);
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
  if (kind == 6.) {
    float radius=max(.01,.58*footprint.y);
    float overlap=max(0.,min(coord.y+radius,2.19)-max(coord.y-radius,2.132));
    rgb=ink*(.009+overlap/(radius*2.))+vec3(.009,.014,.016);
  }
  if (kind == 4.) {
    vec3 loft=light*.105;
    vec2 sheet=coord*vec2(6.,7.);
    vec2 margin=abs(fract(sheet+.5)-.5);
    vec2 aa=max(vec2(.0005),footprint*vec2(6.,7.)*.55);
    vec2 mullion=1.-smoothstep(vec2(.061,.057)-aa,vec2(.061,.057)+aa,margin);
    vec2 frame=1.-smoothstep(vec2(.18,.13)-aa,vec2(.18,.13)+aa,margin);
    vec2 bead=1.-smoothstep(vec2(.021,.026)-aa,vec2(.021,.026)+aa,margin);
    float side=abs(coord.x-.5);
    float spine=1.-smoothstep(.023-footprint.x,.023+footprint.x,side);
    float bays=floor(clamp(coord.y,.001,.999)*7.);
    float dim=1.-smoothstep(.06,.33,max(footprint.x,footprint.y));
    float lamp=(1.-smoothstep(.025,.11,abs(side-.25)))*(.72+.28*cos(bays*2.9));
    float line=1.-smoothstep(.027-aa.y,.027+aa.y,abs(margin.y-.27));
    vec3 frameColor=vec3(.031,.032,.024)+loft*.46;
    vec3 pane=vec3(.008,.027,.038)+vec3(.009,.011,.017)*smoothstep(.32,.5,margin.y);
    pane+=vec3(.607,.271,.061)*lamp*(.083+dim*.51*line);
    pane+=vec3(.012,.022,.024)*smoothstep(.0,.47,side);
    pane+=loft*mix(.68,1.68,.5+.5*sin(coord.x*6.28));
    pane*=1.-.27*max(frame.x,frame.y);
    vec3 glazing=mix(pane,frameColor,max(mullion.x,mullion.y));
    glazing+=vec3(.093,.056,.021)*max(bead.x,bead.y);
    rgb=mix(glazing,vec3(.021,.048,.053)+loft*.88+.1*lamp,(1.-dim)*.94);
    rgb=mix(rgb,vec3(.122,.068,.026)+loft*1.35,spine);
  }
  gl_FragColor = vec4(rgb,1.);
`;

function reflectedLamp({line,x,y,z}) {
  return `vec3(${[Math.sign(line)*(x-line),y+spillHeight,z].map(shaderFloat).join(',')})`;
}

const glints = `
  ${roadWater}
  varying vec2 paving;
  float sheen(vec3 l,vec3 v,float wet) {
    vec3 h = normalize(normalize(l)+v);
    vec2 t = h.xz/max(h.y,.1);
    vec2 toward = normalize(v.xz+vec2(.0001,0.));
    float a = dot(t,toward), b = t.x*toward.y-t.y*toward.x;
    return exp(-a*a*mix(3.,15.,wet)-b*b*mix(9.,170.,wet))*(.18+.82*wet);
  }
  float glint(vec3 l,vec3 v,vec2 span,vec2 rise,float wet) {
    float range = length(l);
    float gap = 1./max(.1*range,l.y+range*v.y);
    vec2 h = (l.xz+range*v.xz)*gap;
    vec2 az = v.xz/max(.0001,length(v.xz));
    vec2 side = vec2(az.y,-az.x);
    float a = dot(h,az), b = dot(h,side);
    vec2 axis = mix(vec2(3.,9.),vec2(15.,170.),wet);
    vec2 aw = gap*(az+dot(az,v.xz-h*v.y)*l.xz/range);
    vec2 bw = gap*(side-b*v.y*l.xz/range);
    vec2 variance = vec2(dot(aw,span),dot(bw,span));
    vec2 other = vec2(dot(aw,rise),dot(bw,rise));
    vec2 scale = 1./(1.+axis*(variance*variance+other*other)/6.);
    return exp(-dot(vec2(a*a,b*b),scale*axis))*sqrt(scale.x*scale.y)*(.18+.82*wet);
  }
  vec2 headlamps(vec2 c,vec3 v,float rear,float wet) {
    vec2 lit = vec2(0.);
    vec2 span = dFdx(c), rise = dFdy(c);
    float start = smoothstep(.10,.42,c.x);
    float end = 1.-smoothstep(mix(5.2,2.1,rear),mix(9.6,5.4,rear),c.x);
    float bound = mix(1.065+.326*c.x,1.025+.235*c.x,rear);
    float edge = 1.-smoothstep(.63*bound,bound,abs(c.y));
    float spread = mix(.26,.39,rear)+.19*c.x;
    vec2 sight = v.xz/max(.15,v.y);
    vec3 lamp = mix(${reflectedLamp(frontLamp)},${reflectedLamp(rearLamp)},rear);
    vec2 uv = c-sight*lamp.y;
    const float glintHeight = .56;
    float shift = lamp.y-glintHeight;
    float lens = 0.;
    vec2 q = (uv-vec2(lamp.x,0.))*vec2(4.2,3.6);
    vec2 dx = dFdx(q), dy = dFdy(q);
    vec2 focus = 1./(1.+(dx*dx+dy*dy)/6.);
    for (int i = 0; i < 2; i++) {
      float side = i==0 ? lamp.z : -lamp.z;
      vec2 delta = q-vec2(0.,3.6*side);
      lens += exp(-dot(delta*delta,focus));
      vec3 l = vec3(lamp.x+sight.x*shift-c.x,glintHeight,side+sight.y*shift-c.y);
      float beam = (side-c.y)/spread;
      float cone = exp(-beam*beam);
      float reach = mix(.295,1.26,rear);
      lit += vec2(cone*exp(-reach*c.x)*(.43+.35*smoothstep(.28,2.,c.x)),glint(l,v,span,rise,wet)*(.052+.73*cone));
    }
    float glass = smoothstep(.1,.275,c.x)*smoothstep(.03,.38,v.x)*end*edge;
    vec2 wash = lit*start*end*edge;
    wash.y += lens*sqrt(focus.x*focus.y)*glass*(.008+.027*wet)*mix(1.,1.48,rear);
    return wash;
  }
`;

const haze = lit => `
  vec3 tint = ink;
  float a = max(0.,1.-dot(coord,coord));
  float alpha = a*a*a;
  ${lit ? `vec2 dx = dFdx(coord), dy = dFdy(coord);
  vec2 road = paving*vec2(.116,.11);
  vec2 rx = dFdx(road), ry = dFdy(road);
  if (kind == 5.) {
    vec2 variance = (dx*dx+dy*dy)/12.;
    vec2 sharp = vec2(70.,224.);
    vec2 focus = 1./(1.+2.*sharp*variance);
    float w = max(.001,sqrt(3.*variance.y)*34.);
    float y = 34.*abs(coord.y);
    float line = (1.-exp(-abs(y-w)))*sign(w-y)+1.-exp(-y-w);
    float center = exp(-dot(coord*coord,sharp*focus))*sqrt(focus.x*focus.y);
    float core = exp(-7.*sqrt(dot(coord,coord)+dot(variance,vec2(.6))));
    float streak = line*(.5/w)*exp(-2.4*abs(coord.x));
    alpha = 1.;
    tint = ink*vec3(.88,.95,1.1)*(.57*core+.26*streak)*a
      +(ink+max(ink.r,ink.g))*1.31*center;
  }
  if (kind > 7.) {
    vec3 v = normalize(eye);
    float wet = smoothstep(1.,28.,clock);
    vec2 lit;
    if (kind == 9.) {
      float r2 = dot(coord,coord);
      float edge = max(0.,1.-r2/28.1);
      float rain = 1.+.12*wet*(sin(dot(coord,vec2(6.1,2.3))+clock*7.3)+sin(dot(coord,vec2(-2.9,5.3))-clock*5.9));
      lit = vec2(pow(18.1/(18.1+r2),3.)*edge,sheen(vec3(-coord.x,4.25,-coord.y),v,wet)*rain*.216)*edge;
    } else {
      float slope=roadSlope(paving);
      float roadLight=1.-smoothstep(2.93,3.12,slope);
      wet*=standingWater(depthAt(paving,clock));
      lit = headlamps(coord,v,step(9.5,kind),wet)*roadLight;
    }
    alpha = 1.;
    vec2 grains = textureGrad(grain,road,rx,ry).rg-.5;
    float shimmer = clamp(1.+grains.x*1.52+grains.y*.71,.38,1.85);
    tint = ink*(lit.x*(1.-.32*wet)*shimmer+lit.y*5.2*shimmer*shimmer);
  }
  if (kind == 7.) {
    float lip = smoothstep(.71,.96,coord.y)*(1.-smoothstep(.96,1.,coord.y));
    float breakup = sin((clock-coord.x*.39)*76.+coord.y*5.);
    float veil = smoothstep(.0,.26,coord.y)*(1.-smoothstep(.75,1.,coord.y));
    alpha = (.15*veil+.42*lip)*(.78+.22*breakup)*(1.-smoothstep(.43,1.,coord.x));
  }` : ''}
  gl_FragColor = vec4(tint,alpha*fade);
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
    drive.push(i+1,laneSpeed(dx));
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
    Object.assign(mesh.userData,{light:true,roams:'land'});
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
  for (const [path,[dx,dz,lane,times]] of routes.entries()) {
    for (const crossing of times) {
      const car = { dx,dz,lane,crossing,path,x:0,z:0,fade:0 };
      cars.push(car);
      traffic.push(new THREE.Vector3());
      velocity.push(new THREE.Vector2(dx,dz).multiplyScalar(laneSpeed(dx)));
    }
  }
  const get = scenerySet('boulevard',() => {
    const solids = batch(), distant = batch(), lights = batch(), contacts = batch();
    streetscape(solids.face,lights.face,contacts.face,null,distant.face);
    cars.forEach((car,i) => {
      automobile((id,kind,...args) => {
        if (kind!==6 && kind!==7) lights.face(id,kind,...args);
      },contacts.face,i+1,car);
      sheets(lights.face,i+1);
    });
    return [solids.build(),lights.build(),contacts.build(),distant.build()];
  });
  function mount(index,name,transparent,additive = false) {
    const material = new THREE.ShaderMaterial({
      uniforms,
      vertexShader: vertexShader(additive,transparent&&!additive), side: THREE.DoubleSide, transparent, depthWrite: !transparent,
      blending: additive ? THREE.AdditiveBlending : THREE.NormalBlending,
      fragmentShader: `
        uniform float clock;
        varying vec3 ink, eye;
        varying float fade, category;
        varying vec2 coord;
        ${additive ? glints : ''}
        void main() {
          float kind = floor(category+.5);
          ${transparent ? haze(additive) : surface}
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
  glow.renderOrder = layers.held;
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
      const span = laneSpan(dx);
      const position = lanePosition(seconds,dx,dz,crossing);
      car.x = dx ? position : lane;
      car.z = dz ? position+avenueCenter : lane;
      car.fade = THREE.MathUtils.smoothstep(span/2-Math.abs(position),8,13);
      traffic[i+1].set(car.x,car.z,car.fade);
    }
  }
  drive(0);
  kit.tick(drive);
  kit.prepareView?.(() => {
    if (!kit.soundAt) return;
    let closest = cars[0];
    for (let i = 1; i < routes[0][3].length; i++) {
      if (Math.abs(cars[i].x) < Math.abs(closest.x)) closest = cars[i];
    }
    kit.soundAt(1,kit.root,closest.x,.08,closest.z);
    if (kit.soundPoint) roadSound(kit,cars,kit.phase.time.value);
  });
  return { cars, lamps:streetLamps(), uniforms };
}
