import * as THREE from 'three';
import { funnelPath, funnelProfileBounds, funnelTop, glslFloat } from './squall-field.js';
import { farmBench, farmBenchSolid } from './farm-relief.js';
import { farmOccluderBoxes } from './farm-buildings.js';

const cone = {
  baseX: funnelPath.x0 + 1,
  baseZ: funnelPath.z0,
  shiftX: funnelPath.tiltX - 3,
  height: funnelPath.height,
  rBot: 26,
  rTop: 57,
  dustTop: 14,
};

const vec3Glsl = (x, y, z) => `vec3(${glslFloat(x)},${glslFloat(y)},${glslFloat(z)})`;

const corners = ({ minX, minY, minZ, maxX, maxY, maxZ }) => `${vec3Glsl(minX, minY, minZ)},${vec3Glsl(maxX, maxY, maxZ)}`;

const bench = farmBenchSolid();
const slopes = faces => ['rise', 'east', 'south'].map((name, k) => `${name} = vec${faces.length}(${faces.map(face => glslFloat(face[k])).join(',')})`).join(', ');

const occluderGlsl = farmOccluderBoxes()
  .map(box => ({ ...box, minY: farmBench + box.minY, maxY: farmBench + box.maxY }))
  .map(box => `tOcc=min(tOcc,meets(boxSpan(eye,invW,${corners(box)})));`)
  .join('\n    ');

const vertexShader = `
  varying vec3 entry;
  uniform vec3 eye;
  uniform float enclosed;
  uniform vec3 bank;
  void main() {
    entry = position+bank*position.y;
    if (enclosed>.5) {
      entry+=eye-${vec3Glsl(cone.baseX + cone.shiftX * .5, cone.height * .5, cone.baseZ)}-bank*${glslFloat(cone.height * .5)};
      gl_Position = projectionMatrix*modelViewMatrix*vec4(entry,1.);
      gl_Position.z=0.;
      return;
    }
    vec3 axisDir = vec3(${glslFloat(cone.shiftX)}/${glslFloat(cone.height)},1.,0.)+bank;
    vec3 toEye = eye-${vec3Glsl(cone.baseX, 0, cone.baseZ)};
    vec3 planeN = toEye-axisDir*(dot(toEye,axisDir)/dot(axisDir,axisDir));
    vec3 ray = entry-eye;
    float rn = dot(ray,planeN);
    if (rn<-.001 && position.y>.5) {
      float s = max(1.,min(-dot(planeN,planeN)/rn,3.));
      if (ray.y<-.001) s = max(1.,min(s,(.25-eye.y)/ray.y));
      float axisY = eye.y+ray.y*s;
      float w = max(smoothstep(${glslFloat(cone.dustTop)},20.,position.y),smoothstep(3.5,8.5,axisY));
      entry = eye+ray*(1.+(s-1.)*w);
    }
    gl_Position = projectionMatrix*modelViewMatrix*vec4(entry,1.);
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

const whole = {
  within:`vec3 invW = 1./(chartRay+(1.-step(vec3(1e-6),abs(chartRay)))*vec3(1e-6));
    float tOcc = benchMeets(eye,chartRay,invW);
    ${occluderGlsl}
    if (tOcc>0. && tOcc<1e8) bounds.y = min(bounds.y,(tOcc-1.)*(v2*invV));`,
  sampled:`float visibility = chartClearance(normalize(chartRay));
    if (visibility<=0.) discard;
    #ifdef AAC_METAL
    const int steps = 20;
    #else
    const int steps = 16;
    #endif`,
};
const piercing = {
  within:'',
  sampled:`const float visibility = 1.;
    const int steps = 16;`,
};

const entersAt = `
  float entersAt(vec3 from, vec3 way) {
    const vec2 lean = vec2(${glslFloat(cone.shiftX / cone.height)},0.);
    vec2 q = from.xz-vec2(${glslFloat(cone.baseX)},${glslFloat(cone.baseZ)})-lean*from.y, u = way.xz-lean*way.y;
    float r = ${glslFloat(cone.rBot)}+${glslFloat((cone.rTop - cone.rBot) / cone.height)}*from.y, w = ${glslFloat((cone.rTop - cone.rBot) / cone.height)}*way.y;
    float a = dot(u,u)-w*w, b = dot(q,u)-r*w, c = dot(q,q)-r*r;
    float side = c>0. ? c/max(1e-4,sqrt(max(0.,b*b-a*c))-b) : 0.;
    return max(side,(from.y-${glslFloat(cone.height)})/max(1e-4,-way.y));
  }`;

