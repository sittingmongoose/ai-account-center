export const outbound = [-23,53,-.45,.82];
export const slipways = [[0,-100],[-40,-100]];
export const fleet = [{scale:.62,tanker:false,lead:.36},{scale:.46,tanker:true,lead:.86}];
export const seaRim = 129;
export const ribs = [[-15.34,.58],[-14.98,.79],[-14.4,.982],[12.83,.982],[14,.66],[14.94,.36],[15.52,.023]];
export const beam = 6.05, surge = [.98,.23], heave = [.094,.047];

const fairway = [
  [-15,-140],[-15,-134],[-15,-124],[-15.4,-114.5],[-23,-103.5],[-30.5,-91],[-25,-74.5],[-8.5,-67],
  [8,-74.5],[13.8,-91],[6.5,-103.5],[-4.2,-114.5],[-4.5,-124],[-4.5,-134],[-4.5,-140],
];
const reaches = fairway.length-3, knots = 256, cruise = 3.2;
const distance = {from:103,to:131,least:.3};
const sinking = 1.4;
const wakeFit = 14;

function bend(point,slope,u) {
  const i = Math.max(0,Math.min(reaches-1,Math.floor(u))), t = u-i, r = 1-t;
  const [a,b,c,d] = fairway.slice(i,i+4);
  const weight = [r*r*r/6,(3*t*t*t-6*t*t+4)/6,(-3*t*t*t+3*t*t+3*t+1)/6,t*t*t/6];
  const rate = [-r*r/2,(3*t*t-4*t)/2,(-3*t*t+2*t+1)/2,t*t/2];
  for(let k=0;k<2;k++) {
    point[k] = weight[0]*a[k]+weight[1]*b[k]+weight[2]*c[k]+weight[3]*d[k];
    slope[k] = rate[0]*a[k]+rate[1]*b[k]+rate[2]*c[k]+rate[3]*d[k];
  }
}

function farness(z) {
  const t = Math.max(0,Math.min(1,(-z-distance.from)/(distance.to-distance.from)));
  return 1-(1-distance.least)*t*t*(3-2*t);
}

const passageTime = (()=>{
  const steps = 4096, times = new Float64Array(steps+1), point = [0,0], slope = [0,0];
  for(let i=1;i<=steps;i++) {
    bend(point,slope,(i-.5)*reaches/steps);
    times[i] = times[i-1]+Math.hypot(...slope)*reaches/steps/(cruise*farness(point[1]));
  }
  const lap = times[steps], table = new Float64Array(knots+1);
  for(let k=1,i=0;k<knots;k++) {
    const due = lap*k/knots;
    while(times[i+1]<due) i++;
    table[k] = (i+(due-times[i])/(times[i+1]-times[i]))*reaches/steps;
  }
  table[knots] = reaches;
  return {lap,table};
})();
export const lap = passageTime.lap;

function station(share) {
  const at = share*knots, i = Math.min(knots-1,Math.floor(at)), {table} = passageTime;
  return table[i]+(table[i+1]-table[i])*(at-i);
}

export function voyage() {
  const point = [0,0], slope = [0,0], past = [0,0], along = [0,0];
  let c = 1, s = 0, size = 1;
  function sternAgo(u,span) {
    bend(past,along,Math.max(0,u-span*size/Math.hypot(...slope)));
    const pace = Math.hypot(...along), stern = ribs[0][0]*size;
    const x = past[0]+stern*along[0]/pace-point[0], z = past[1]+stern*along[1]/pace-point[1];
    const behind = ribs[0][0]-(x*c-z*s)/size, aside = (x*s+z*c)/size;
    return [behind,aside,behind*behind+aside*aside];
  }
  return (pose,trail,ship,time,rim=seaRim)=>{
    const u = station(((time/lap+ship.lead)%1+1)%1);
    bend(point,slope,u);
    const speed = Math.hypot(...slope);
    size = ship.scale*farness(point[1]);
    c = slope[0]/speed;
    s = -slope[1]/speed;
    const [u1,v1,d1] = sternAgo(u,wakeFit*.5), [u2,v2,d2] = sternAgo(u,wakeFit);
    const skew = Math.atan2(v1*d2-v2*d1,u1*d2-u2*d1);
    const swell = time*(1.18-.39*ship.scale)+9*ship.lead;
    const beyond = Math.max(0,-point[1]-distance.from)*(rim-seaRim)/(seaRim-distance.from);
    pose.set(point[0],point[1]-beyond,Math.atan2(s,c),size);
    trail.set(d1 ? 2*(v1*Math.cos(skew)-u1*Math.sin(skew))/d1 : 0,skew,
      heave[0]*Math.sin(swell*1.38)+heave[1]*Math.sin(swell*2.23),-point[1]-seaRim);
  };
}

export const passage = `
  vec3 current(vec4 ship){
    float t = clock*(1.18-.39*ship.w)+ship.x;
    float run = ${surge[0]}*sin(t*.21)+${surge[1]}*sin(t*.43);
    float lift = ${heave[0]}*sin(t*1.38)+${heave[1]}*sin(t*2.23);
    return vec3(run*cos(ship.z),lift,-run*sin(ship.z))*ship.w;
  }
`;

