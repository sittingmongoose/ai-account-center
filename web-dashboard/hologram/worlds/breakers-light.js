import { firstSwell, followingSwell, wavePeriod } from './coast-clock.js';
import { shaderFloat } from './motion-phase.js';

export const impact = [11.21,-6.62];

const lighting = `
  uniform float daylight, twilight, sweepAngle, reveal;
  uniform vec3 sun, viewer, reefScale, reefOrigin;
  uniform highp sampler3D brine;
  varying vec3 p;
  vec3 scatter(vec3 n, float air) {
    vec3 view = normalize((viewer-p)*reefScale);
    vec3 normal = normalize(n/reefScale);
    vec3 coast = p*reefScale+reefOrigin;
    vec2 lamp = normalize(coast.xz-vec2(-5.,-9.));
    float beam = smoothstep(.931,.999,dot(lamp,vec2(cos(sweepAngle),sin(sweepAngle))));
    float crest = smoothstep(.38,6.9,p.y);
    float edge = 1.-abs(dot(normal,view));
    vec3 key = normalize(mix(vec3(-.66,.411,-1.),sun,daylight));
    float rim = pow(max(0.,dot(view,-key)),4.);
    float light = max(0.,dot(normal,key))+.68*rim*(.32+edge);
    vec3 blue = vec3(.082,.173,.282)+vec3(.44,.57,.74)*(.35*crest+.82*light);
    vec3 white = vec3(.31,.55,.74)+vec3(1.81,1.62,1.41)*light;
    float facing = clamp(.54-.39*normal.x+.25*normal.y,.12,1.);
    float nearCape = 1.-smoothstep(13.,28.,coast.x);
    float lit = (.21+.79*crest)*(.21+.79*nearCape)*(.35+facing+.26*edge);
    vec3 amber = vec3(1.,.53,.245)*(twilight*(.29+light)+(1.-daylight)*lit*(.33+.85*beam));
    return (mix(blue,white,daylight)+amber)*air;
  }
`;

const output = `
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const curl = `
  vec3 waveAt(float s, float profile, float secondary, vec4 fold, float age, float instant,
              out float plunge, out float height, out vec4 current) {
    float swellPhase = (instant-age)*1.27;
    float z = -6.2+8.9*s;
    float crossSea = sin(1.07*z-1.51*instant+.19*swellPhase);
    float lag = .51*s*s+.16*s+.053*crossSea+.19*s*sin(swellPhase);
    float t = age-lag;
    float birth = smoothstep(-3.54,-1.16,t)*(1.-smoothstep(1.49,1.96,age));
    float body = birth*(1.-smoothstep(-.02,1.66,t))*(1.-smoothstep(.41,1.,abs(s)));
    plunge = smoothstep(-1.04,.26,t);
    height = (1.24+1.43*smoothstep(-1.74,.04,t))*(1.-secondary*.32);
    float peak = smoothstep(.26,.49,profile)*(1.-smoothstep(.59,.76,profile));
    float ruffle = .072*crossSea+.059*sin(2.23*z+1.84*instant)+.046*sin(5.41*z-3.45*instant+swellPhase);
    height *= body*(1.+.069*cos(.52*z+swellPhase)+(.29+.71*peak)*ruffle);
    float x = 11.69+.47*s+.17*crossSea+4.51*clamp(-t,0.,3.54)-.77*max(0.,t);
    vec2 section = mix(fold.xy,fold.zw,plunge);
    float fissure = .038*sin(8.7*z+2.1*instant)+.039*cos(6.41*z-2.37*instant);
    float aeration = peak*plunge;
    height += body*(peak*fissure+.047*sin(4.8*z+3.21*section.x-1.27*t));
    vec3 point = vec3(x+section.x+ruffle*(.35+1.57*peak)-.49*plunge*peak,section.y*height-.035,z);
    current = vec4(profile,body,aeration,t);
    return point;
  }
