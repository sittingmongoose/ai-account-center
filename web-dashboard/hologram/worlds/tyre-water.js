import * as THREE from 'three';
import { artwork } from './artwork.js';
import { density, stride, samples } from './traffic-routes.js';

const axles = [1.435*.803,-1.415*.803];
let heights;

function field() {
  if (!heights) {
    heights=atob(artwork.tyreHeights);
    if(heights.length!==samples) throw Error('Missing wheel tracks');
  }
  return heights;
}

function depthPair(data,start,along,level) {
  const pos=along*density+stride/2;
  const i=Math.floor(pos),f=pos-i;
  const a=start+i,b=a+stride;
  const x=THREE.MathUtils.lerp(data.charCodeAt(a),data.charCodeAt(a+1),f);
  const z=THREE.MathUtils.lerp(data.charCodeAt(b),data.charCodeAt(b+1),f);
  return THREE.MathUtils.smoothstep(level-x/416,-.014,.18)
    + THREE.MathUtils.smoothstep(level-z/416,-.014,.18);
}

const tide=t=>.185+.41*THREE.MathUtils.smoothstep(t,1,28);

export function axlePressure(car,axle,t) {
  const along=car.dx ? car.x : car.z;
  const sign=car.dx+car.dz;
  const speed=sign*(car.dx ? 5 : 3.5);
  const p=along+sign*axles[axle];
  const path=2*car.path*stride,data=field();
  const contact=depthPair(data,path,p,tide(t));
  const crest=depthPair(data,path,p-speed*.13,tide(t-.13));
  const fan=depthPair(data,path,p-speed*.26,tide(t-.26));
  return Math.max(contact,.89*crest,.68*fan);
}

export function roadSound(kit,cars,seconds) {
  const levels=kit.phase.soundLevels??=[0,0];
  let pan=0,energy=0;
  for (const car of cars) {
    if (!car.fade) continue;
    const point=kit.soundPoint(kit.root,car.x,.08,car.z);
    if (!point) continue;
    const distance=Math.max(Math.abs(point.x),Math.abs(point.y));
    if (distance>=1.08) continue;
    const from=axlePressure(car,0,seconds),to=axlePressure(car,1,seconds);
    const pass=car.fade*(1-THREE.MathUtils.smoothstep(distance,.72,1.08))/(1+point.x*point.x*2);
    const splash=(from*.27+to*.23)*pass*(car.dx ? 1 : .85);
    energy+=splash*splash;
    pan+=splash*splash*point.z;
  }
  levels[0]=energy>1e-6 ? pan/energy : 0;
  levels[1]=Math.min(1,Math.sqrt(energy)*.78);
}

export const roadWater = `
  uniform sampler2D grain;
  uniform vec3 traffic[13];
  uniform vec2 velocity[13];
  uniform float moving;
  const float frontAxle = ${axles[0]};
  const float rearAxle = ${axles[1]};
  const float track = .8*.803;
  float roadSlope(vec2 p) {
    return min(abs(p.y-11.),abs(p.x-31.5));
  }
  float gutter(float slope) {
    return 1.-smoothstep(.0,1.45,abs(slope-2.87));
  }
  float depthAt(vec2 p,float t) {
    float overload = smoothstep(1.,28.,t);
    float tide = sin(p.x*.38+p.y*.27)*.19+sin(p.y*.96)*.115+sin(p.x*1.13+p.y*.3)*.08;
    float broad = textureLod(grain,p*.019,0.).r-.5;
    float bumps = textureLod(grain,p*vec2(.116,.11),0.).r-.5;
    float height = .58+tide+broad*.55+bumps*.094-.52*gutter(roadSlope(p));
    return .325+.41*overload-height;
  }
  float displaced(float depth) {
    return smoothstep(-.014,.18,depth);
  }
`;

export const launch = `
  ${roadWater}
  uniform float clock;
  vec3 ejectWater(int id,vec2 wheel,float age,vec3 fan,out float strength,out vec3 tangent) {
    vec2 travel = velocity[id];
    vec2 forward = normalize(travel);
    vec2 side = vec2(-forward.y,forward.x)*wheel.y;
    vec2 source = traffic[id].xy-travel*age+forward*wheel.x+side*track;
    float hit = displaced(depthAt(source,clock-age));
    float energy = (.36+.64*hit)*(wheel.x>0. ? 1. : .86)*(.5+.1*length(travel));
    vec2 drift = travel*fan.x+side*fan.y*energy;
    float rise = fan.z*energy;
    float y = age*(rise-4.905*age);
    strength = moving*traffic[id].z*hit*(1.-smoothstep(.76,1.,4.905*age/rise));
    tangent = vec3(drift.x,rise-9.81*age,drift.y);
    vec2 p = source+drift*age;
    return vec3(p.x,.014+max(0.,y),p.y);
  }
`;

export function sheets(face,id) {
  for (const axle of axles) for (const side of [-1,1]) {
    const wheel = [axle,0,side];
    for (let j=0;j<12;j++) {
      const a = j/12, b = (j+1)/12;
      face(id,7,axle>0 ? [.61,.78,.97] : [.74,.45,.34],
        [wheel,wheel,wheel,wheel],[[a,0],[b,0],[b,1],[a,1]]);
    }
  }
}

