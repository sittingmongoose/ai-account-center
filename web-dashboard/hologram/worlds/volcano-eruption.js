import { charge, ventPosition } from './volcano-plume.js';
import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { bursts, cycle, strikes, storm, thunderAge } from './eruption-clock.js';

const turn = Math.PI*2;
const flung = 120;

export function eruptionLight(seconds) {
  let flare = .31+.085*Math.cos(seconds*3.8)+.05*Math.sin(seconds*8.9);
  for (const start of bursts) {
    const age = THREE.MathUtils.euclideanModulo(seconds-start+.03+cycle/2,cycle)-cycle/2;
    flare += (.42+.095*Math.cos(start*4.5))*Math.exp(-12*age**2);
  }
  const age=thunderAge(seconds);
  const cloud=.94*(1-THREE.MathUtils.smoothstep(age,.24,.53))+.06*(1-THREE.MathUtils.smoothstep(age,.25,1.03));
  const flash=.78*THREE.MathUtils.smoothstep(age,0,.24)*cloud;
  return {flare: Math.min(1,flare),flash};
}

const common = `
  uniform float seconds, flare, flash, reveal;
  varying vec3 radiance;
  const vec3 vent = vec3(-20.,41.6,-88.);
  float hash(float x) {
    vec3 p = fract(vec3(x)*vec3(.1031,.11369,.13787));
    p += dot(p,p.yzx+19.19);
    return fract((p.x+p.y)*p.z);
  }
  vec3 lava(float heat) {
    return mix(vec3(.78,.022,.002), vec3(3.45,.82,.014), smoothstep(.04,.74,heat))
      +vec3(2.15,1.82,.34)*smoothstep(.64,1.,heat);
  }
`;

const retirement = `
  void retire() {
    gl_Position = vec4(2.,2.,2.,1.);
    gl_PointSize = 1.;
    radiance = vec3(0.);
  }
`;

const fountain = `
  attribute vec4 launch;
  attribute vec4 grain;
  float age, heat, radius, strength;
  vec3 tangent;
  vec3 flight(float along) {
    float clock = seconds-launch.x;
    float eventId = floor(clock/${cycle})*49.+grain.x;
    float elapsed = mod(clock,${cycle});
    float angle = launch.y+.72*(hash(eventId)-.5);
    vec3 outward = vec3(cos(angle),0.,sin(angle));
    float speed = launch.z*(.8+.24*hash(eventId+12.));
    float up = launch.w*(.91+.09*hash(eventId+36.));
    float lengthTime = grain.y*(.78+.32*hash(eventId+7.));
    age = max(0.,elapsed-along*lengthTime);
    float stretch = age*4.905/up;
    strength = smoothstep(0.,.075,elapsed-along*lengthTime)*(1.-smoothstep(.72,1.13,stretch));
    strength *= 1.-smoothstep(6.12,6.6,elapsed);
    float thread = .5+.5*sin(19.*age+grain.x+sin(age*29.+grain.x)-along*27.);
    radius = grain.z*(.56+.58*thread+1.05*exp(-along*along*260.))
      *(.32+.68*exp(-age*1.9))*strength;
    heat = clamp(1.02-.74*stretch+.12*thread-.22*along,0.,1.);
    tangent = normalize(outward*speed+vec3(0.,up-9.81*age,0.));
    return vent + outward*(grain.w+speed*age) + vec3(0.,age*(up-4.905*age),0.);
  }
`;

