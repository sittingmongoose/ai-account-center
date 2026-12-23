import * as THREE from 'three';

import { radius, tugArc, tugHeave, channel } from './tug-clock.js';

export const wash = { spacing:1.66, beam:1.14, divergence:.354 };
const segments = 9, {spacing}=wash, stern = 3.31;
const rail = 1.25;
export const flare = .34;

export function pilot(kit,tug) {
  const eye = new THREE.Vector3(0,100,70);
  kit.prepareView(viewer=>{
    eye.copy(viewer);
    kit.soundAt?.(0,tug,0,1.7,0);
    kit.soundAt?.(1,tug,-stern/tug.scale.x,0,0);
  });
  const course = new THREE.Vector2(), trim = new THREE.Vector3();
  const center = new THREE.Vector2(), ahead = new THREE.Vector2(), astern = new THREE.Vector2();
  const trail = Array.from({length:segments+1},()=>new THREE.Vector2());
  kit.tick(t=>{
    const arc = tugArc(t);
    channel(center,arc);
    for(let i=0;i<trail.length;i++) {
      const station = arc-spacing*i;
      channel(ahead,station+1.7);
      channel(astern,station-1.7);
      const axis = ahead.sub(astern).normalize();
      channel(trail[i],station);
      trail[i].addScaledVector(axis,-stern).sub(center);
      if(!i) course.copy(axis);
    }
    const heave = tugHeave(t);
    const roll = .038*Math.sin(1.71*t)+.013*Math.cos(2.81*t);
    const pitch = .019*Math.cos(2.07*t)+.008*Math.cos(3.43*t+.47);
    channel(ahead,arc+.85);
    channel(astern,arc-.85);
    const bend = ahead.add(astern).addScaledVector(center,-2);
    trim.set(pitch,roll,THREE.MathUtils.clamp(course.cross(bend)*radius/(.85*.85),-1,1));
    tug.position.set(center.x,-.124+heave,center.y+(kit.phase.heroStep??0));
    tug.rotation.set(roll,-Math.atan2(course.y,course.x),pitch,'YXZ');
  });
  return {eye:{value:eye},trim:{value:trim},course:{value:course},trail:{value:trail}};
}

export const courseUniforms = `uniform vec2 course, trail[${segments+1}];`;

export const tow = `
  ${courseUniforms}
  vec4 wakePath(vec2 p){
    vec2 off = p-trail[0], normal = off;
    float nearest = dot(off,off), age = 0.;
    float behind = 2.*dot(off,trail[1]-trail[0]);
    for(int i=0;i<${segments};i++){
      vec2 next = p-trail[i+1];
      float ahead = dot(next,trail[min(i+2,${segments})]-trail[i]);
      if(behind>=0. && ahead<0.){
        float t = behind/(behind-ahead);
        vec2 residual = mix(off,next,t);
        float dist = dot(residual,residual);
        if(dist<nearest){
          age = float(i)+t;
          nearest = dist;
          normal = residual;
        }
      }
      off = next;
      behind = ahead;
    }
    return vec4(sqrt(nearest),age*${spacing},normal*inversesqrt(.012+nearest));
  }
  float tugHull(vec2 d){
    float end = max((d.x-1.513)*.628,(-d.x-2.405)*1.236);
    return length(vec2(max(end,0.),d.y))-1.141;
  }
  vec2 crossing(vec2 p,vec2 direction,vec2 width,vec2 level){
    vec2 inv = inversesqrt(direction*direction+.000001)*mix(vec2(-1.),vec2(1.),step(vec2(0.),direction));
    vec2 mid = -p*inv, extent = width*abs(inv);
    vec2 lo = mid-extent, hi = mid+extent;
    float start = max(level.x,max(lo.x,lo.y));
    float end = min(level.y,min(hi.x,hi.y));
    return vec2(start,smoothstep(-.09,.055,end-start));
  }
  bool inReflection(vec2 p,vec2 direction,vec2 extent,float roof){
    vec2 halfDrift=direction*(.5*(roof+.1));
    return all(lessThan(abs(p+halfDrift),extent+abs(halfDrift)));
  }
  vec3 launch(vec3 water,vec2 d,vec2 direction,float heave,float scatter,vec2 offset){
    d -= direction*max(.0,-heave);
    if(!inReflection(d,direction,vec2(3.85,1.55),4.48)) return water;
    vec2 mast = crossing(d+vec2(.13,0.),direction,vec2(.12,.098),vec2(3.16,4.48));
    vec2 lights = crossing(d-vec2(1.06,0.),direction,vec2(.14,.98),vec2(3.06,3.22));
    vec2 cabin = crossing(d-vec2(.34,0.),direction,vec2(1.16,1.),vec2(.81,3.19));
    vec2 body = crossing(d,direction,vec2(3.79,1.48),vec2(.12,${rail}));
    vec3 image = mix(water,vec3(.37,.29,.19),mast.y*scatter);
    vec2 roof = d+direction*lights.x;
    vec3 signal = mix(vec3(1.71,.045,.018),vec3(.011,1.33,.38),step(0.,roof.y));
    image += lights.y*scatter*mix(amber*.64,signal,smoothstep(.71,.89,abs(roof.y)));
    float glass = smoothstep(2.12,2.26,cabin.x)*(1.-smoothstep(2.67,2.88,cabin.x));
    vec2 panes = d+direction*cabin.x;
    float post = smoothstep(.39,.49,abs(fract((panes.x+panes.y)*2.36)-.5));
    vec3 house = mix(vec3(.21,.033,.014),vec3(.63,.48,.33),smoothstep(1.68,1.86,cabin.x));
    house = mix(house,vec3(.013,.052,.067),glass*(1.-post*.64));
    house += amber*1.3*smoothstep(2.83,3.12,cabin.x)*scatter;
    image = mix(image,house,cabin.y);
    vec3 hullColor = mix(vec3(.006,.013,.016),vec3(.47,.066,.019),smoothstep(.93,1.06,body.x));
    float nearest = clamp(-dot(d,direction)/dot(direction,direction),.12,${rail});
    float roundBow = 1.-smoothstep(${flare}-.05,${flare}+.05,tugHull(d+direction*nearest));
    image = mix(image,hullColor,body.y*roundBow);
    vec3 tugImage = mix(water,image,.43+.46*scatter);
    return mix(tugImage,water,smoothstep(23.,32.,length(offset)));
  }
`;
