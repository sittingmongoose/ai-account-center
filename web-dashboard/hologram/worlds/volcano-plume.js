import * as THREE from 'three';
import { imprint } from './scenery.js';
import { turbulenceField } from './squall-field.js';

const ash = [
  [0,4,-6,4,7,4], [2,11,-8,5,8,6], [6,15,-10,8,7,7],
  [10,20,-12,10,9,9], [5,24,-9,8,8,7], [2,30,-12,10,9,9],
  [12,32,-15,12,10,10], [19,27,-10,11,9,8], [25,33,-17,14,10,13],
  [33,27,-12,12,10,10], [41,32,-19,11,11,12], [51,30,-18,9,8,10],
  [47,24,-12,9,7,8], [38,22,-19,12,9,11], [35,15,-23,10,8,8],
  [28,14,-24,9,8,7], [20,15,-21,10,9,8], [13,12,-19,8,7,7],
  [12,21,-5,5,5,4], [24,23,-6,6,5,5], [30,19,-8,5,4,4],
  [38,26,-6,6,7,5], [45,21,-7,5,5,4], [55,25,-13,6,5,6],
  [8,17,-5,4,4,3], [2,19,-7,4,5,4], [18,31,-4,6,6,4],
];

const steam = [
  [1,3,0,6,7,6], [5,8,-1,7,8,6], [4,15,1,6,6,5],
  [10,13,0,7,9,7], [14,19,-2,7,8,7], [18,13,4,8,9,7],
  [22,25,-5,9,9,8], [27,30,-4,7,8,7], [29,22,1,9,10,7],
  [32,15,-6,8,10,8], [36,23,-3,6,7,6], [40,14,1,7,7,7],
  [46,11,-4,8,9,7], [50,16,-5,6,6,5], [55,7,-3,6,5,6],
  [13,4,-3,11,6,7], [23,5,-4,10,7,8], [32,4,1,8,5,6],
  [7,11,6,5,4,4], [17,23,1,5,5,5], [25,17,6,6,6,5],
];

const span = new THREE.Vector3(80,48,40);

function envelope(lobes,low) {
  const {x:w,y:h,z:d} = span;
  const {pixels:data,ready} = imprint(lobes===ash?'ash':'steam',w,h*d);
  if (!ready) for (const [cx,cy,cz,rx,ry,rz] of lobes) {
    const x0 = cx-low.x-.5, y0 = cy-low.y-.5, z0 = cz-low.z-.5;
    for (let z=Math.max(0,Math.floor(z0-rz*1.4));z<Math.min(d,z0+rz*1.4);z++) {
      const dz = (z-z0)/rz;
      for (let y=Math.max(0,Math.floor(y0-ry*1.4));y<Math.min(h,y0+ry*1.4);y++) {
        const dy = (y-y0)/ry;
        for (let x=Math.max(0,Math.floor(x0-rx*1.4));x<Math.min(w,x0+rx*1.4);x++) {
          const dx = (x-x0)/rx;
          const i = (z*h+y)*w+x;
          data[i] = Math.max(data[i],255-140*(dx*dx+dy*dy+dz*dz));
        }
      }
    }
  }
  const map = new THREE.Data3DTexture(data,w,h,d);
  map.format = THREE.RedFormat;
  map.minFilter = map.magFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  return map;
}

const vertexShader = `
  varying vec3 entry;
  void main() {
    entry = position;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(position,1.);
  }
`;