export const evenSteps = `vec2 cell = mod(floor(gl_FragCoord.xy),2.);
    float shift = .25*cell.x+.5*cell.y-.375;`;

const stormFragment = ({within,sampled}) => `
  uniform float closeup;
  uniform vec3 bank;
  vec3 domain;
  uniform float seconds, reveal, span, dustLift;
  uniform vec3 eye;
  uniform highp sampler3D field, shadeMap;
  uniform sampler2D profile;
  uniform vec2 drift;
  varying vec3 entry;

  const vec3 foot = ${vec3Glsl(cone.baseX, 2, cone.baseZ)};
  const vec3 waist = ${vec3Glsl(cone.baseX - .6, 42.5, cone.baseZ)};
  const vec3 crown = ${vec3Glsl(cone.baseX + cone.shiftX - 3.6, cone.height + 6.4, cone.baseZ)};
  const vec3 invDust = 1./vec3(24.,${glslFloat(cone.dustTop - 2)},23.);
  const vec3 invStem = 1./vec3(15.5,55.8,16.2);
  const vec3 invCap = 1./vec3(52.9,51.5,51.2);
  const vec2 frameMirror = vec2(-1.,1.);
  const vec2 worldSun = vec2(-.898,-.44);
  const vec2 sun = worldSun*frameMirror;
  const mediump vec2 sunM = worldSun*frameMirror;

  vec2 boxSpan(vec3 ro, vec3 invD, vec3 bMin, vec3 bMax) {
    vec3 t0 = (bMin-ro)*invD, t1 = (bMax-ro)*invD;
    vec3 lo = min(t0,t1), hi = max(t0,t1);
    return vec2(max(max(lo.x,lo.y),lo.z),min(min(hi.x,hi.y),hi.z));
  }

  float meets(vec2 span) {
    return span.y>=max(0.,span.x) ? span.x : 1e9;
  }

  vec2 backSpan(vec3 ro, vec3 rd, vec2 span) {
    const vec2 ${slopes(bench.back)};
    vec2 sink = rd.y-east*rd.x-south*rd.z;
    sink += (1.-step(1e-6,abs(sink)))*1e-6;
    vec2 at = (rise+east*ro.x+south*ro.z-ro.y)/sink, leaves = step(0.,sink);
    vec2 enter = at-1e9*leaves, leave = at+1e9*(1.-leaves);
    return vec2(max(span.x,max(enter.x,enter.y)),min(span.y,min(leave.x,leave.y)));
  }

  float benchMeets(vec3 ro, vec3 rd, vec3 invD) {
    const vec3 ${slopes(bench.side)};
    vec2 span = backSpan(ro,rd,boxSpan(ro,invD,${corners(bench)}));
    vec3 sink = rd.y-east*rd.x-south*rd.z;
    sink += (1.-step(1e-6,abs(sink)))*1e-6;
    vec3 at = (rise+east*ro.x+south*ro.z-ro.y)/sink, leaves = step(0.,sink);
    vec3 enter = max(at-1e9*leaves,span.x), leave = min(at+1e9*(1.-leaves),span.y);
    return min(meets(vec2(enter.x,leave.x)),meets(vec2(max(enter.y,enter.z),min(leave.y,leave.z))));
  }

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
    if (max(dust.z,max(stem.z,cap.z))<=0.) discard;
    float thinsFrom = mix(${glslFloat(funnelTop.wide)},${glslFloat(funnelTop.close)},closeup);
    vec2 bounds=vec2(-v2*invV,1e6);
    if (abs(ray.y)>.00001) {
      float invRy = 1./ray.y;
      vec2 slab = vec2(-domain.y,thinsFrom+${glslFloat(funnelTop.fades)}-domain.y)*invRy;
      bounds.x = max(bounds.x,min(slab.x,slab.y));
      bounds.y = max(slab.x,slab.y);
    }
    ${within}
    vec2 a=interval(dust,bounds), b=interval(stem,bounds), c=interval(cap,bounds);
    float behind=max(b.y,c.y);
    vec2 dustBehind=max(a,vec2(behind));
    a=min(a,vec2(behind));
    orderByEntry(a,b);
    orderByEntry(b,c);
    orderByEntry(a,b);
    b.y=max(a.y,b.y);
    c.y=max(b.y,c.y);
    vec2 gap=max(vec2(b.x-a.y,c.x-b.y),0.);
    vec2 cut=vec2(a.y,b.y-gap.x);
    float funnelEnd=c.y-gap.x-gap.y;
    mediump float soilScale = .247*dustLift*mix(1.,.095,closeup);
    float dustPace=max(1.,inversesqrt(4.*soilScale));
    float lengthInStorm=funnelEnd-a.x+(dustBehind.y-dustBehind.x)/dustPace;
    if (lengthInStorm<=0.) discard;
    ${sampled}
    ${evenSteps}
    mediump float backlight = max(0.,dot(ray.xz*frameMirror,sun));
    mediump vec2 driftM = drift;
    float driftHeight = seconds*(2.635/64.);
    float scrollUv = fract(driftHeight);
    float fineOffset = fract(floor(driftHeight)*3.76);
    vec2 entryFoot = domain.xz-foot.xz;
    float stride = lengthInStorm/float(steps);
    float across = length(ray.xz);
    float spinA = -.62*seconds;
    vec2 spin = vec2(cos(spinA),sin(spinA));
    float groundBias=-.6*ray.y;
    float delta=-2.*groundBias*stride/float(steps);
    float stepW=stride*(1.+groundBias)+.5*delta;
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
      float pastFunnel=t-funnelEnd;
      t+=dot(gap,step(cut,vec2(t)));
      if (pastFunnel>0.) {
        t=dustBehind.x+pastFunnel*dustPace;
        sw*=dustPace;
      }
      vec3 dist=vec3(t)-center;
      vec3 column = erosion-dist*dist*quadratic;
      float py = domain.y+ray.y*t;
      float sand = column.x;
      float plume = max(column.y,column.z);
      mediump float topFade = 1.-ramp((py-thinsFrom)*(1./${glslFloat(funnelTop.fades)}));
      mediump float plumeFade = ramp(plume*(1./.14));
      mediump float activePlume = plumeFade*topFade;
      if (activePlume<.0002 && sand<=0.) continue;
      vec2 worldDf = entryFoot+ray.xz*t;
      vec2 df = worldDf*frameMirror;
      float h = py*(1./${glslFloat(cone.height)});
      float growth = h*(7.3+4.3*h);
      float width;
      if (h<.30) {
        float footFlare = 1.-smoothstep(0.,.14,h);
        width = 3.75+1.1*footFlare*footFlare+growth-1.38*smoothstep(.11,.26,h);
      } else {
        float lip = smoothstep(.36,.91,h);
        width = 3.75+growth+21.5*lip*lip-1.38*(1.-smoothstep(.34,.63,h));
      }
      vec4 track = textureLod(profile,vec2(h*(127./128.)+(.5/128.),.5),0.);
      vec2 offset = (worldDf+vec2(${glslFloat(cone.baseX - funnelProfileBounds.xMin)},${glslFloat(cone.baseZ - funnelProfileBounds.zMin)})-track.xy*vec2(${glslFloat(funnelProfileBounds.xSpan)},${glslFloat(funnelProfileBounds.zSpan)}))*frameMirror;
      float r2 = dot(offset,offset);
      float rCap = py<62. ? 1.84 : 1.64;
      float maxR = width*rCap;
      bool hitDust = sand>0. && py<${glslFloat(cone.dustTop)};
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
      float twistA = .0204*py*(1.-.38*h)-.415*seconds;
      vec2 extraRot = vec2(cos(twistA),sin(twistA));
      vec2 swirlRot = wind(rotation,extraRot);
      vec2 spun = wind(offset,swirlRot);
      vec2 roll = spun;
      float scaleUv = (2.65/64.)/(1.+width*.060);
      mediump float skirt = 0., driftWeight = 0.;
      if (py<18.) {
        skirt = 1.-ramp((py-2.)*(1./16.));
        driftWeight = skirt*ramp((radial-4.)*(1./9.));
        vec2 baseSpun = wind(offset,rotation);
        roll = mix(mix(spun,baseSpun,float(driftWeight)),wind(df,drift),float(driftWeight));
        float baseW = 3.8+h*(8.+4.*h);
        scaleUv = mix(scaleUv,(2.15/64.)/(1.+baseW*.081),float(driftWeight));
      }
      vec3 uv = vec3(roll*scaleUv,py*(mix(1.72,1.24,float(driftWeight))/64.)-scrollUv);
      mediump vec2 billowRaw = textureLod(field,uv,0.).rg;
      mediump vec2 billow = billowRaw-.5;
      mediump float rCull = py<62. ? 1.62 : 1.44;
      mediump float inside = rCull-rM+.74*min(billow.x,.27);
      if (inside<0. && (!hitDust || bankSize-billow.x*1.84>1.56)) continue;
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
      mediump vec2 lobeU = windM(offset*invR,wind(extraRot,spin));
      mediump vec2 lobe2 = vec2(lobeU.x*lobeU.x-lobeU.y*lobeU.y,2.*lobeU.x*lobeU.y);
      mediump vec2 lobe3 = vec2(lobe2.x*lobeU.x-lobe2.y*lobeU.y,lobe2.x*lobeU.y+lobe2.y*lobeU.x);
      mediump vec2 flute = windM(lobe3,warp);
      mediump float keep = 1.-.65*flare;
      mediump float reach = sw*across*invWidth;
      mediump float angularStep = reach/max(.6,rM);
      mediump float fluteDepth = .20/(1.+2.7*angularStep*angularStep);
      mediump float relief = (.14*lobeU.y+fluteDepth*flute.x)*keep;
      mediump float reliefSlope = (.14*lobeU.x-3.*fluteDepth*flute.y)*keep;
      mediump float soft = max(0.,reach-.68)*.5;
      mediump float coreEdge = rM-.11*rib-relief-.87*turb;
      mediump float core = 1.-smoothstep(.35-soft,1.03+soft,coreEdge);
      mediump float filMask = smoothstep(2.5,10.,py)*(1.-smoothstep(40.,62.,py));
      mediump vec2 eRotM = extraRot;
      mediump vec2 f1 = windM(u2,eRotM);
      mediump float filaments = 0.;
      if (filMask!=0.) {
        mediump float rS1 = 1.15+.16*f1.y+.24*billow.x+.08*flare;
        mediump float edge1 = max(.36,.05+.5*reach), edge2 = max(.38,.06+.5*reach);
        mediump float band1 = (1.-smoothstep(.05,edge1,abs(rM-rS1)))*(.41/(.05+edge1))*smoothstep(.24,.89,f1.x+.68*billow.x+.81*curl.x);
        mediump vec2 fDir = windM(u,driftM);
        mediump vec2 f2 = windM(fDir,vec2(eRotM.x,-eRotM.y));
        mediump float rS2 = 1.37+.19*f2.y+.26*billow.x+.06*flare;
        mediump float band2 = (1.-smoothstep(.06,edge2,abs(rM-rS2)))*(.44/(.06+edge2))*smoothstep(.24,.88,f2.x+.82*billow.x+.76*curl.x);
        mediump vec2 strands = windM(vec2(lobe3.x*lobe3.x-lobe3.y*lobe3.y,2.*lobe3.x*lobe3.y),warp);
        filaments = (band1*.76+band2*.70)*filMask*(1.+.8*strands.x/(1.+10.8*angularStep*angularStep));
      }
      mediump float wisp = (1.-smoothstep(.80,1.62,rM-turb*1.18))*smoothstep(.0,.36,turb)*(.25+.28*flare);
      mediump float env = activePlume*(3.76/width)*ramp(inside*4.);
      mediump float vapor = (core*(1.12-.30*flare)+filaments*.52+wisp)*env;
      mediump float soil = 0.;
      if (hitDust) {
        mediump float dustTurb = turb+.12*billow.y+.11*curl.y;
        mediump float bowl = 1.-smoothstep(.30,1.18,bankSize-dustTurb*1.84-.14*f1.x*skirt*(1.-driftWeight));
        mediump float collar = (1.-smoothstep(.52,1.72,rM-turb*.88))*(1.-ramp((py-1.6)*(1./14.)))*.74;
        mediump float suction = (1.-smoothstep(.08,.56,abs(rM-(1.24+.22*billow.x))))*smoothstep(.16,.84,lobe3.x*.64+curl.x*.85+billow.x*.48)*(1.-ramp((py-1.5)*(1./13.)))*.68;
        soil = soilScale*ramp(sand*(1./.28))*(bowl+collar+suction);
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
      mediump float tangentSun = (offset.x*sun.y-offset.y*sun.x)*min(10.,invR);
      mediump float tilt = reliefSlope/max(.45,rM);
      mediump float lit = (facing-tilt*tangentSun)*inversesqrt(1.+tilt*tilt);
      mediump float nDotL = clamp(.01+.66*lit+.25*ribSlope+1.72*billowRelief,0.,1.0);
      mediump float dome = .48+.63*smoothstep(-.28,.3,billowRelief);
      mediump float directSun = clamp(nDotL*selfShadow,0.,1.)*dome*(.72+.45*backlight);
      mediump float filTerm = (filaments*.52+wisp*.45)*env;
      mediump float filShare = clamp(filTerm/density,0.,1.);
      mediump float filWrap = smoothstep(-.92,.32,facing+.42*billow.x)*(1.-.56*smoothstep(.08,1.38,coreOcc));
      mediump float filLight = (filWrap*(.72+.60*backlight)+.20)*(.38+.62*clamp(.5+1.55*curl.x+.95*billow.x,0.,1.));
      mediump float entrain = (1.-ramp((py-2.5)*(1./22.)))*clamp(.45+.55*f1.x+turb,0.,1.)*.54;
      mediump float earth = clamp(max(soil/density,max(skirt*.84,entrain)*(1.-.46*filShare)),0.,1.);
      mediump vec3 shadeCore = mix(vec3(.018,.022,.031),vec3(.036,.020,.011),earth);
      mediump vec3 skyFill = mix(vec3(.074,.086,.106),vec3(.112,.065,.033),earth);
      mediump vec3 sunCol = mix(vec3(.76,.47,.29),vec3(.52,.25,.095),earth);
      mediump vec3 filCol = mix(vec3(.41,.465,.535),vec3(1.02,.70,.42),clamp(.46+.54*facing,0.,1.));
      mediump float ao = clamp(.22+.45*rM+.26*ribSlope+.84*billowRelief+.9*relief,.12,1.15);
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

export const addsCover = {blending:THREE.CustomBlending, blendSrcAlpha:THREE.OneFactor, blendDstAlpha:THREE.OneFactor};

export function squallVolume(uniforms) {
  const rings = [0, 11, 21, cone.height];
  const geometry = new THREE.CylinderGeometry(cone.rTop,cone.rBot,cone.height,12,rings.length-1);
  const points = geometry.attributes.position;
  for (let i = 0; i < points.count; i++) {
    let y = points.getY(i)+cone.height*.5;
    let x = points.getX(i), z = points.getZ(i);
    const targetY = rings[Math.round(y/cone.height*(rings.length-1))];
    if (targetY !== y && Math.hypot(x,z) > .01) {
      const k = (cone.rBot+(cone.rTop-cone.rBot)*targetY/cone.height)/(cone.rBot+(cone.rTop-cone.rBot)*y/cone.height);
      x *= k; z *= k;
    }
    y = targetY;
    points.setXYZ(i,x+cone.baseX+cone.shiftX*y/cone.height,y,z+cone.baseZ);
  }
  const enclosed={value:0},bank={value:new THREE.Vector3()};
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader: stormFragment(whole), transparent: true, depthWrite: false, ...addsCover, uniforms:{enclosed,bank,dustLift:{value:1},towerHeight:{value:1},...uniforms},
  });
  function sightline(viewer,scale) {
    const lean=bank.value;
    const y=viewer.y/(1+lean.y),x=viewer.x-lean.x*y,z=viewer.z-lean.z*y;
    uniforms.eye.value.copy(viewer);
    const cap=THREE.MathUtils.clamp(y/cone.height,0,1);
    const margin=9*(1+lean.length())/Math.max(.2,scale);
    const side=x-cone.baseX-cone.shiftX*cap, rear=z-cone.baseZ, radius=cone.rBot+(cone.rTop-cone.rBot)*cap+margin;
    const near=y<cone.height+margin && y> -margin && side*side+rear*rear<radius*radius;
    enclosed.value=+near;
    material.side=near ? THREE.BackSide : THREE.FrontSide;
  }
  return { geometry, material, sightline, foot:new THREE.Vector2(cone.baseX,cone.baseZ), pierces:stormFragment(piercing), entersAt };
}