export const sailing = `
  uniform vec4 fleet[${fleet.length}], trails[${fleet.length}];
  mat4 sail(mat4 part){
    int slot = part[3].x<${(slipways[0][0]+slipways[1][0])/2}. ? 1 : 0;
    vec4 ship = fleet[slot], trail = trails[slot];
    vec2 slip = slot==1 ? vec2(${slipways[1]}) : vec2(${slipways[0]});
    vec2 way = ship.w*vec2(cos(ship.z),sin(ship.z));
    vec3 berth = vec3(ship.x-dot(way,slip),ship.w*trail.z-${sinking}*max(0.,trail.w),ship.y+way.y*slip.x-way.x*slip.y);
    return mat4(way.x,0.,-way.y,0.,0.,ship.w,0.,0.,way.y,0.,way.x,0.,berth,1.)*part;
  }
`;

export const wakePlacement = `
  const vec4 outboundShip = vec4(${outbound});
  struct WakePose {
    vec2 center;
    float scale;
    mat2 turn;
    vec3 motion;
    vec2 bend;
    float faded;
  };
  WakePose wakePose(vec4 ship,mat2 frame,vec2 anchor,vec3 motion,vec2 bend,float faded){
    float c=cos(ship.z),s=sin(ship.z);
    motion.xz=motion.xz*frame;
    return WakePose(anchor+ship.xy*frame,ship.w,mat2(c,s,-s,c)*frame,motion,bend,faded);
  }
  vec2 wakeCourse(vec2 d,vec2 bend){
    float c = cos(bend.y), s = sin(bend.y), astern = max(0.,${ribs[0][0]}-d.x);
    vec2 aft = vec2(max(0.,c*astern+s*d.y),c*d.y-s*astern);
    float turned = max(.0001,abs(bend.x)*aft.x), rest = 1.-bend.x*aft.y, swept = atan(turned,rest);
    return vec2(rest>0. ? aft.x*swept/turned : swept/abs(bend.x),
      (2.*aft.y-bend.x*dot(aft,aft))/(1.+length(vec2(turned,rest))));
  }
`;

export const plates = ribs.slice(1).map(([b,right],i)=>{
  const [a,left] = ribs[i];
  const slope = beam*.5*(right-left)/(b-a);
  const length = Math.hypot(1,slope);
  return [-slope,1,a*slope-beam*.5*left].map(n=>n/length);
});

export const waterline = `
  float skin(vec2 p){
    vec3 point = vec3(p.x,abs(p.y),1.);
    float gap = max(${ribs[0][0]}-p.x,p.x-${ribs.at(-1)[0]});
    ${plates.map(n=>`gap=max(gap,dot(point,vec3(${n.map(v=>v.toFixed(7))})));`).join('\n')}
    return gap;
  }
`;

export const displacement = `
  vec3 wash(vec3 water,vec2 d,vec2 course,float gap,vec3 wave,float pixel,float load,float reach) {
    float age = course.x;
    float foam = .46+.89*wave.z+.36*wave.x;
    float aft = smoothstep(-15.1,-14.1,d.x);
    float tail = (1.-aft)*(1.-smoothstep(1.,reach,age));
    float boil = 0., trail = 0.;
    if(tail>0.) {
      float flow = clock*2.7+wave.z*2.;
      float track = abs(course.y+.32*sin(age*.56-flow*.42)+.66*wave.x);
      float ridge = track-2.18-age*.28;
      float spread = .58+age*.044+pixel*.32;
      boil = exp(-track*track/(1.86+age*.29));
      float curl = sin(age*1.73-track*1.13-flow);
      float train = exp(-abs(ridge+.39*curl)/spread);
      train += .34*exp(-abs(ridge+1.3+.62*curl)/spread);
      trail = tail*(boil*(.72+.37*curl)+train*(.51+.25*curl));
    }
    float bow = ${ribs.at(-1)[0]}-d.x;
    float surge = .29*wave.y+.17*wave.z;
    float fore = 1.-smoothstep(1.,14.,bow);
    float pressure = 0.;
    if(fore>0.) {
      float shoulder = gap-.29*max(0.,bow-2.6);
      pressure = fore*exp(-abs(shoulder-.47+surge)/(pixel*.4+.29));
    }
    float contact = exp(-abs(gap-.11+surge)/(pixel*.33+.185));
    float crest = load*(pressure*.87+contact*(.38+.62*smoothstep(9.,15.,d.x))+trail);
    float lace = smoothstep(.03,.91,foam+.28*crest);
    water *= 1.-.51*tail*boil;
    water += vec3(.023,.19,.21)*(trail+.61*pressure);
    return mix(water,vec3(.72,.91,.93)+amber*.48*max(0.,wave.y),min(1.,crest*lace));
  }
`;

export const beacon = `
  float beacons(vec2 q,vec3 dock,vec2 ray,vec2 wave){
    float side = sign(dock.x);
    float count = dock.y<-100.?6.:12.;
    vec2 p = q+ray*1.59+wave*1.61;
    float bay = clamp(2.*floor(((p.x-dock.x)*side+.72)/4.6),0.,count-2.);
    float arc = sin((bay+.5)*3.14159/count);
    vec2 light = vec2(dock.x+side*(1.58+2.3*bay),dock.y+.08+1.45*arc*arc);
    vec2 delta = (p-light)*vec2(1.74,.49);
    float spacing = (dock.y-dock.z-3.1)/3.;
    p = q+ray*.78+wave*1.12-vec2(dock.x-.8*side,dock.y-1.55);
    p.y += spacing*clamp(floor(.5-p.y/spacing),0.,3.);
    p *= vec2(1.06,1.32);
    return 1./(1.+3.2*min(dot(delta,delta),dot(p,p)));
  }
`;