const strands = `
  ${fountain}
  void main() {
    vec3 p = flight(position.z);
    vec3 side = normalize(cross(tangent,vec3(0.,1.,0.)));
    vec3 n = side*position.x+cross(side,tangent)*position.y;
    p += radius*n;
    radiance = lava(heat)*strength*(.68+.32*flare)*(.74+.26*n.y)*(.76+.24*heat);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const bombs = `
  ${fountain}
  void main() {
    vec3 p = flight(0.);
    float spin = age*6.+grain.x;
    vec3 q = vec3(position.x*.82,position.y*1.38,position.z);
    q.xy = mat2(cos(spin),sin(spin),-sin(spin),cos(spin))*q.xy;
    p += q*grain.z*strength;
    float skin = sin(dot(position,vec3(7.,13.,3.))+grain.x);
    float crust = smoothstep(.04,.58,age)*smoothstep(-.32,.48,skin);
    float crack = 1.-smoothstep(.04,.24,abs(skin-.08));
    radiance = (mix(lava(heat-.1),vec3(.028,.007,.009),crust*.96)+lava(heat)*crack*.45)*strength;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const sparks = `
  ${fountain}
  ${retirement}
  uniform float pixels;
  varying float halo;
  void main() {
    vec3 p;
    float size;
    halo = position.y;
    if (halo>.5) {
      p = flight(position.x);
      size = radius*10.5+.24;
      radiance = vec3(1.02,.15,.008)*strength*(.105+.092*flare)*(1.-.42*position.x);
    } else {
      float t = mod(seconds-launch.x,grain.y);
      float id = floor((seconds-launch.x)/grain.y)*19.+grain.x;
      float a = launch.y+hash(id)*1.4;
      vec3 dir = vec3(cos(a),0.,sin(a));
      float speed = launch.z*(.68+.42*hash(id+7.));
      float rise = launch.w*(.8+.2*hash(id+2.));
      float drag = position.z;
      float distanceTime = (1.-exp(-drag*t))/drag;
      vec3 wind = vec3(3.8,-9.81/drag,.48);
      p = vent+dir*grain.w+wind*t+(dir*speed+vec3(0.,rise,0.)-wind)*distanceTime;
      p.xz += vec2(sin(t*2.6+a),cos(t*1.9+a))*min(1.,t*t)*drag*.75;
      float life = t/grain.y;
      float ground = 42.-.66*max(0.,length(p.xz-vent.xz)-4.4);
      float fade = smoothstep(0.,.1,t)*(1.-smoothstep(.63,1.,life))*smoothstep(-.8,.6,p.y-ground);
      float glint = pow(.5+.5*sin(t*7.+grain.x+sin(t*3.+a)),6.);
      size = grain.z*(1.+glint*.55);
      radiance = lava(.94-life*.98-position.x*.32)*fade*(.16+.82*glint);
    }
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    float diameter = size*.5*pixels*projectionMatrix[1][1]/max(1.,gl_Position.w);
    gl_PointSize = clamp(diameter,1.45,42.);
    radiance *= min(1.,diameter/gl_PointSize);
    if (all(equal(radiance,vec3(0.)))) retire();
  }
`;

function geometry(data,indices) {
  const geo = new THREE.BufferGeometry();
  for (const [key,array] of Object.entries(data)) {
    geo.setAttribute(key,new THREE.Float32BufferAttribute(array,key==='position' ? 3 : 4));
  }
  if (indices) geo.setIndex(indices);
  return geo;
}

function ring(indices,start,sides) {
  for (let j=0;j<sides;j++) {
    const a = start+j, b = start+(j+1)%sides;
    indices.push(a,b,a+sides,b,b+sides,a+sides);
  }
}

function fountainGeometry(random) {
  const streams = {position:[],launch:[],grain:[]}, faces = [];
  const spray = {position:[],launch:[],grain:[]};
  const clots = {position:[],launch:[],grain:[]};
  const stone = new THREE.IcosahedronGeometry(1);
  for (let i=0;i<48;i++) {
    const bank = Math.floor(i/6), lane = i%6;
    const angle = lane*turn/6+bank*2.4+random()*.53;
    const crown = lane===0, broad = lane===1 || lane===4;
    const launch = [bursts[bank]+random()*.21,angle,
      broad ? 6.2+random()*3.3 : 1.3+random()*5.6,
      crown ? 21.4 : 12.3+random()*7.2];
    const grain = [i,1.27+random()*.94,.126+random()*.16,random()*1.42];
    for (let k=0;k<=28;k++) {
      if (k<28) ring(faces,streams.position.length/3,4);
      for (let j=0;j<4;j++) {
        streams.position.push(Math.cos(j*turn/4),Math.sin(j*turn/4),k/28);
        streams.launch.push(...launch);
        streams.grain.push(...grain);
      }
      spray.position.push(k/28,1,0);
      spray.launch.push(...launch);
      spray.grain.push(...grain);
    }
  }
  for (let i=0;i<90;i++) {
    const launch = [bursts[i%8]+random()*.37,random()*turn,1+random()*9,10+random()*11];
    const grain = [i+100,0,.07+random()**2*.24,random()*1.65];
    clots.position.push(...stone.attributes.position.array);
    for (let j=0;j<stone.attributes.position.count;j++) {
      clots.launch.push(...launch);
      clots.grain.push(...grain);
    }
  }
  stone.dispose();
  for (let i=0;i<6900;i++) {
    const drift = i%4===0, burst = i%3===0;
    spray.position.push(random(),0,drift ? .72+random()*.74 : .06+random()*.21);
    spray.launch.push(burst ? bursts[i%8]+random()*.48 : random()*6,
      random()*turn,random()**1.6*13+.4,drift ? 19+random()*17 : 8+random()*14);
    spray.grain.push(random()*512,burst ? cycle : 4.3+random()*3,
      .083+random()**3*.38,random()*2.3);
  }
  for (let i=1;i<=flung;i++) {
    const [aside,pace,rise,wait] = [.618034,.754878,.569840,.324718].map(step => i*step%1);
    spray.position.push(.4*wait,0,.04+.05*rise);
    spray.launch.push(8*wait,.38+.4*aside,28+20*pace,16+10*rise);
    spray.grain.push(7*i%512,7+2*rise,.62+.66*((aside+pace)%1),2*wait);
  }
  return [geometry(streams,faces),geometry(clots),geometry(spray)];
}

const discharge = `
  ${retirement}
  attribute vec4 channel;
  uniform vec3 chargeOffset;
  #ifdef AUREOLE
    uniform float pixels;
  #endif
  varying float halo;
  void main() {
    if (flash<=0.) {
      retire();
      halo = 0.;
      return;
    }
    float t = mod(seconds,${storm}.);
    float id = floor(seconds/${storm}.)*3.+step(${strikes[1]},t)+step(${strikes[2]},t);
    float start = t<${strikes[1]} ? ${strikes[0]} : (t<${strikes[2]} ? ${strikes[1]} : ${strikes[2]});
    float along = channel.w;
    float dt = max(0.,t-start);
    float leader = smoothstep(.113+.076*along,.142+.076*along,dt);
    vec3 pulses=max(vec3(0.),dt-vec3(.199,.289,.374));
    vec3 stroke=smoothstep(vec3(.186,.277,.363),vec3(.199,.289,.374),vec3(dt))*exp(-pulses*vec3(24.,28.,35.));
    float energy=flash*leader*(.18+dot(stroke,vec3(2.18,1.34,.92)));
    float crackle=1.+.13*sin(dt*34.+id*5.)*exp(-2.8*dt);
    vec3 p = position+chargeOffset*(1.-along);
    p.xz += sin(along*vec2(14.,19.)+id*3.)*sin(along*3.14159)*1.4;
    p.x += (hash(id+3.)-.5)*along*8.;
    p += channel.xyz;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    halo = 1.;
    #ifdef AUREOLE
      float diameter = 2.1*pixels*projectionMatrix[1][1]/max(1.,gl_Position.w);
      gl_PointSize = clamp(diameter,2.,58.);
      radiance = mix(vec3(.42,.13,.66),vec3(.21,.052,.34),along)*energy*crackle;
    #else
      radiance = mix(vec3(5.6,3.8,6.8),vec3(3.1,1.35,5.3),along)*energy*crackle;
    #endif
  }
`;

function lightning(random) {
  const core = {position:[],channel:[]}, glow = {position:[],channel:[]}, faces = [];
  function fork(start,end,count,width,offset) {
    const path = [start,end];
    for (let n=1;n<count;n*=2) {
      for (let i=n-1;i>=0;i--) {
        const a = path[i], b = path[i+1];
        const scale = a.distanceTo(b)*.34;
        const mid = a.clone().lerp(b,.5);
        mid.x += (random()-.5)*scale;
        mid.z += (random()-.5)*scale;
        mid.y += (random()-.5)*scale*.45;
        path.splice(i+1,0,mid);
      }
    }
    const axis = end.clone().sub(start).normalize();
    const side = axis.clone().cross(new THREE.Vector3(0,0,1)).normalize();
    const up = axis.clone().cross(side);
    for (const [i,p] of path.entries()) {
      const along = offset+i/count*(1-offset);
      const radius = width*(1-.79*(i/count)**3);
      if (i<count) ring(faces,core.position.length/3,3);
      for (let j=0;j<3;j++) {
        const v = side.clone().multiplyScalar(Math.cos(j*turn/3)*radius)
          .addScaledVector(up,Math.sin(j*turn/3)*radius);
        core.position.push(...p.toArray());
        core.channel.push(...v.toArray(),along);
      }
      if (width>.04) {
        glow.position.push(...p.toArray());
        glow.channel.push(0,0,0,along);
      }
    }
    return path;
  }
  const trunk = fork(ventPosition.clone().add(charge),new THREE.Vector3(10,23,-92),64,.092,0);
  for (let j=0;j<8;j++) {
    const i = 4+j*6, sign = j%2 ? -1 : 1;
    const end = trunk[i].clone().add(new THREE.Vector3(sign*(4+random()*10),-3-random()*8,random()*6-3));
    const branch = fork(trunk[i],end,16,.043,i/64);
    if (j%2===0) fork(branch[8],branch[8].clone().add(new THREE.Vector3(-2,-4,1)),8,.026,(1+i/64)/2);
  }
  return [geometry(core,faces),geometry(glow)];
}

export function volcanoEruption(kit,light) {
  let seed = 70871;
  function random() {
    seed = (Math.imul(seed,1664525)+1013904223)>>>0;
    return seed/4294967296;
  }
  const viewport = new THREE.Vector4();
  const lightningUniforms = {...light,chargeOffset:light.chargeOffset??{value:new THREE.Vector3()},flash:{
    get value() { return kit.phase?.enabled===false ? 0 : light.flash.value; },
  }};
  function add(name,geo,shader,points=false,bolt=false,thrown=0) {
    const uniforms = {...(bolt ? lightningUniforms : light)};
    if (points) uniforms.pixels = {value:900};
    const material = new THREE.ShaderMaterial({
      uniforms,defines: points ? {AUREOLE:1} : {},
      transparent:true,depthWrite:false,blending:THREE.AdditiveBlending,
      vertexShader: common+shader,
      fragmentShader: `
        uniform float reveal;
        varying vec3 radiance;
        #ifdef AUREOLE
          varying float halo;
        #endif
        void main() {
          vec3 color = radiance*reveal*vec3(.78,.72,.68);
          #ifdef AUREOLE
            vec2 uv = gl_PointCoord*2.-1.;
            float r = dot(uv,uv);
            color *= max(0.,1.-r)*mix(.26+1.3*exp(-6.*r),exp(-3.*r),halo);
          #endif
          gl_FragColor = vec4(color,1.);
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
        }
      `,
    });
    const object = points ? new THREE.Points(geo,material) : new THREE.Mesh(geo,material);
    object.name = name;
    object.userData.light = true;
    object.raycast = () => {};
    object.frustumCulled = false;
    const settled = geo.attributes.position.count-thrown;
    if (points) object.onBeforeRender = renderer => {
      uniforms.pixels.value = renderer.getCurrentViewport(viewport).w;
      if (thrown) geo.setDrawRange(0,settled+(kit.phase?.folded ? 0 : thrown));
    };
    kit.root.add(object);
  }
  const get=scenerySet('eruption',()=>[...fountainGeometry(random),...lightning(random)]);
  add('Molten fountain',get(0),strands);
  add('Spinning lava clots',get(1),bombs);
  add('Airborne cinders',get(2),sparks,true,false,flung);
  add('Volcanic lightning',get(3),discharge,false,true);
  add('Ionized air',get(4),discharge,true,true);
}
