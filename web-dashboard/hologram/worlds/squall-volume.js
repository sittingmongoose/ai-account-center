import * as THREE from 'three';
import { volumeJitter } from './squall-field.js';

const vertexShader = `
  varying vec3 entry;
  uniform vec3 eye;
  uniform float enclosed;
  uniform vec3 bank;
  void main() {
    entry = position+bank*position.y;
    if (enclosed>.5) entry+=eye-vec3(18.5,41.,-32.)-bank*41.;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(entry,1.);
    if (enclosed>.5) gl_Position.z=0.;
  }
`;

export const chartClearance = `  uniform float towerHeight;
  float chartClearance(vec3 ray) {
    if (span<0. || (eye.y>30.*towerHeight && ray.y>=0.)) return 1.;
    vec2 side = vec2(ray.z,-ray.x);
    float crossing = abs(dot(eye.xz+vec2(3.,2.),side));
    if (crossing>span*abs(ray.z)+4.61*length(side)) return 1.;
    float inv = 1./max(.00001,dot(ray.xz,ray.xz));
    float vertical = abs(ray.y)<.00001?.00001:ray.y;
    float eave=24.56*towerHeight, cap=26.68*towerHeight;
    float pitch=-1.727*vertical/towerHeight;
    float distance2 = 36.;
    for (int i=0; i<5; i++) {
      float x = 10.4*float(i)-span;
      if (x>span+.01) break;
      vec3 delta = eye-vec3(x-3.,0.,-2.);
      float along = -dot(delta.xz,ray.xz)*inv;
      float altitude = delta.y+ray.y*along;
      if(altitude>eave){
        float direction=dot(ray.xz,ray.xz)-pitch*pitch;
        float edge=along+(eave-altitude)/vertical;
        float tip=along+(cap-altitude)/vertical;
        float t=direction>.0001 ? clamp(((4.52-pitch*edge)*pitch-dot(delta.xz,ray.xz))/direction,
                                       min(edge,tip),max(edge,tip)) : edge;
        vec2 q=delta.xz+ray.xz*t;
        float radius=4.52+pitch*(t-edge);
        distance2=min(distance2,dot(q,q)+18.49-radius*radius);
      }
      along += (clamp(altitude,.65*towerHeight,eave)-altitude)/vertical;
      vec2 gap = delta.xz+ray.xz*along;
      distance2 = min(distance2,dot(gap,gap));
    }
    return smoothstep(18.49,19.83,distance2);
  }`;