`;

const waveVertex = curl+`
  attribute vec4 fold;
  attribute vec4 tangentPair;
  uniform vec2 swells, impacts;
  uniform float seconds;
  varying vec3 p, upward;
  varying vec4 flow;
  float runup(float age) {
    return smoothstep(.0,.43,age)*(1.-smoothstep(.47,2.65,age));
  }
  void main() {
    if (position.y>1.5) {
      float u = position.x, s = position.z;
      vec2 age = mod(impacts+5.6-tangentPair.w-.31*u,5.6);
      float surge = runup(age.x)+.68*runup(age.y);
      float chop = sin(3.7*s+4.9*seconds-11.*u)+.52*sin(6.8*s-3.3*seconds+16.*u);
      float spill = smoothstep(.0,.68,u);
      vec2 xz = fold.xy+tangentPair.xy*(.28+.72*surge)*spill;
      float y = fold.z+(.08+.16*surge)*chop+surge*(.24+.49*spill+tangentPair.z);
      p = vec3(xz.x,y,xz.y);
      upward = normalize(vec3(tangentPair.x,1.+spill,tangentPair.y));
      float fade = smoothstep(.0,.12,u)*(1.-smoothstep(.69,1.,u))*fold.w;
      flow = vec4(u,fade*(.41+.59*surge),-1.-surge,s);
      gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
      return;
    }
    float s = position.z;
    float age = mix(swells.x,swells.y,position.y);
    float plunge, height;
    p = waveAt(s,position.x,position.y,fold,age,seconds,plunge,height,flow);
    vec2 tangent = mix(tangentPair.xy,tangentPair.zw,plunge);
    upward = normalize(vec3(-tangent.y*height,tangent.x,.0001));
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const waveFragment = lighting+`
  varying vec3 upward;
  varying vec4 flow;
  uniform float seconds;
  void main() {
    bool wash = flow.z<0.;
    float rollDepth = .37*sin(p.z*1.51+1.94*flow.w);
    vec3 stream = vec3(p.z+rollDepth,flow.x*16.+flow.w*4.75+.28*rollDepth,.33*seconds);
    if (wash) stream = vec3(flow.w+.18*sin(10.*flow.x+seconds*3.),flow.x*5.-seconds*2.9,seconds*.69);
    vec3 rolls = texture(brine,stream*vec3(.041,.028,.053)).rgb-.5;
    vec3 lace = texture(brine,(stream+rolls*.46)*vec3(.16,.071,.085)).rgb-.5;
    vec3 grain = texture(brine,stream*.49+lace*.24).rgb-.5;
    float bubble = rolls.r+.48*lace.b+.3*grain.g;
    float cap = wash ? .79 : smoothstep(.12,1.,flow.z+1.17*bubble);
    float vein = 1.-smoothstep(.02,.14,abs(bubble+.22*rolls.b));
    float foam = clamp(cap*(.72+.7*bubble+.43*vein)+.26*vein*smoothstep(.44,.81,flow.z+rolls.g),0.,1.);
    vec3 view = normalize((viewer-p)*reefScale);
    vec3 face = normalize(cross(dFdx(p),dFdy(p)));
    vec3 n = normalize(upward);
    if (dot(view,n/reefScale)<0.) n = -n;
    n = normalize(n+.09*face+.33*rolls+.34*lace+.21*grain);
    vec3 normal = normalize(n/reefScale);
    float rim = pow(1.-clamp(dot(normal,view),0.,1.),3.);
    float shine = pow(max(0.,dot(reflect(-view,normal),sun)),92.)*daylight;
    float high = smoothstep(.0,2.86,p.y);
    vec3 sea = mix(vec3(.003,.019,.042),vec3(.009,.13,.181),high)*(.7+1.54*daylight);
    vec3 sky = scatter(n,.31*rim+.085*high+.06*lace.r);
    if (!wash) {
      float spill = smoothstep(-.47,.26,flow.w);
      float line = flow.x-.535+.059*rolls.b+.044*lace.r;
      float edge = 1.-smoothstep(.017,.13,abs(line));
      float lip = min(1.,edge*(.24+flow.z));
      float mantle = smoothstep(.48,.85,flow.x);
      float cells = smoothstep(.22,.36,abs(lace.b+rolls.r*.58+.91*grain.g));
      float bubbles = smoothstep(.096,.39,bubble+.18*vein+.07*spill);
      float froth = .062+.67*bubbles+.58*cells;
      foam = clamp(froth*(.68*lip+(.23+.24*spill)*cap)+.27*bubbles*(.12+spill),0.,1.);
      sea = mix(vec3(.003,.016,.038),vec3(.009,.101,.154),high*(1.-.52*mantle))*(.82+2.11*daylight);
      sea += vec3(.013,.138,.152)*(.23*vein*cap+.66*lip+.28*cap*cells);
      sky *= .39+.53*lip+.39*cells*flow.z;
    }
    vec3 color = mix(sea+sky,scatter(n,.54+.36*cap+.61*bubble+.21*vein),foam);
    color += vec3(1.7,1.34,.9)*shine;
    float weight = smoothstep(.0,.67,p.y+.19*grain.r)*smoothstep(.0,.37,flow.y);
    if (wash) {
      float lacework = smoothstep(-.18,.18,bubble+.22*vein-.17*(1.+flow.z));
      weight = smoothstep(.0,.23,p.y)*flow.y*(.14+.86*lacework);
    }
    gl_FragColor = vec4(color,reveal*weight*(.61+.34*foam+.04*rim));
`+output;

const flight = `
  attribute vec4 launch;
  attribute vec3 velocity;
  uniform vec2 impacts;
  varying vec3 p;
  float age() {
    return mix(impacts.x,impacts.y,launch.y)-launch.x;
  }
  vec3 airborne(vec3 source,vec3 v,float t) {
    return source+t*(v-vec3(.47,4.905,.09)*t);
  }
`;

const sheetVertex = flight+`
  attribute vec3 film;
  varying vec4 trail;
  varying vec3 salt;
  void main() {
    float s = film.x, u = film.y;
    float elapsed = age();
    float t = max(0.,elapsed-(1.-u)*launch.z);
    float seed = launch.w;
    float yaw = .79*sin(seed)+.46*sin(3.25*u+seed)+s*.37;
    vec3 across = vec3(cos(yaw),.31*sin(3.*seed+4.*u),sin(yaw));
    float scallop = sin(5.*s+seed+3.4*u)+.58*sin(14.*u+seed+9.*s);
    vec3 v = velocity*(.55+.45*u);
    v.y += .49*scallop;
    p = airborne(position,v,t);
    float width = film.z*(.34+1.39*t)*(.89+.16*scallop);
    p += across*width*(s+.22*sin(11.*u+seed));
    p.xz += vec2(sin(13.*u+seed),cos(6.*u-seed))*.23*t;
    float strength = smoothstep(.0,.1,t)*(1.-smoothstep(.65,1.86,t));
    trail = vec4(s,u,strength,t);
    salt = vec3(seed+s*film.z*1.88,4.3*u,seed*.4+t*.55);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    if (elapsed<=0. || elapsed>=launch.z+1.86) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const sheetFragment = lighting+`
  varying vec4 trail;
  varying vec3 salt;
  void main() {
    vec3 a = texture(brine,salt*vec3(.11,.054,.21)).rgb-.5;
    vec3 b = texture(brine,salt*vec3(.43,.19,.42)+a*.094).rgb-.5;
    vec3 c = texture(brine,salt*vec3(1.32,.52,.77)+b*.12).rgb-.5;
    float froth = a.x+.59*b.g+.32*c.r;
    float fringe = abs(trail.x)+.42*b.r+.26*c.b;
    float edge = (1.-smoothstep(.48,1.,fringe))*(1.-smoothstep(.84,1.,abs(trail.x)));
    float holes = smoothstep(-.29,.035,froth-.23*trail.y-.17*trail.w+.21);
    float tip = 1.-smoothstep(.81,1.,trail.y+.23*b.g+.17*c.b);
    float weight = edge*holes*tip*trail.z*smoothstep(.02,.38,p.y);
    vec3 face = normalize(cross(dFdx(p),dFdy(p)));
    vec3 n = normalize(.53*face+.85*a+.67*b+vec3(-.13,.29,0.));
    float silver = smoothstep(.09,.39,froth+.47*c.g);
    vec3 color = scatter(n,.71+.67*froth+.34*trail.y+.62*silver);
    gl_FragColor = vec4(color,.83*weight*reveal);
`+output;

const mistVertex = flight+`
  attribute vec3 origin;
  varying vec3 center, radii;
  varying vec3 vapor;
  void main() {
    float t = max(0.,age());
    float haze = step(launch.z,0.);
    float drift = 1.-exp(-1.26*t);
    float rise = (1.-exp(-1.87*t))*.54;
    center = origin+velocity*vec3(drift*.97,rise,drift*.97);
    center += vec3(.59*t*t,-mix(.66,.134,haze)*t*t,-.25*t);
    float radius = abs(launch.z)*(.31+1.16*drift);
    radii = vec3(1.+.31*t+.45*haze,1.17-.61*haze,.96)*radius;
    p = center+position*radii;
    float strength = smoothstep(.0,.44,t)*(1.-smoothstep(.89,3.21+haze*1.27,t));
    vapor = vec3(strength,launch.w+t*.57,haze);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    if (vapor.x<=0.) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const mistFragment = lighting+`
  varying vec3 center, radii;
  varying vec3 vapor;
  void main() {
    vec3 ray = normalize((p-viewer)/radii);
    vec3 entry = (p-center)/radii;
    vec3 nearest = entry-ray*dot(entry,ray);
    float chord = 1.-dot(nearest,nearest);
    if (chord<=0. || vapor.x<=0.) discard;
    float r = sqrt(chord);
    vec3 q = nearest-ray*r*.57;
    float density = 0.;
    vec3 eddy = vec3(0.);
    for (int i=0;i<3;i++) {
      vec3 offset = q*vec3(1.17,.86,1.)+vec3(-vapor.y,-vapor.y,0.);
      vec3 billow = textureLod(brine,offset*.078,0.).rgb-.5;
      float detail = textureLod(brine,offset*.29+billow*.13,0.).r-.5;
      float y = center.y+q.y*radii.y;
      density += smoothstep(.0,.43,y)*smoothstep(.31,1.08,chord+1.27*billow.g+.73*detail);
      eddy += billow;
      q += ray*r*.57;
    }
    vec3 n = normalize(nearest-ray*r+.66*eddy);
    vec3 color = scatter(n,.92+.32*n.y+.22*eddy.x);
    float opacity = mix(.108,.046,vapor.z)*vapor.x*r*density;
    gl_FragColor = vec4(color,reveal*opacity);
`+output;

const dropVertex = flight+curl+`
  uniform vec2 swells;
  uniform float seconds;
  uniform float pixels;
  varying vec4 bead;
  varying float gleam;
  void main() {
    float swell = mix(swells.x,swells.y,launch.y);
    float t = max(0.,age());
    vec3 speed0 = velocity;
    float strength = 1.;
    float sprayAt = -.19-.91*launch.w;
    bool blowing = swell>sprayAt && swell<min(0.,sprayAt+.42);
    if (blowing) {
      float s = 1.38*fract(13.52*launch.x+8.24*velocity.z)-.69;
      t = swell-sprayAt;
      float plunge,height;
      vec4 current;
      vec3 lip = waveAt(s,8./14.,launch.y,vec4(.31,.99,-1.08,.97),sprayAt,seconds-t,plunge,height,current);
      speed0 = vec3(-2.46+.37*velocity.z,1.32+.14*velocity.y-.36*velocity.z,.34*velocity.x);
      p = airborne(lip,speed0,t);
      strength = current.y*(1.-smoothstep(.19,.42,t))*(.39+.31*plunge)*(1.-smoothstep(-.09,0.,swell));
    } else p = airborne(position,speed0,t);
    vec4 v = modelViewMatrix*vec4(p,1.);
    vec2 motion = (modelViewMatrix*vec4(speed0-vec3(.94,9.81,.18)*t,0.)).xy;
    float speed = length(motion);
    float size = .5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz)*launch.z/max(1.,-v.z);
    if (blowing) size *= .61;
    float stretch = 1.+min(2.15,.111*speed);
    float weight = strength*smoothstep(.0,blowing?.052:.16,t)*smoothstep(.03,.39,p.y);
    weight *= min(1.,.19+size)*(.39+.61*launch.w);
    bead = vec4(motion/max(.0001,speed),stretch,weight);
    gleam = blowing?.52:launch.w;
    gl_PointSize = clamp(max(size,1.11)*stretch,1.4,24.);
    gl_Position = projectionMatrix*v;
    if (weight<=0.) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const dropFragment = lighting+`
  varying vec4 bead;
  varying float gleam;
  void main() {
    vec2 coord = (gl_PointCoord-.5)*vec2(2.,-2.);
    float across = dot(coord,vec2(-bead.y,bead.x));
    float d = dot(coord,coord)+across*across*(bead.z*bead.z-1.);
    float alpha = 1.-smoothstep(.14,1.,d);
    vec3 color = scatter(normalize(viewer-p),1.31+2.84*gleam*gleam+.58*alpha);
    gl_FragColor = vec4(color,alpha*bead.w*reveal);
`+output;

const flungMove = `
  uniform float seconds;
  uniform vec2 impacts;
  uniform float reveal;
  varying vec3 p;
  vec3 flungFrom(vec3 fate,float side){
    return vec3(${impact[0]}+1.6*side,.5,${impact[1]}+1.9*(fate.x-.5));
  }
  vec3 flungSpeed(vec3 fate,vec3 from,float hang){
    return vec3((mix(-34.,45.,fate.x)-from.x)/hang,4.905*hang,(mix(4.,58.,fate.y)-from.z)/hang);
  }
  Mote launch(){
    float later=step(.62,seed.x),delay=.05+.42*seed.y*seed.y;
    float age=mix(impacts.x,impacts.y,later)-delay;
    float swell=floor((seconds+mix(${shaderFloat(firstSwell)},${shaderFloat(followingSwell)},later))/${shaderFloat(wavePeriod)});
    vec3 fate=chance(vec2(seed.z*271.+later*7.,swell));
    float hang=1.25+1.95*sqrt(fate.z);
    vec3 from=flungFrom(fate,seed.w-.5),speed=flungSpeed(fate,from,hang);
    float t=clamp(age,0.,hang);
    p=from+t*(speed-vec3(0.,4.905*t,0.));
    vec3 going=speed-vec3(0.,9.81*t,0.);
    float shown=smoothstep(.02,.2,age)*(1.-smoothstep(hang-.09,hang,age))*reveal;
    float wobble=1.+.16*sin(age*21.+seed.w*40.);
    return Mote(p,going*.013*wobble,(.085+.17*seed.w*seed.w*seed.w)/wobble,vec4(1.,1.,1.,shown),vec4(0.));
  }
`;

const flungPaint = lighting+`
  vec4 surface(){
    vec2 q=vec2(film.x*(1.3-.42*film.y),film.y);
    float r=dot(q,q),body=1.-smoothstep(.28,1.,r);
    vec2 g=q-vec2(-.28,.4),h=q-vec2(.26,-.46);
    float glint=exp(-7.*dot(g,g)),heel=exp(-6.*dot(h,h));
    vec3 color=scatter(normalize(viewer-p),1.)*(.9+4.2*glint+1.5*heel);
    return vec4(color,tint.a*body*min(1.,.34+.24*r+glint+.6*heel));
  }
`;

export const flung={move:flungMove,paint:flungPaint};
export const wave={vertexShader:waveVertex,fragmentShader:waveFragment};
export const sheet={vertexShader:sheetVertex,fragmentShader:sheetFragment};
export const mist={vertexShader:mistVertex,fragmentShader:mistFragment};
export const drop={vertexShader:dropVertex,fragmentShader:dropFragment};
