import { servicePeriod, brakingAt, openingAt, closingAt, departingAt } from './metro-clock.js';
import { platform } from './metro-layout.js';
import { artwork } from './artwork.js';
import { scenery } from './scenery.js';
import { southConcourse } from './skyline-arcade.js';
import { displayWindow } from '../eye.js';
import { wind } from './skyline-shelter.js';
import * as THREE from 'three';

const approach = -12.6;
const easement = 40.4;
const half = easement * Math.atan2(8, easement - .8);
const bend = approach + 2 * half;
const radius = 11.6;
const end = bend + radius * Math.PI / 2;
const steel = 0x455464, iron = 0x1b222b, silver = 0x97a9bd, stone = 0x514d49;
const black = 0x090f17, brass = 0xc58848, amber = 0xffae4f;

function route(s, x = 0, y = 0) {
  if (s <= approach) return [x - 33, y, s];
  if (s < bend) {
    const first = s < approach + half;
    const a = (first ? s - approach : bend - s) / easement;
    const dx = easement * (1 - Math.cos(a)), dz = easement * Math.sin(a);
    return [(first ? -33 + dx : -31.4 - dx) + x * Math.cos(a), y,
      (first ? approach + dz : 3.4 - dz) - x * Math.sin(a)];
  }
  if (s >= end) return [platform.x - (s - end), y, platform.z + x];
  const a = (s - bend) / radius;
  return [platform.x + (radius + x) * Math.cos(a), y, 3.4 + (radius + x) * Math.sin(a)];
}

const curves = [
  [approach, approach + half, easement],
  [approach + half, bend, easement],
  [bend, end, radius],
];

function railJoints(start, stop) {
  const joints = [];
  for (const [from, to, r] of curves) {
    const first = Math.max(start, from), last = Math.min(stop, to);
    if (last <= first) continue;
    const length = last - first;
    const count = Math.ceil(length / (.45 * Math.sqrt(r / radius)));
    if (first > start) joints.push(first);
    for (let i = 1; i < count; i++) joints.push(first + length * i / count);
  }
  if (start < end && stop > end) joints.push(end);
  return joints;
}

function batch(track = false) {
  const positions = [], finishes = [], indices = [];
  const color = new THREE.Color();
  function ring(points, z) {
    return points.map(([x, y]) => track ? route(z, x, y) : [x, y, z]);
  }
  function face(vertices, tint, glow = 0, panels) {
    const start = positions.length / 3;
    color.set(tint);
    for (let i = 0; i < vertices.length; i++) {
      positions.push(...vertices[i]);
      if (panels) finishes.push(...panels[i], glow);
      else finishes.push(color.r, color.g, color.b, Array.isArray(glow) ? glow[i] : glow);
    }
    for (let i = 2; i < vertices.length; i++) indices.push(start, start + i - 1, start + i);
  }
  function loft(rings, tint, glow = 0, {openSides, buried} = {}) {
    face([...rings[0]].reverse(), tint, glow);
    for (let n = 1; n < rings.length; n++) {
      const a = rings[n - 1], b = rings[n];
      for (let i = 0; i < a.length; i++) {
        if (i === buried) continue;
        if (openSides && n === 2 && (i === 2 || i === 9)) continue;
        const j = (i + 1) % a.length;
        face([a[i], a[j], b[j], b[i]], tint, glow);
      }
    }
    face(rings.at(-1), tint, glow);
  }
  function box(x, y, z, w, h, d, tint, glow = 0, buried) {
    const points = [[x-w/2,y-h/2],[x+w/2,y-h/2],[x+w/2,y+h/2],[x-w/2,y+h/2]];
    const start = z - d/2, stop = z + d/2;
    const rings = [ring(points, start)];
    if (track && stop > approach && start < end) {
      for (const s of railJoints(start, stop)) rings.push(ring(points, s));
    }
    rings.push(ring(points, stop));
    loft(rings, tint, glow, {buried});
  }
  function geometry() {
    const g = new THREE.BufferGeometry();
    g.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
    g.setAttribute('finish', new THREE.Float32BufferAttribute(finishes, 4));
    g.setIndex(indices);
    g.computeVertexNormals();
    return g;
  }
  return { ring, loft, box, face, geometry };
}

