export const outbound = [-23,53,-.45,.82];
export const anchorage = [[9,-82.5,-.19,.82,false],[-25,-95.5,.29,.46,true]];
export const ribs = [[-15.34,.58],[-14.98,.79],[-14.4,.982],[12.83,.982],[14,.66],[14.94,.36],[15.52,.023]];
export const beam = 6.05, surge = [.98,.23], heave = [.094,.047];

export const passage = `
  const vec4 carrier = vec4(${anchorage[0].slice(0,4)});
  const vec4 tanker = vec4(${anchorage[1].slice(0,4)});
  vec3 current(vec4 ship){
    float t = clock*(1.18-.39*ship.w)+ship.x;
    float run = ${surge[0]}*sin(t*.21)+${surge[1]}*sin(t*.43);
    float lift = ${heave[0]}*sin(t*1.38)+${heave[1]}*sin(t*2.23);
    return vec3(run*cos(ship.z),lift,-run*sin(ship.z))*ship.w;
  }
`;

export const departing = `
  vec3 departure(out vec4 vessel,mat2 frame,vec2 anchor,vec2 axis){
    vessel=vec4(${outbound});
    vec3 motion=current(vessel);
    motion.xz=motion.xz*frame;
    vessel.xy=anchor+vessel.xy*frame;
    vessel.z+=atan(-axis.y,axis.x);
    return motion;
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
  vec3 wash(vec3 water,vec2 d,float gap,vec3 wave,float pixel,float load,float reach) {
    float age = max(0.,${ribs[0][0]}-d.x);
    float flow = clock*2.7+wave.z*2.;
    float foam = .46+.89*wave.z+.36*wave.x;
    float bend = age*(.04+.006*age)+.32*sin(age*.56-flow*.42);
    float track = abs(d.y+bend+.66*wave.x);
    float ridge = track-2.18-age*.28;
    float spread = .58+age*.044+pixel*.32;
    float aft = smoothstep(-15.1,-14.1,d.x);
    float tail = (1.-aft)*(1.-smoothstep(1.,reach,age));
    float boil = exp(-track*track/(1.86+age*.29));
    float curl = sin(age*1.73-track*1.13-flow);
    float train = exp(-abs(ridge+.39*curl)/spread);
    train += .34*exp(-abs(ridge+1.3+.62*curl)/spread);
    float trail = tail*(boil*(.72+.37*curl)+train*(.51+.25*curl));
    float bow = ${ribs.at(-1)[0]}-d.x;
    float shoulder = gap-.29*max(0.,bow-2.6);
    float surge = .29*wave.y+.17*wave.z;
    float pressure = (1.-smoothstep(1.,14.,bow))*exp(-abs(shoulder-.47+surge)/(pixel*.4+.29));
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
