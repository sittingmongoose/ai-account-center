export const firstSwell=1, followingSwell=-1.65, wavePeriod=5.6, followingGain=.68;
export const sailingRate=.019, earshot=51;
export const pilot=[4.16,49.5,1.96,1.91,.22];
export const routes=[[.284,65,.98,1,.0],[1.97,61,.78,1.22,.91],pilot,[4.81,77.4,1.16,.81,.77]];

export const cloudDrift=`
  vec3 overhead(sampler2D painting,highp vec2 at,highp vec2 dx,highp vec2 dy) {
    at.x-=seconds*.0021;
    vec3 clouds=textureGrad(painting,at,dx,dy).rgb;
    float end=smoothstep(.31,.49,abs(float(fract(at.x))-.5));
    return end>0. ? mix(clouds,textureGrad(painting,at+vec2(.5,0.),dx,dy).rgb,end) : clouds;
  }
`;

export function courseAt(time,route) {
  return route[0]+time*sailingRate*route[3];
}

const wings=70, swingOut=[-.1,.12], turnAway=[.1,.36];
const portion=(v,[from,to])=>Math.min(1,Math.max(0,(v-from)/(to-from)));
const ease=t=>t*t*(3-2*t);
const quickness=(t,[from,to])=>6*t*(1-t)/(to-from);

export function passage(at,angle,radius,{x,z},folded) {
  const s=Math.sin(angle),c=Math.cos(angle);
  at.x=x+radius*s;
  at.z=z-radius*c;
  at.course=angle;
  at.far=0;
  if(!folded || c<=swingOut[0]) return at;
  const depth=Math.max(0,radius-z-28);
  const lane=z-radius+depth*depth/(17+depth);
  const wide=Math.max(0,wings-radius);
  const out=portion(c,swingOut),away=portion(c,turnAway);
  const span=radius+wide*ease(out),far=ease(away),climb=lane-at.z;
  const dx=span*c-wide*quickness(out,swingOut)*s*s;
  const dz=radius*s*(1-far)-climb*quickness(away,turnAway)*s;
  at.x=x+span*s;
  at.z+=climb*far;
  at.course=Math.atan2(dz,dx);
  at.far=far;
  return at;
}

export function impactAge(time,offset) {
  return ((time+offset)%wavePeriod+wavePeriod)%wavePeriod;
}

export function centeredWave(time,offset) {
  const age=impactAge(time,offset);
  return age<wavePeriod/2 ? age : age-wavePeriod;
}
