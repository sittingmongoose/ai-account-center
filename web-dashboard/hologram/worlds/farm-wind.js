import { gustCycle, fenceHit } from './farm-clock.js';

export const pumpX = -22.3, pumpZ = 16.2;
const reach = Math.hypot(24-pumpX,-32-pumpZ);
export const windModes = [
  [1.293,1.05,1.335,0],
  [.47,.46,5.337,.135],
  [2*Math.PI/gustCycle,.132,.6,0],
  [2.21,.656,-.6,.241],
  [5.26,.347,.9,.12],
];
export const pumpLag = 2.3;
const yawModes = windModes.filter(mode => mode[3]).map(([rate,,phase,gain]) => [rate,gain,phase]);
export const yawLag = 1.7, meanSpeed = 2, crankStart = .7, crankRatio = .375;

function harmonics(modes, lag) {
  return modes.map(([rate, gain, phase]) => {
    const h = phase - Math.atan(rate * lag);
    const scale = gain / Math.sqrt(1 + (rate * lag) ** 2);
    return { rate, scale, h, cosine: Math.cos(h), sine: Math.sin(h) };
  });
}

export const drive = harmonics(windModes, pumpLag);
export const steering = harmonics(yawModes, yawLag);

export function pumpAngle(t) {
  const start = 1 - Math.exp(-t / pumpLag);
  let theta = meanSpeed * (t - pumpLag * start);
  for (const {rate, scale, h, cosine, sine} of drive) {
    theta += scale * ((cosine - Math.cos(rate * t + h)) / rate - sine * pumpLag * start);
  }
  return theta;
}

export function crank(theta) {
  return theta * crankRatio + crankStart;
}

export function pumpStroke(t) {
  return Math.floor(crank(pumpAngle(Math.max(0, t))) / Math.PI);
}

function ramp(v) {
  const x = Math.max(0,Math.min(1,v));
  return x*x*(3-2*x);
}

export function wheatForce(time,x,z,tilt) {
  const r = Math.hypot(24-x,-32-z);
  const across = .721*(x-pumpX)+.693*(z-pumpZ);
  const delay = .088*(r-reach)+.024*across;
  const lag = time+delay;
  const spread = Math.min(1,.6*Math.abs(delay)+.027*Math.abs(across));
  const eddy = spread*Math.sin(.109*across+.351*lag+.127*delay+2.31);
  const curl = spread*Math.sin(.164*across+.84*lag-.71*delay+.31*eddy);
  const wake = spread*Math.sin(.194*across-1.63*lag+.41*delay+.97*curl);
  const parcel = lag+.72*curl+.24*wake+.43*eddy;
  const age = lag+2-gustCycle*Math.floor((lag+2)/gustCycle)-2;
  const strike = ramp((age+.87)/1.16)*(1-ramp((age-1.92)/2.39))*(1-ramp((r-39)/27));
  const clocks = [parcel+.039*across,lag+.62*delay+.17*across,lag,lag+.46*wake-.145*across-.36*eddy,lag+.29*curl+.063*across];
  let pressure = 0, turn = .39+.18*strike;
  for(let i=0;i<windModes.length;i++) {
    const [rate,gain,phase,yaw] = windModes[i];
    const mode = Math.sin(rate*clocks[i]+phase);
    pressure += gain*mode;
    turn += yaw*mode;
  }
  const force = Math.max(.052,Math.min(1.48,.58+.205*pressure+strike*(.41+.083*wake+.036*eddy)+.059*curl*wake));
  if (tilt) {
    const dx = 24-x, dz = -32-z;
    tilt.set(dx+dz*turn,0,dz-dx*turn).normalize().multiplyScalar(.045*force);
  }
  return force;
}

const clocks = ['parcel+.039*across','lag+.62*delay+.17*across','lag','lag+.46*wake-.145*across-.36*eddy','lag+.29*curl+.063*across'];
const waves = windModes.map(([rate,gain,phase,yaw],i) =>
  `    mode=sin(${rate}*(${clocks[i]})+(${phase})); pressure+=${gain}*mode;${yaw ? 'turn+='+yaw+'*mode;' : ''}`).join('\n');

export const prairieWind = `
  uniform float seconds;
  vec3 windAt(vec2 p,float time){
    vec2 fault=vec2(24.,-32.)-p;
    float r=length(fault);
    vec2 inward=fault/max(.01,r);
    float across=dot(p-vec2(${pumpX},${pumpZ}),vec2(.721,.693));
    float delay=.088*(r-${reach.toFixed(8)})+.024*across;
    float lag=time+delay;
    float spread=min(1.,.6*abs(delay)+.027*abs(across));
    float eddy=spread*sin(.109*across+.351*lag+.127*delay+2.31);
    float curl=spread*sin(.164*across+.84*lag-.71*delay+.31*eddy);
    float wake=spread*sin(.194*across-1.63*lag+.41*delay+.97*curl);
    float parcel=lag+.72*curl+.24*wake+.43*eddy;
    float age=mod(lag+2.,${gustCycle}.)-2.;
    float strike=smoothstep(-.87,.29,age)*(1.-smoothstep(1.92,4.31,age))*(1.-smoothstep(39.,66.,r));
    float pressure=0.,turn=.39+.18*strike,mode;
${waves}
    float force=clamp(.58+.205*pressure+strike*(.41+.083*wake+.036*eddy)+.059*curl*wake,.052,1.48);
    return vec3((inward+vec2(inward.y,-inward.x)*turn)*inversesqrt(1.+turn*turn),force);
  }
  vec4 baleAt(float time){
    float u=step(.0001,time)*mod(time,${gustCycle}.),r=smoothstep(1.9,3.45,u),s=(u-3.45)/1.7;
    float d=u<3.45?.25*r*r+.56*r*(1.-r)*sin(u*6.5):u<=${fenceHit}?.25+8.9*s*s:u<10.9?9.15+5.5*clamp(u-${fenceHit},0.,1.2):-2.765*(1.-smoothstep(11.4,13.7,u));
    return vec4(vec2(40.85,-3.65)+vec2(-.989,-.148)*d,d/.88,u<=${fenceHit}?1.:u<10.9?1.-smoothstep(5.2,6.6,u):smoothstep(11.3,12.1,u));
  }
`;

export const funnelFoot = [24,-32], inflowTwist = .39, gustPace = 11.4;

export function streamline(x,z) {
  const dx = x-funnelFoot[0], dz = z-funnelFoot[1];
  const r = Math.max(3,Math.hypot(dx,dz));
  return [r,Math.atan2(dx,dz)-inflowTwist*Math.log(r)];
}

export function streamPoint(r,lane) {
  const angle = lane+inflowTwist*Math.log(r);
  return [funnelFoot[0]+r*Math.sin(angle),funnelFoot[1]+r*Math.cos(angle)];
}

export const inflow = `
  const vec2 gustWeave=vec2(.16,7.);
  vec2 streamline(vec2 p) {
    vec2 d=p-vec2(${funnelFoot.map(v=>v.toFixed(1))});
    float r=max(3.,length(d));
    return vec2(r,atan(d.x,d.y)-${inflowTwist}*log(r));
  }
  vec2 streamStep(vec2 p,vec2 shift) {
    vec2 d=p-vec2(${funnelFoot.map(v=>v.toFixed(1))});
    float near=1./max(9.,dot(d,d)),toward=dot(d,shift);
    return vec2(toward*sqrt(near),(d.y*shift.x-d.x*shift.y-${inflowTwist}*toward)*near);
  }
  vec2 gustLane(vec2 stream,float time) {
    return gustWeave*vec2(stream.x+${gustPace}*time,stream.y);
  }
`;