export function spray(kit,uniforms) {
  const wheel = [], scatter = [];
  let seed = 719;
  function random() {
    seed = (Math.imul(seed,1664525)+1013904223)>>>0;
    return seed/4294967296;
  }
  for (let i=0;i<64;i++) for (let id=1;id<=12;id++) {
    for (const axle of axles) for (const side of [-1,1]) {
      wheel.push(axle,side,id);
      scatter.push(((i*31)%64+random())/64,
        random(),random(),random());
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(wheel,3));
  geometry.setAttribute('scatter',new THREE.Float32BufferAttribute(scatter,4));
  const pixels = {value:800};
  const material = new THREE.ShaderMaterial({
    uniforms:{...uniforms,pixels}, transparent:true, depthWrite:false, forceSinglePass:true,
    vertexShader:`
      ${launch}
      attribute vec4 scatter;
      uniform float pixels;
      varying vec4 streak;
      varying vec3 glint;
      void main() {
        float period = .64+.17*scatter.y;
        float age = fract(clock/period+scatter.x)*period;
        vec3 fan = vec3(mix(-.21,.54,scatter.y),1.26+2.31*scatter.z,1.13+1.91*scatter.w);
        float strength;
        vec3 tangent;
        vec3 p = ejectWater(int(position.z),position.xy,age,fan,strength,tangent);
        vec4 view = modelViewMatrix*vec4(p,1.);
        vec2 motion = (modelViewMatrix*vec4(tangent,0.)).xy;
        float speed = length(motion);
        float scale = .5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz);
        float diameter = scale*(.017+.029*scatter.y)/max(.1,-view.z);
        float stretch = 1.+min(2.3,speed*.24);
        streak = vec4(motion/max(.0001,speed),stretch,strength*smoothstep(.0,.058,age)*min(1.,diameter));
        glint = mix(vec3(.94,.46,.27),vec3(.73,.91,1.24),step(0.,position.x))*(.65+scatter.z);
        gl_PointSize = clamp(max(diameter,1.12)*stretch,1.4,21.);
        gl_Position = streak.w>0. ? projectionMatrix*view : vec4(2.,2.,2.,1.);
      }
    `,
    fragmentShader:`
      varying vec4 streak;
      varying vec3 glint;
      void main() {
        vec2 q = (gl_PointCoord-.5)*vec2(2.,-2.);
        vec2 uv = vec2(dot(q,streak.xy),dot(q,vec2(-streak.y,streak.x))*streak.z);
        float bead = 1.-smoothstep(.05,1.,dot(uv,uv));
        gl_FragColor = vec4(glint,bead*streak.w);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const drops = new THREE.Points(geometry,material);
  drops.name = 'Tyre spray';
  drops.frustumCulled = false;
  drops.userData.light = true;
  drops.raycast = () => {};
  const viewport = new THREE.Vector4();
  drops.onBeforeRender = renderer => { pixels.value = renderer.getCurrentViewport(viewport).w; };
  const count = geometry.attributes.position.count;
  function detail() {
    geometry.setDrawRange(0,kit.phase.closeup>.25 ? count : count/2);
  }
  detail();
  kit.detail?.(detail);
  kit.root.add(drops);
  return drops;
}

export const wake = `
  vec4 axleWake(vec2 p,vec2 forward,vec2 side,float speed,float behind,float across,float t,float aa) {
    if (behind<-.22 || behind>speed*1.42) return vec4(0.);
    float age = max(0.,behind)/speed;
    vec2 contact = p+forward*min(behind,0.)-side*across;
    float reach = length(vec2(min(0.,behind),across));
    if (reach>.44+age*1.07+aa) return vec4(0.);
    float hit = displaced(depthAt(contact,t-age));
    if (hit<=0.) return vec4(0.);
    float fade = hit*(1.-smoothstep(.08,1.42,age));
    float rut = 1.-smoothstep(.062,.13+aa+age*.074,reach);
    float crest = reach-.104-age*(across>0. ? 1.07 : .64);
    float width = .061+age*.095+aa;
    float ridge = 1.-smoothstep(0.,width,abs(crest));
    float filterWidth = 19.8*aa;
    float ripple = sin(crest*36.)*(1.-smoothstep(0.,.33,abs(crest)))*.33/(1.+filterWidth*filterWidth);
    vec2 outward = (side*across-forward*min(0.,behind))/max(.015,reach);
    vec2 bend = outward*(ridge*clamp(crest/(width*.42+aa),-1.,1.)+ripple);
    return vec4(bend,rut,ridge)*fade;
  }
  vec4 wheelWake(vec2 p,float t,float aa) {
    vec4 wake = vec4(0.);
    if (roadSlope(p)>3.8 || moving<.5) return wake;
    for (int i=1;i<=12;i++) {
      vec3 car = traffic[i];
      vec2 offset = p-car.xy;
      if (car.z<=0. || dot(offset,offset)>78.) continue;
      float speed = length(velocity[i]);
      vec2 forward = velocity[i]/speed;
      vec2 side = vec2(-forward.y,forward.x);
      float x = dot(offset,forward);
      float z = dot(offset,side);
      if (x>1.38 || abs(z)>2.46) continue;
      side *= z<0. ? -1. : 1.;
      float across = abs(z)-track;
      wake += car.z*(axleWake(p,forward,side,speed,frontAxle-x,across,t,aa)
        +.86*axleWake(p,forward,side,speed,rearAxle-x,across,t,aa));
    }
    return clamp(wake,-1.,1.);
  }
`;
