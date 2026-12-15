import { gustCycle, fenceHit } from './farm-clock.js';

export const pumpX = -22.3, pumpZ = 16.2, pumpLag = 2.3;
const range = Math.hypot(24 - pumpX, -32 - pumpZ);
const row = .153 * pumpX + .094 * pumpZ;
const lane = (54 * (24 - pumpX) - 37 * (-32 - pumpZ)) / range + .061 * range;
const windModes = [
  [1.293, 1.05, .184 * range + .099 * pumpZ],
  [3.45, 1.5, .466 * range],
  [2.58, .72, .466 * range - row + Math.PI],
  [.47, .46, lane],
  [.4488, .072, .4],
];
const yawModes = [[0.87, 0.16, row], [3.45, 0.3, .466 * range - 1.18], [0.4488, 0.06, 0.4]];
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

export const prairieWind = `
  uniform float seconds;
  vec3 windAt(vec2 p,float time){
    vec2 fault=vec2(24.,-32.)-p;
    float r=length(fault);
    vec2 inward=fault/max(.01,r);
    vec2 tangent=vec2(inward.y,-inward.x);
    float wave=.466*r+3.45*time;
    float lane=dot(inward,vec2(54.,-37.))+.061*r+.47*time;
    float filament=sin(lane+.72*sin(.37*lane-.26*time));
    float front=wave+.92*sin(dot(p,vec2(.153,.094))+.87*time)+.35*filament;
    float crest=.5+.5*sin(front);
    float ripple=sin(2.26*wave+.34*p.x-.23*p.y);
    float pulse=.52+.48*sin(.184*r+1.293*time+.099*p.y);
    float stream=smoothstep(-.61,.93,filament);
    float u=mod(time,${gustCycle}.),ga=u-5.9+.075*r,sg=step(.0001,time)*smoothstep(-.75,.35,ga)*(1.-smoothstep(1.9,4.4,ga))*(1.-smoothstep(42.,68.,r));
    float force=min(1.48,.11+(.58*crest*crest+.22*stream)*(.55+.45*pulse)+.14*pulse+.051*ripple+.52*sg*(.8+.2*sin(11.*u-.35*r)));
    float turn=.39+.29*sin(front-1.18)+.113*ripple+.28*sg;
    return vec3((inward+tangent*turn)*inversesqrt(1.+turn*turn),force);
  }
  vec4 baleAt(float time){
    float u=step(.0001,time)*mod(time,${gustCycle}.),r=smoothstep(1.9,3.45,u),s=(u-3.45)/1.7;
    float d=u<3.45?.25*r*r+.56*r*(1.-r)*sin(u*6.5):u<=${fenceHit}?.25+8.9*s*s:u<10.9?9.15+5.5*clamp(u-${fenceHit},0.,1.2):-2.765*(1.-smoothstep(11.4,13.7,u));
    return vec4(vec2(40.85,-3.65)+vec2(-.989,-.148)*d,d/.88,u<=${fenceHit}?1.:u<10.9?1.-smoothstep(5.2,6.6,u):smoothstep(11.3,12.1,u));
  }
`;