function viaduct() {
  const { ring, loft, box, geometry } = batch(true);
  const bottom = 0, top = 2;
  const span = (x, y, w, h, tint, glow, buried) => box(x, y, (end-20)/2, w, h, end+20, tint, glow, buried);
  span(0, 3.97, 3.78, .44, stone, 0, top);
  span(0, 4.21, 3.84, .055, steel);
  for (const s of [-12, -6, 0, 5.95, end-.92]) {
    box(s > 10 ? .32 : 0, .22, s, 1.88, .44, 1.34, stone);
    box(0, 1.72, s, 1.22, 3, .89, stone);
    box(0, 3.55, s, 3.42, .4, 1.08, steel);
    const section = [[-.61,2.68],[.61,2.68],[1.66,3.36],[-1.66,3.36]];
    loft([ring(section,s-.44),ring(section,s+.44)],stone);
  }
  for (let s = -19.7; s < end-.12; s += .43) {
    box(0, 4.31, s, 2.02, .14, .21, iron);
    for (const side of [-1,1]) box(side*.54, 4.406, s, .32, .058, .17, steel, 0, bottom);
  }
  for (const side of [-1,1]) {
    const rail = side*.54;
    span(rail, 4.49, .06, .14, iron, 0, top);
    span(rail, 4.58, .118, .07, silver, .12);
    span(side*1.55, 4.3, .64, .09, steel);
    span(side*1.83, 4.4, .11, .14, iron);
    span(side*1.85, 3.73, .14, .13, steel);
    span(side*1.78, 3.42, .1, .57, iron, 0, bottom);
    span(side*1.78, 3.13, .28, .08, steel);
    for (const y of [4.69,4.96,5.24]) span(side*1.83, y, .046, .052, y === 5.24 ? silver : steel);
    for (let s = -13.55; s < end-.04; s += 1.04) {
      box(side*1.83,4.8,s,.066,.91,.066,steel, 0, bottom);
      box(side*1.83,3.43,s,.12,.56,.075,steel, 0, bottom);
      if (Math.round((s+13.55)/1.04)%5 === 0) {
        box(side*1.83,4.52,s,.135,.075,.19,amber,2.6);
      }
    }
    for (const s of [-10.8, 3.8]) {
      box(side*1.64,5.22,s,.083,1.8,.083,steel);
      box(side*1.64,6.25,s,.29,.68,.21,black);
      for (const i of [-1,1]) {
        box(side*1.64,6.25+i*.142,s+.115,.15,.15,.05,
          i === side ? (side > 0 ? 0xff3221 : 0x5fffd4) : iron, i === side ? 5 : 0);
        box(side*1.64,6.38+i*.142,s+.16,.28,.036,.23,steel);
      }
    }
  }
  box(0,1.875,-17,7.54,3.75,6,stone);
  box(0,6.08,-20.12,7.54,4.88,.24,black);
  for (const side of [-1,1]) {
    box(side*2.96,4.85,-17,1.62,2.2,6,stone);
    box(side*3.47,4.37,-13.96,.47,8.74,.38,stone);
    for (let i = 0; i < 14; i++) {
      box(side*2.68,.3+i*.59,-13.94,1.08,.566,.18,i%3 ? stone : 0x605851);
    }
    for (const s of [-14.8,-17.8]) {
      box(side*2.08,5.93,s,.19,.36,.16,amber,5);
    }
  }
  for (let i = 0; i < 24; i++) {
    const a = i*Math.PI/24, b = (i+1)*Math.PI/24;
    const point = (angle,r) => [Math.cos(angle)*r,5.95+Math.sin(angle)*r];
    const rim = [point(a,2.15),point(a,2.67),point(b,2.67),point(b,2.15)];
    loft([ring(rim,-20),ring(rim,-13.96)],iron);
    const block = [point(a+.004,2.15),point(a+.004,2.67),point(b-.004,2.67),point(b-.004,2.15)];
    loft([ring(block,-13.98),ring(block,-13.73)],i%3 ? 0x726961 : 0x605750);
    const left = point(b,2.65), right = point(a,2.65);
    const wall = [left,right,[right[0],8.68],[left[0],8.68]];
    loft([ring(wall,-20),ring(wall,-14)],stone);
  }
  for (const side of [-1,1]) box(side*3.21,7.31,-17,1.12,2.74,6,stone);
  box(0,8.81,-17,7.8,.28,6.6,steel);
  box(0,9.02,-17,7.56,.14,6.2,stone);
  artwork.station.headhouse(box,ring,loft);
  return geometry();
}

