import * as THREE from 'three';

const vertexShader = `
  varying vec3 entry;
  void main() {
    entry = position;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(position,1.);
  }
`;

const fragmentShader = `
  uniform float closeup;
  uniform float seconds, reveal, span;
  uniform vec3 eye;
  uniform highp sampler3D field, shadeMap;
  uniform sampler2D profile;
  uniform vec2 drift;
  varying vec3 entry;

  const vec3 foot = vec3(25.,2.,-32.);
  const vec3 waist = vec3(25.,29.,-32.);
  const vec3 crown = vec3(12.,87.,-32.);
  const vec3 dustSize = vec3(24.,12.,23.);
  const vec3 stemSize = vec3(18.,42.,18.);
  const vec3 capSize = vec3(55.,46.,53.);
  const vec2 sun = vec2(-.898,-.44);

  vec3 lobe(vec3 ray, vec3 center, vec3 extent) {
    vec3 p = (entry-center)/extent;
    vec3 d = ray/extent;
    float slope = dot(d,d);
    float inv = 1./slope;
    float t = -dot(p,d)*inv;
    vec3 nearest = p+t*d;
    float depth = 1.-dot(nearest,nearest);
    return vec3(t,slope,depth);
  }

  vec2 interval(vec3 lobe, vec2 bounds) {
    float radius = sqrt(max(0.,lobe.z)/lobe.y);
    return clamp(lobe.x+vec2(-radius,radius),bounds.x,bounds.y);
  }

  void orderByEntry(inout vec2 a, inout vec2 b) {
    if (a.x>b.x) {
      vec2 swap=a;
      a=b;
      b=swap;
    }
  }

  float interior(vec3 lobe,float t) {
    float offset = t-lobe.x;
    return lobe.z-lobe.y*offset*offset;
  }

  float chartClearance(vec3 ray) {
    if (eye.y>30. && ray.y>=0.) return 1.;
    vec2 side = vec2(ray.z,-ray.x);
    float crossing = abs(dot(eye.xz+vec2(3.,2.),side));
    if (crossing>span*abs(ray.z)+4.61*length(side)) return 1.;
    float inv = 1./max(.00001,dot(ray.xz,ray.xz));
    float vertical = abs(ray.y)<.00001?.00001:ray.y;
    float distance2 = 36.;
    for (int i=0; i<5; i++) {
      float x = 10.4*float(i)-span;
      if (x>span+.01) break;
      vec3 delta = eye-vec3(x-3.,0.,-2.);
      float along = -dot(delta.xz,ray.xz)*inv;
      float altitude = delta.y+ray.y*along;
      along += (clamp(altitude,.91,24.36)-altitude)/vertical;
      vec2 gap = delta.xz+ray.xz*along;
      distance2 = min(distance2,dot(gap,gap));
    }
    return smoothstep(18.49,19.83,distance2);
  }

  vec2 wind(vec2 q, vec2 rotation) {
    return q*rotation.x+vec2(-q.y,q.x)*rotation.y;
  }

  vec4 scatter(vec3 p, float backlight, float sand, float plume) {
    float h = p.y/82.;
    vec4 track = textureLod(profile,vec2((h*127.+.5)/128.,.5),0.);
    vec2 offset = p.xz-(vec2(4.,-36.)+track.xy*vec2(28.,8.));
    vec2 rotation = track.zw*2.-1.;
    float lip = smoothstep(.35,.9,h);
    float width = 3.8+8.*h+21.*lip*lip+4.*h*h;
    float radial = length(offset);
    float r = radial/width;
    if (r>2.1 && sand<=0.) return vec4(0.);

    mediump float skirt = 1.-smoothstep(2.,18.,p.y);
    vec2 spun = wind(offset,rotation);
    vec2 roll = spun;
    if (p.y<18.) roll = mix(spun,wind(p.xz-foot.xz,drift),skirt*smoothstep(4.,13.,radial));
    float scale = 2.15/(1.+width*.081);
    vec3 uvw = vec3(roll*scale,p.y*1.24-seconds*2.635);
    mediump vec2 billow = textureLod(field,uvw/64.,0.).rg-.5;
    vec3 fold = vec3(billow.x,-billow.x,billow.y*.24)*6.;
    vec3 fine = uvw*vec3(2.96,2.96,3.76)+fold;
    mediump vec2 curl = textureLod(field,fine/64.,0.).rg-.5;
    mediump float turbulence = billow.x+.53*curl.x+.18*billow.y+.11*curl.y;
    mediump float edge = r-turbulence*1.54;
    mediump float core = 1.-smoothstep(.42,1.15,edge);
    mediump float streamers = (1.-smoothstep(.78,1.63,edge))*smoothstep(-.06,.26,turbulence);
    mediump float satellite = 0.;
    if (p.y<40.) {
      mediump vec2 arm = wind(spun,drift)/width+vec2(billow.x,curl.x)*.68;
      mediump vec2 a = arm-vec2(1.26,.49), b = arm+vec2(.62,1.38);
      mediump float spindle = sqrt(min(dot(a,a),dot(b,b)));
      satellite = (1.-smoothstep(.025,.26,spindle-.26*turbulence))
        * (1.-smoothstep(17.,40.,p.y));
    }
    mediump float cloud = (core+.48*streamers+.87*satellite)*smoothstep(0.,.28,plume)
      * (1.-smoothstep(50.,81.,p.y));
    mediump float vapor = cloud*(2.9/width);
    mediump float soil = 0.;
    if (sand>0.) {
      mediump float bank = length(vec2(radial*.048,p.y*.091));
      mediump float dust = smoothstep(0.,.28,sand)*(1.-smoothstep(.32,1.16,bank-turbulence*1.84));
      soil = .235*dust*mix(1.,.095,closeup);
    }
    mediump float density = vapor+soil;
    if (density<.0001) return vec4(0.);

    mediump float facing = dot(offset,sun)/max(.1,radial);
    vec3 towardLight = vec3(wind(sun,rotation)*2.6,1.23);
    mediump float shadow = textureLod(shadeMap,(fine+towardLight+.5)/64.,0.).r-.5;
    mediump float relief = curl.x-shadow+.36*billow.y;
    mediump float sunlight = clamp(.29+.56*facing+.96*relief-.19*core,0.,1.);
    mediump float transmission = sunlight*sunlight*(.68+.74*backlight)+backlight*.19*(1.-core);
    mediump float earth = max(skirt*.86,soil/density);
    mediump vec3 shade = mix(vec3(.026,.035,.051),vec3(.103,.052,.027),earth);
    mediump vec3 glow = mix(vec3(1.12,.81,.5),vec3(1.67,.79,.245),earth);
    mediump vec3 color = shade*(1.+turbulence*1.24+.5*relief)+glow*transmission;
    color *= .53+.47*smoothstep(.0,4.,p.y);
    return vec4(max(color,vec3(0.)),density);
  }

  void main() {
    vec3 ray = normalize(entry-eye);
    vec3 dust = lobe(ray,foot,dustSize);
    vec3 stem = lobe(ray,waist,stemSize);
    vec3 cap = lobe(ray,crown,capSize);
    if (max(dust.z,max(stem.z,cap.z))<=0. || reveal<=0.) discard;
    vec2 bounds=vec2(-distance(eye,entry),1e6);
    if (abs(ray.y)>.00001) {
      vec2 slab = vec2(-entry.y,82.-entry.y)/ray.y;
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
    float visibility = chartClearance(ray);
    if (lengthInStorm<=0. || visibility<=0.) discard;
    #ifdef AAC_METAL
    const int steps = 24;
    #else
    const int steps = 16;
    #endif
    float jitter=fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))));
    float backlight = max(0.,dot(ray.xz,sun));
    float stride = lengthInStorm/float(steps);
    float shift=mix(.09,.25,smoothstep(2.,6.,stride))*(jitter-.5);
    float dustBias=-.6*ray.y*smoothstep(0.,8.,dustPath)*(1.-smoothstep(48.,96.,lengthInStorm));
    float delta=-2.*dustBias*stride/float(steps);
    float width=stride*(1.+dustBias)+.5*delta;
    float cursor=a.x;
    vec4 volume = vec4(0.);
    for (int i=0;i<steps;i++) {
      float t=cursor+width*(.5+shift);
      cursor+=width;
      shift=-shift;
      t+=dot(gap,step(cut,vec2(t)));
      float sand = interior(dust,t);
      float plume = max(interior(stem,t),interior(cap,t));
      vec4 sampleColor = scatter(entry+ray*t,backlight,sand,plume);
      float absorbed = (1.-volume.a)*(1.-exp(-sampleColor.a*width));
      width+=delta;
      volume += vec4(sampleColor.rgb,1.)*absorbed;
      if (volume.a>.986) break;
    }
    if (volume.a<.002) discard;
    gl_FragColor = vec4(volume.rgb/volume.a,volume.a*visibility*reveal);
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
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader, transparent: true, depthWrite: false, uniforms,
  });
  return { geometry, material };
}