const fragmentShader = `
  uniform float closeup;
  uniform vec3 bank;
  vec3 domain;
  uniform float seconds, reveal, span;
  uniform vec3 eye;
  uniform highp sampler3D field, shadeMap;
  uniform sampler2D profile;
  uniform vec2 drift;
  varying vec3 entry;

  const vec3 foot = vec3(25.,2.,-32.);
  const vec3 waist = vec3(25.,29.,-32.);
  const vec3 crown = vec3(12.,87.,-32.);
  const vec3 invDust = 1./vec3(24.,12.,23.);
  const vec3 invStem = 1./vec3(16.,41.,16.);
  const vec3 invCap = 1./vec3(54.,45.,52.);
  const vec2 sun = vec2(-.898,-.44);
  const mediump vec2 sunM = vec2(-.898,-.44);

  vec3 lobe(vec3 ray, vec3 center, vec3 invExtent) {
    vec3 p = (domain-center)*invExtent;
    vec3 d = ray*invExtent;
    float inv = 1./dot(d,d);
    float t = -dot(p,d)*inv;
    vec3 nearest = p+t*d;
    return vec3(t,inv,1.-dot(nearest,nearest));
  }

  vec2 interval(vec3 lobe, vec2 bounds) {
    float radius = sqrt(max(0.,lobe.z)*lobe.y);
    return clamp(lobe.x+vec2(-radius,radius),bounds.x,bounds.y);
  }

  void orderByEntry(inout vec2 a, inout vec2 b) {
    if (a.x>b.x) {
      vec2 swap=a;
      a=b;
      b=swap;
    }
  }

${chartClearance}

  vec2 wind(vec2 q, vec2 rotation) {
    return q*rotation.x+vec2(-q.y,q.x)*rotation.y;
  }

  mediump vec2 windM(mediump vec2 q, mediump vec2 rotation) {
    return q*rotation.x+vec2(-q.y,q.x)*rotation.y;
  }

  mediump float ramp(float x) {
    mediump float t = clamp(x,0.,1.);
    return t*t*(3.-2.*t);
  }

  void main() {
    if (reveal<=0.) discard;
    vec3 chartSlope=bank/(1.+bank.y);
    domain=entry-chartSlope*entry.y;
    vec3 chartRay=entry-eye;
    vec3 view=chartRay-chartSlope*chartRay.y;
    float v2 = dot(view,view);
    float invV = inversesqrt(max(1e-20,v2));
    vec3 ray = view*invV;
    vec3 dust = lobe(ray,foot,invDust);
    vec3 stem = lobe(ray,waist,invStem);
    vec3 cap = lobe(ray,crown,invCap);
    float maxPlume = max(stem.z,cap.z);
    if (max(dust.z,maxPlume)<=0.) discard;
    vec2 bounds=vec2(-v2*invV,1e6);
    if (abs(ray.y)>.00001) {
      float invRy = 1./ray.y;
      vec2 slab = vec2(-domain.y,82.-domain.y)*invRy;
      bounds.x = max(bounds.x,min(slab.x,slab.y));
      bounds.y = max(slab.x,slab.y);
    }
    vec2 a=interval(dust,bounds), b=interval(stem,bounds), c=interval(cap,bounds);
    float dustPath=a.y-a.x;
    orderByEntry(a,b);
    orderByEntry(b,c);
    orderByEntry(a,b);
    b.y=max(a.y,b.y);
    c.y=max(b.y,c.y);
    vec2 gap=max(vec2(b.x-a.y,c.x-b.y),0.);
    vec2 cut=vec2(a.y,b.y-gap.x);
    float lengthInStorm=c.y-a.x-gap.x-gap.y;
    if (lengthInStorm<=0.) discard;
    float visibility = chartClearance(normalize(chartRay));
    if (visibility<=0.) discard;
    #ifdef AAC_METAL
    const int steps = 24;
    #else
    const int steps = 16;
    #endif
    ${volumeJitter}
    mediump float backlight = max(0.,dot(ray.xz,sun));
    mediump float closeupM = closeup;
    mediump float soilScale = .247*mix(1.,.095,closeupM);
    mediump vec2 driftM = drift;
    float driftHeight = seconds*(2.635/64.);
    float scrollUv = fract(driftHeight);
    float fineOffset = fract(floor(driftHeight)*3.76);
    vec2 entryFoot = domain.xz-foot.xz;
    float stride = lengthInStorm/float(steps);
    float deepRay = smoothstep(.58,.93,maxPlume);
    float wideStep = smoothstep(2.1,5.0,stride);
    float jitterMix = deepRay*wideStep;
    float shift=mix(mix(.12,.26,wideStep),.64,jitterMix)*(jitter-.5);
    float dustBias=-.6*ray.y*smoothstep(0.,8.,dustPath)*(1.-smoothstep(48.,96.,lengthInStorm));
    float delta=-2.*dustBias*stride/float(steps);
    float stepW=stride*(1.+dustBias)+.5*delta;
    float cursor=a.x;
    vec3 center=vec3(dust.x,stem.x,cap.x);
    vec3 quadratic=1./vec3(dust.y,stem.y,cap.y);
    vec3 erosion=vec3(dust.z,stem.z,cap.z);
    mediump vec3 accum = vec3(0.);
    float alpha = 0.;
    for (int i=0;i<steps;i++) {
      float sw = stepW;
      float t=cursor+sw*(.5+shift);
      cursor+=sw;
      stepW+=delta;
      shift=mix(-shift,fract(shift+.618034)-.5,jitterMix);
      t+=dot(gap,step(cut,vec2(t)));
      vec3 dist=vec3(t)-center;
      vec3 column = erosion-dist*dist*quadratic;
      float py = domain.y+ray.y*t;
      float sand = column.x;
      float plume = max(column.y,column.z);
      mediump float topFade = 1.-ramp((py-48.)*(1./33.));
      mediump float plumeFade = ramp(plume*(1./.28));
      mediump float activePlume = plumeFade*topFade;
      if (activePlume<.0002 && sand<=0.) continue;
      vec2 df = entryFoot+ray.xz*t;
      float h = py*(1./82.);
      float lip = smoothstep(.36,.91,h);
      float footFlare = 1.-smoothstep(0.,.14,h);
      float baseW = 3.8+h*(8.+4.*h);
      float width = 3.75+1.1*footFlare*footFlare+h*(7.3+4.3*h)+21.5*lip*lip;
      width -= 1.38*(1.-smoothstep(.34,.63,h))*smoothstep(.11,.26,h);
      vec4 track = textureLod(profile,vec2(h*(127./128.)+(.5/128.),.5),0.);
      vec2 offset = df+vec2(21.,4.)-track.xy*vec2(28.,8.);
      float r2 = dot(offset,offset);
      float rCap = py<62. ? 1.84 : 1.64;
      float maxR = width*rCap;
      bool hitDust = sand>0. && py<14.;
      if ((r2>maxR*maxR || activePlume<.0002) && !hitDust) continue;
      float invWidth = 1./width;
      float invR = inversesqrt(max(1e-12,r2));
      float radial = r2*invR;
      float r = radial*invWidth;
      mediump float rM = r;
      mediump float bankSize = hitDust ? length(vec2(radial*.048,py*.091)) : 9.;
      if ((rM>rCap || activePlume<.0002) && bankSize>1.68) continue;
      vec2 rotation = track.zw*2.-1.;
      mediump float flare = smoothstep(.35,.84,h);
      float twistA = .051*py*(1.-.38*h)-.415*seconds;
      vec2 extraRot = vec2(cos(twistA),sin(twistA));
      vec2 swirlRot = wind(rotation,extraRot);
      vec2 spun = wind(offset,swirlRot);
      vec2 roll = spun;
      mediump float skirt = 0., driftWeight = 0.;
      if (py<18.) {
        skirt = 1.-ramp((py-2.)*(1./16.));
        driftWeight = skirt*ramp((radial-4.)*(1./9.));
        vec2 baseSpun = wind(offset,rotation);
        roll = mix(mix(spun,baseSpun,float(driftWeight)),wind(df,drift),float(driftWeight));
      }
      float scaleUv = mix((2.65/64.)/(1.+width*.060),(2.15/64.)/(1.+baseW*.081),float(driftWeight));
      vec3 uv = vec3(roll*scaleUv,py*(mix(1.72,1.24,float(driftWeight))/64.)-scrollUv);
      mediump vec2 billowRaw = textureLod(field,uv,0.).rg;
      mediump vec2 billow = billowRaw-.5;
      mediump float rCull = py<62. ? 1.62 : 1.44;
      if (rM-billow.x*.74>rCull && (!hitDust || bankSize-billow.x*1.84>1.56)) continue;
      vec3 fineUv = uv*vec3(2.96,2.96,3.76)+vec3(billow.x*(6./64.),-billow.x*(6./64.),billow.y*(1.44/64.)-fineOffset);
      mediump vec2 curlRaw = textureLod(field,fineUv,0.).rg;
      mediump vec2 curl = curlRaw-.5;
      mediump float turb = billow.x+.53*curl.x+.06*billow.y;
      mediump vec2 u = spun*invR;
      mediump vec2 u2 = vec2(u.x*u.x-u.y*u.y,2.*u.x*u.y);
      mediump float wPhase = billow.x*2.6+curl.x*1.1;
      mediump vec2 warp = normalize(vec2(1.,wPhase));
      mediump vec2 rib2 = windM(u2,warp);
      mediump float rib = rib2.x*(1.-.65*flare);
      mediump float coreEdge = rM-.11*rib-.87*turb;
      mediump float core = 1.-smoothstep(.35,1.03,coreEdge);
      mediump float filMask = smoothstep(2.5,10.,py)*(1.-smoothstep(40.,62.,py));
      mediump vec2 fDir = windM(u,driftM);
      mediump vec2 eRotM = extraRot;
      mediump vec2 f1 = windM(u2,eRotM);
      mediump float rS1 = 1.15+.16*f1.y+.24*billow.x+.08*flare;
      mediump float band1 = (1.-smoothstep(.05,.36,abs(rM-rS1)))*smoothstep(.24,.89,f1.x+.68*billow.x+.81*curl.x);
      mediump vec2 f2 = windM(fDir,vec2(eRotM.x,-eRotM.y));
      mediump float rS2 = 1.37+.19*f2.y+.26*billow.x+.06*flare;
      mediump float band2 = (1.-smoothstep(.06,.38,abs(rM-rS2)))*smoothstep(.24,.88,f2.x+.82*billow.x+.76*curl.x);
      mediump float filaments = (band1*.76+band2*.70)*filMask;
      mediump float wisp = (1.-smoothstep(.80,1.62,rM-turb*1.18))*smoothstep(.0,.36,turb)*(.25+.28*flare);
      mediump float env = activePlume*(3.76/width);
      mediump float vapor = (core*(1.12-.30*flare)+filaments*.52+wisp)*env;
      mediump float soil = 0.;
      if (hitDust) {
        mediump float dustTurb = turb+.12*billow.y+.11*curl.y;
        mediump float bowl = 1.-smoothstep(.32,1.16,bankSize-dustTurb*1.84-.12*f1.x*skirt*(1.-driftWeight));
        mediump float collar = (1.-smoothstep(.55,1.68,rM-turb*.85))*(1.-ramp((py-1.2)*(1./13.)))*.60;
        soil = soilScale*ramp(sand*(1./.28))*(bowl+collar);
      }
      mediump float density = vapor+soil;
      if (density<.0004) continue;
      mediump vec2 rotM = swirlRot;
      mediump vec2 key = windM(sunM,mix(rotM,driftM,driftWeight));
      mediump float shRaw = textureLod(shadeMap,uv+vec3(key*(3.4/64.)+(.5/64.),2.2/64.),0.).r;
      mediump float facing = dot(offset,sun)*min(10.,invR);
      mediump float proj = -facing*rM;
      mediump float perp2 = max(0.,rM*rM-proj*proj);
      mediump float hitCore = sqrt(max(0.,1.06-perp2));
      mediump float coreOcc = proj>0. ? (rM<1.03 ? hitCore+proj : 2.*hitCore) : max(0.,hitCore+proj);
      mediump float shadow = shRaw-.5;
      mediump float billowRelief = billow.x-shadow+.58*curl.x+.12*billow.y;
      mediump float ribSlope = -.38*rib2.y*(1.-.65*flare)-.48*flare;
      mediump float selfShadow = exp2(-2.3372*coreOcc-2.4814*soil);
      mediump float nDotL = clamp(.01+.66*facing+.25*ribSlope+1.72*billowRelief,0.,1.0);
      mediump float dome = .48+.63*smoothstep(-.28,.3,billowRelief);
      mediump float directSun = clamp(nDotL*selfShadow,0.,1.)*dome*(.72+.45*backlight);
      mediump float filTerm = (filaments*.52+wisp*.45)*env;
      mediump float filShare = clamp(filTerm/density,0.,1.);
      mediump float filWrap = smoothstep(-.92,.32,facing+.42*billow.x)*(1.-.56*smoothstep(.08,1.38,coreOcc));
      mediump float filLight = (filWrap*(.72+.60*backlight)+.20)*(.38+.62*clamp(.5+1.55*curl.x+.95*billow.x,0.,1.));
      mediump float entrain = (1.-ramp((py-2.5)*(1./22.)))*clamp(.45+.55*f1.x+turb,0.,1.)*.48;
      mediump float earth = clamp(max(soil/density,max(skirt*.78,entrain)*(1.-.42*filShare)),0.,1.);
      mediump vec3 shadeCore = mix(vec3(.018,.022,.031),vec3(.044,.025,.014),earth);
      mediump vec3 skyFill = mix(vec3(.074,.086,.106),vec3(.125,.075,.040),earth);
      mediump vec3 sunCol = mix(vec3(.76,.47,.29),vec3(.56,.275,.107),earth);
      mediump vec3 filCol = mix(vec3(.41,.465,.535),vec3(1.02,.70,.42),clamp(.46+.54*facing,0.,1.));
      mediump float ao = clamp(.22+.45*rM+.26*ribSlope+.84*billowRelief,.12,1.15);
      ao *= .38+.62*ramp(py*.20);
      mediump vec3 color = shadeCore+skyFill*ao*(.34+.66*max(0.,.45+.55*ribSlope))+sunCol*directSun+filCol*(filShare*filLight*(.78-.42*earth));
      color = max(color,vec3(0.));
      float absorbed = (1.-alpha)*(1.-exp2(-1.442695*float(density)*sw));
      alpha += absorbed;
      mediump float absorbM = absorbed;
      accum += color*absorbM;
      if (alpha>.986) break;
    }
    if (alpha<.002) discard;
    gl_FragColor = vec4(accum/alpha,alpha*visibility*reveal);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function squallVolume(uniforms) {
  const geometry = new THREE.CylinderGeometry(57,26,82,24);
  const points = geometry.attributes.position;
  for (let i = 0; i < points.count; i++) {
    const y = points.getY(i)+41;
    points.setXYZ(i,points.getX(i)+25-13*y/82,y,points.getZ(i)-32);
  }
  const enclosed={value:0},bank={value:new THREE.Vector3()};
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader, transparent: true, depthWrite: false, uniforms:{enclosed,bank,towerHeight:{value:1},...uniforms},
  });
  function sightline(viewer,scale) {
    const lean=bank.value;
    const y=viewer.y/(1+lean.y),x=viewer.x-lean.x*y,z=viewer.z-lean.z*y;
    uniforms.eye.value.copy(viewer);
    const cap=THREE.MathUtils.clamp(y/82,0,1);
    const margin=9*(1+lean.length())/Math.max(.2,scale);
    const side=x-25+13*cap, rear=z+32, radius=26+31*cap+margin;
    const near=y<82+margin && y> -margin && side*side+rear*rear<radius*radius;
    enclosed.value=+near;
    material.side=near ? THREE.BackSide : THREE.FrontSide;
  }
  return { geometry, material, sightline };
}