function carriage(cab) {
  const { ring, loft, box, face, geometry } = batch();
  function shell(z, width, height) {
    return ring([[-width+.14,.33],[width-.14,.33],[width,.52],[width,height-.32],
      [width-.055,height-.16],[width-.22,height-.035],[0,height],
      [-width+.22,height-.035],[-width+.055,height-.16],[-width,height-.32],[-width,.52]],z);
  }
  const sections = [shell(-2.25,.83,2.29),shell(-2.1,.95,2.39),shell(cab ? 1.42 : 2.1,.95,2.39)];
  if (cab) sections.push(shell(1.82,.91,2.25),shell(2.19,.83,1.85),shell(2.43,.7,1.28));
  else sections.push(shell(2.25,.83,2.29));
  loft(sections,0x8494a7,0,{openSides:true});
  box(0,.44,0,1.78,.25,4.24,iron);
  box(0,.31,0,1.23,.32,1.75,steel);
  if (!cab) {
    box(0,1.32,2.56,1.13,1.65,.67,black);
    for (let i = 0; i < 6; i++) box(0,1.32,2.3+i*.106,1.24,1.76,.048,steel);
  }
  for (const z of [-1.51,1.51]) {
    box(0,.27,z,1.37,.22,.98,iron);
    for (const x of [-.54,.54]) {
      for (const offset of [-.29,.29]) {
        const wheel = Array.from({length:12},(_,i) => {
          const a = i*Math.PI/6;
          return [.203+.203*Math.cos(a),z+offset+.203*Math.sin(a)];
        });
        loft([x-.082,x+.082].map(edge => wheel.map(([y,s]) => [edge,y,s])),steel);
      }
    }
  }
  for (const side of [-1,1]) {
    function panel(x,lo,hi,start,end,tint,glow) {
      const points=[[side*x,lo,start],[side*x,hi,start],[side*x,hi,end],[side*x,lo,end]];
      face(side>0 ? points : points.reverse(),tint,glow??0);
    }
    for(const [start,stop] of [[-2.1,-1.3],[-.72,.71],[1.29,cab?1.42:2.1]]){
      panel(.95,.52,2.07,start,stop,0x8494a7);
      panel(.969,1.11,2.05,start,stop,black);
      panel(.968,.9375,1.0225,start,stop,brass);
      panel(.966,.6585,.7015,start,stop,steel);
    }
    for (let i = 0; i < (cab ? 5 : 6); i++) {
      const z = -1.68+i*.67;
      const door = i === 1 || i === 4;
      if (door) {
        panel(.24,.565,2.07,z-.29,z+.29,0xffb269,1.06);
        panel(.25,1.778,1.948,z-.29,z+.29,0xffe2b3,3.2);
        panel(.25,.565,.815,z-.29,z+.29,iron);
        box(side*.58,.556,z,.82,.027,.58,brass);
        box(side*.58,2.065,z,.82,.028,.58,0xffd09a,2.15);
        box(side*.46,1.3,z-.196,.046,1.5,.033,brass,.46);
        for(const end of [-1,1]) {
          const a=z+end*.29;
          const wall=[[side*.95,.565,a],[side*.24,.565,a],[side*.24,2.07,a],[side*.95,2.07,a]];
          face(side===end ? wall : wall.reverse(),0xc48455,.51);
        }
        for (const half of [-1,1]) {
          const slide=half<0 ? -10 : -20;
          box(side*.988,1.33,z+half*.149,.022,1.57,.298,steel,slide);
          box(side*1.003,1.58,z+half*.14,.013,.682,.217,amber,slide-1.83);
          box(side*1.013,1.31,z+half*.011,.014,1.46,.021,iron,slide);
        }
        continue;
      }
      box(side*.991,1.58,z,.017,.682,.547,amber,1.65+i%3*.44);
      box(side*1.002,1.86,z,.014,.073,.547,0xffdc90,3.4);
      box(side*1.003,1.314,z,.015,.14,.31,0xb25b27,.8);
      box(side*1.013,1.422,z+.08,.015,.201,.153,0x583224);
      box(side*1.013,1.562,z+.08,.015,.12,.112,0x472c25);
    }
    box(side*.635,2.369,-.288,.069,.055,3.35,steel);
  }
  box(0,2.414,-.41,.99,.103,1.85,steel);
  for (let i = 0; i < 14; i++) box(0,2.473,-1.18+i*.116,.8,.025,.057,iron);
  if (cab) {
    const glass = (z, y, w) => ring([[-w,y-.085],[w,y-.085],[w,y],[-w,y]],z);
    loft([glass(1.79,2.296,.728),glass(2.216,1.87,.71),glass(2.35,1.51,.63)],0x162636);
    loft([glass(1.79,2.306,.03),glass(2.216,1.88,.03),glass(2.35,1.52,.03)],steel);
    box(0,2.274,1.798,.54,.083,.091,amber,2.9);
    box(0,.713,2.437,1.23,.181,.072,iron);
    for (const x of [-.52,.52]) {
      box(x,1.064,2.433,.342,.264,.126,black);
      box(x,1.064,2.501,.258,.168,.037,0xffcb82,13);
      box(x,1.064,2.526,.165,.122,.023,0xfff2d6,28);
    }
  } else {
    for (const x of [-.58,.58]) box(x,.94,-2.265,.151,.114,.038,0xff3421,3);
  }
  return geometry();
}