const fragmentShader = `
  uniform highp sampler3D shape, field;
  uniform vec3 low, span, origin, eye;
  uniform float seconds, flare, flash, reveal, unit, phase;
  varying vec3 entry;

  float mass(vec3 p) {
    vec3 uv = (p-low)/span;
    return textureLod(shape,uv,0.).r;
  }

  vec3 flow(vec3 p,out float swell) {
    float t = seconds+phase;
    float shear = smoothstep(3.,25.,p.y);
    vec3 drift = vec3(1.35,2.8,-.46);
    vec3 q = p-vec3(.19*p.y*shear,0.,0.);
    vec2 roll = textureLod(field,(q-drift*t)/43.,0.).rg-.5;
    swell = roll.x;
    float turn = .39*q.y-.86*t+.18*q.x+roll.x*3.;
    vec3 curl = vec3(roll.x+.21*cos(turn),.21*sin(turn)-roll.x*.65,roll.y*.16);
    return (p-vec3(2.4,1.52,-.38)*t+curl*5.)/17.;
  }

  float shadow(vec3 p,vec3 direction,vec3 uv,float swell) {
    vec3 s = direction*1.65;
    float ridge = textureLod(field,uv+s/17.,0.).r-.5;
    float nearMass = smoothstep(.26,.77,mass(p+s)+ridge*1.05+.56*swell);
    float farMass = smoothstep(.26,.81,mass(p+s*3.7));
    return exp(-2.6*nearMass-1.85*farMass);
  }

  vec4 scatter(vec3 p) {
    float m = mass(p);
    if (m<.025) return vec4(0.);
    float swell;
    vec3 uv = flow(p,swell);
    vec2 folds = textureLod(field,uv,0.).rg-.5;
    vec2 grit = textureLod(field,uv.zxy*2.63+seconds*.035,0.).rg-.5;
    float textureBias = .75*swell+1.04*folds.r+.48*grit.r+.17*folds.g+.085*grit.g;
    float edge = min(p.y,48.-p.y);
    float density = smoothstep(.24,.72,m+textureBias)*smoothstep(.025,.32,m);
    density *= smoothstep(0.,2.,edge);
    if (density<.005) return vec4(0.);
    vec3 sky = normalize(vec3(.58,.83,.23));
    vec3 source = vec3(0.,3.,2.);
    #ifndef STEAM
      source = vec3(1.,9.+3.*flare,2.);
    #endif
    vec3 fire = source-p;
    float range = max(.1,length(fire));
    float light = shadow(p,fire/range,uv,swell);
    float opening = shadow(p,sky,uv,swell);
    float rim = (1.-density)*(.72+grit.r);
    #ifdef STEAM
      vec3 color = vec3(.076,.054,.094)+vec3(.54,.347,.292)*opening;
      color += vec3(.31,.143,.088)*rim;
      color += vec3(5.8,1.08,.085)*exp(-range*.055)*(.35+light)*(1.+.42*flare);
      color += flash*vec3(.33,.23,.58)*(.15+opening);
      return vec4(color,density*.24);
    #else
      vec3 color = vec3(.009,.006,.018)+vec3(.064,.038,.104)*opening;
      color += vec3(.023,.051,.067)*rim*opening;
      float heat = exp(-range*.125)*(1.+flare*1.65);
      color += vec3(2.68,.199,.007)*heat*(.105+1.68*light+.35*rim);
      color += vec3(1.54,.625,.018)*heat*heat*light;
      vec3 bolt = vec3(38.,15.,-10.)-p;
      float violet = exp(-.115*length(bolt));
      color += vec3(.87,.29,1.46)*violet*(.045+flash*(.42+2.7*opening+rim));
      return vec4(color,density*.54);
    #endif
  }

  void main() {
    if (reveal<=0.) discard;
    vec3 ray = normalize(entry-(eye-origin)/unit);
    vec3 end = mix(low,low+span,step(vec3(0.),ray));
    vec3 distanceToExit = abs(end-entry)/max(abs(ray),vec3(.000001));
    float chord = min(distanceToExit.x,min(distanceToExit.y,distanceToExit.z));
    float jitter = textureLod(field,(entry+ray*chord*.5)*.047,0.).g;
    float grain = fract(52.982*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))));
    float stride = chord/float(STEPS);
    vec3 p = entry+ray*stride*(.488+.022*grain+.18*(jitter-.5));
    vec4 volume = vec4(0.);
    for (int i=0;i<STEPS;i++) {
      vec4 cloud = scatter(p);
      float weight = (1.-volume.a)*(1.-exp(-cloud.a*stride));
      volume += vec4(cloud.rgb,1.)*weight;
      if (volume.a>.988) break;
      p += ray*stride;
    }
    if (volume.a<.002) discard;
    gl_FragColor = vec4(volume.rgb/volume.a,volume.a*reveal);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function volcanoPlume(kit,light) {
  const field = turbulenceField();
  const vent = new THREE.Vector3(-14,0,-36);
  const shore = new THREE.Vector3(-12,0,-20);
  const column = envelope(ash,vent);
  const vapor = envelope(steam,shore);
  kit.release(()=>{
    field.dispose();
    column.dispose();
    vapor.dispose();
  });
  function add(name,origin,unit,phase,low,map) {
    const geometry = new THREE.BoxGeometry(span.x,span.y,span.z);
    geometry.translate(low.x+span.x/2,low.y+span.y/2,low.z+span.z/2);
    const material = new THREE.ShaderMaterial({
      vertexShader, fragmentShader, transparent:true, depthWrite:false,
      defines:map===column ? {STEPS:24} : {STEAM:1,STEPS:20},
      uniforms:{
        ...light, shape:{value:map}, field:{value:field}, span:{value:span},
        origin:{value:origin}, unit:{value:unit}, low:{value:low}, phase:{value:phase},
      },
    });
    const mesh = new THREE.Mesh(geometry,material);
    mesh.name = name;
    mesh.position.copy(origin);
    mesh.scale.setScalar(unit);
    mesh.userData.light = true;
    mesh.renderOrder = map===column ? -12 : -10;
    mesh.raycast = ()=>{};
    kit.root.add(mesh);
  }
  add('Eruption column',new THREE.Vector3(-20,42,-88),1,0,vent,column);
  add('Eastern steam',new THREE.Vector3(8,0,-27),.22,17,shore,vapor);
  add('Western steam',new THREE.Vector3(-40,0,-37),.194,43,shore,vapor);
}