function surface(head, dispatch, panes) {
  return new THREE.ShaderMaterial({
    uniforms: { pose: { value: null }, head: { value: head }, dispatch: {value:dispatch} },
    transparent:panes,depthWrite:!panes,side:panes ? THREE.FrontSide : THREE.DoubleSide,
    vertexShader: `
      attribute vec4 finish;
      uniform mat4 pose;
      uniform vec4 dispatch,head;
      ${wind}
      ${artwork.night.recession}
      ${artwork.station.motion}
      varying vec4 paint;
      varying vec3 district;
      varying vec3 eye;
      varying vec3 n;
      void main() {
        paint = finish;
        vec3 point=position;
        bool city=finish.a<=metalwork;
        if(finish.a<=-10.) {
          point.x+=sign(point.x)*.049*smoothstep(0.,.11,dispatch.x);
          point.z+=(finish.a<=-20. ? .301 : -.301)*dispatch.x;
          paint.a=mod(-finish.a,10.);
          city=false;
        }else if(city) {
          point=weathered(position,finish,head,dispatch.z);
          if(finish.a>skylight)paint.a=metalwork-finish.a;
        }
        district = (pose * vec4(point,1.)).xyz;
        vec4 p = modelViewMatrix * vec4(city?ward(point):point,1.);
        eye = -p.xyz;
        n = normalMatrix * normal;
        gl_Position = projectionMatrix * p;
      }
    `,
    fragmentShader: `
      uniform vec4 head,dispatch;
      ${artwork.station.fittings}
      varying vec4 paint;
      varying vec3 district;
      varying vec3 eye;
      varying vec3 n;
      void main() {
        if (district.x < -75.291 || district.z < -20.31) discard;
        vec3 N = normalize(n);
        vec3 V = normalize(eye);
        vec3 R = reflect(-V,N);
        float rim = pow(1.-clamp(dot(N,V),0.,1.),4.);
        float wet = smoothstep(.02,.23,paint.b);
        float sky = smoothstep(-.32,.86,R.y);
        float strip = pow(max(0.,dot(R,normalize(vec3(.43,.72,-.56)))),32.);
        float speck = dot(district.xyz,vec3(1.56,3.97,2.68));
        float grain = mix(fract(52.982 * fract(speck)),.5,smoothstep(.25,.5,52.982*fwidth(speck)));
        vec3 light = vec3(.16,.19,.24) + vec3(.43,.51,.67)*max(0.,N.y)
          + vec3(.38,.26,.18)*max(0.,N.x);
        vec3 c = paint.rgb*light*(.81+.31*grain);
        c += (.022+wet*.22+rim*.17)*(sky*vec3(.37,.55,.79)+2.4*strip);
        vec2 delta = district.xz-head.xy;
        float along = dot(delta,head.zw);
        float across = abs(dot(delta,vec2(-head.w,head.z)));
        float pool = smoothstep(-.42,.23,along)*(1.-smoothstep(.35,5.,along))
          * (1.-smoothstep(.55,1.55+.16*along,across));
        c += vec3(1.,.52,.19)*pool*(.13+wet*1.8)*max(0.,N.y);
        float tunnel=(1.-smoothstep(1.58,2.14,abs(district.x+33.)))*step(4.31,district.y)*step(district.y,7.64);
        c *= 1.-tunnel*.78*(1.-smoothstep(-16.,-12.,district.z));
        c += paint.rgb*max(0.,paint.a);
        vec2 pixel=max(vec2(.003),fwidth(paint.xy));
        if(paint.a<skylight+.25) c=arcadeLight(paint,district,sky,rim,strip,dispatch.z,pixel,eye);
        else c=stationLight(c,paint,district,V,rim,dispatch);
        float inside=(1.-smoothstep(1.23,1.53,abs(district.z-15.)))*step(4.35,district.y)*step(district.y,7.3);
        c *= mix(1.,smoothstep(-20.,-15.8,district.z),tunnel)*mix(1.,smoothstep(-74.6,-68.8,district.x),inside);
        if(district.z<-19.97 && district.y<8.68) {
          vec2 pane=district.xy*vec2(1.29,.73);
          float post=smoothstep(.018,.062,abs(fract(pane.x)-.5));
          float course=smoothstep(.0,.06,abs(fract(pane.y*4.)-.5));
          vec3 masonry=vec3(.086,.069,.056)*(.79+.18*grain)*(.66+.34*course);
          float lamp=step(.78,fract(.839*floor(pane.x)+.47*floor(pane.y)));
          float window=smoothstep(.18,.27,fract(pane.x))*smoothstep(.29,.38,fract(pane.y));
          c=mix(masonry,vec3(.029,.072,.119)+vec3(1.,.49,.16)*lamp*.77,window*post);
        }
        gl_FragColor = vec4(c,coated(paint,-2.)?.38+.42*rim:1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}

export function metro(kit) {
  const line = new THREE.Group();
  kit.root.add(line);
  const head = new THREE.Vector4();
  const dispatch = new THREE.Vector4();
  function add(geometry,panes=false) {
    const material = surface(head,dispatch,panes);
    const mesh = new THREE.Mesh(geometry, material);
    material.uniforms.pose.value = mesh.matrix;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    line.add(mesh);
    return mesh;
  }
  const bridge=add(scenery('viaduct',viaduct));
  const coach = scenery('coach',()=>carriage(false));
  const cars = [add(scenery('engine',()=>carriage(true))), add(coach), add(coach), add(coach), add(coach)];
  const platforms=add(scenery('west-hall',()=>artwork.station.westHall(batch(true),end,false)));
  platforms.name='West Hall platforms';
  platforms.userData.crosses=true;
  kit.phase.ground=0;
  const south=southConcourse(platforms.geometry);
  kit.prepareView?.(() => {
    const {config,closeup}=kit.phase;
    platforms.geometry.setDrawRange(displayWindow(config) && !closeup ? south : 0,Infinity);
  });
  const glazing=add(scenery('west-roof',()=>artwork.station.westHall(batch(true),end,true)),true);
  glazing.name='West Hall glazing';
  kit.animate(t => {
    line.visible = t > 0;
    line.scale.y = Math.max(t, THREE.MathUtils.smoothstep(t, 0, .76));
  });
  kit.prepareView?.(() => kit.soundAt?.(0,cars[2],0,1,0));
  kit.tick(seconds => {
    const travel=kit.phase.enabled ? seconds : 0;
    const t=(travel+5)%servicePeriod-5;
    const stop=brakingAt, restart=departingAt, ramp=2.2;
    const coast=THREE.MathUtils.clamp(t-stop,0,ramp);
    const depart=Math.max(0,t-restart);
    const lead=4+6*(Math.min(stop,t)+coast-.5*coast*coast/ramp)
      +8.25*(depart<ramp ? .5*depart*depart/ramp : depart-.5*ramp);
    const open=THREE.MathUtils.smoothstep(t,openingAt,openingAt+.42)*(1-THREE.MathUtils.smoothstep(t,closingAt,closingAt+.49));
    dispatch.set(open,THREE.MathUtils.smoothstep(t,10.28,10.39),travel,0);
    for (const [i, car] of cars.entries()) {
      const s = lead-i*4.93;
      car.visible = s > -23 && s < end+35;
      const [ax,,az] = route(s-1.51), [bx,,bz] = route(s+1.51);
      car.position.set((ax+bx)/2,4.615,(az+bz)/2);
      const yaw = Math.atan2(bx-ax,bz-az);
      car.rotation.y = yaw;
      car.updateMatrix();
      if (!i) {
        const x = Math.sin(yaw), z = Math.cos(yaw);
        head.set(car.position.x+2.5*x,car.position.z+2.5*z,x,z);
      }
    }
  });
  return {line,fixed:[bridge,platforms,glazing]};
}
