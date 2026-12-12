import { imprint } from './scenery.js';
import * as THREE from 'three';
import { alpineNoise as noise } from './alpine-ice.js';
import { glacierLight } from './alpine-shadow.js';

const { sin, cos, abs, exp, min, max, hypot, floor } = Math;
const clamp = value => max(0,min(1,value));

export const cabinX = 16, cabinZ = 19.62;

export function clearance(x,z) {
  return max(.71*(abs(x)-35.5),.58*(z-6),.73*(-16-z));
}

const summits = [
  [-89,-29,27,-8,18],[-78,-6,23,14,10],[-74,22,16,8,9],[73,16,18,-14,-7],[82,-35,29,-16,18],
  [-69,-84,35,13,19],[-46,-98,25,-9,14],[-34,-87,19,12,8],[-10,-91,31,-9,18],
  [2,-87,21,5,14],[14,-93,17,-8,17],[39,-92,34,16,15],[62,-82,26,-11,12],
  [-57,-51,18,-16,5],[-38,-58,28,14,14],[-31,-53,20,-3,12],[-21,-60,17,10,13],
  [-45,-54,23,-7,12],[-28,-55,24,9,-7],[-19,-60,19,-6,11],[-6,-94,28,12,8],
  [-16,-89,26,8,8],[-1,-86,24,-9,15],[31,-96,26,-13,9],[47,-86,27,10,3],
  [17,-61,24,-6,16],[28,-58,28,13,-3],[36,-55,21,11,10],[46,-61,20,-5,7],
  [-14,-52,11,-8,6],[4,-54,10,-10,8],[14,-63,18,-6,15],[23,-64,29,12,16],
  [32,-59,23,-7,17],[44,-50,13,7,9],[54,-56,21,13,10],[62,-42,17,-11,13],
].map(([x,z,height,dx,dz])=>{
  const length = hypot(dx,dz);
  return {x,z,height,length,u:dx/length,v:dz/length,lean:.36*sin(x),pitch:.65+.18*cos(z)};
});

function smooth(t) {
  return t*t*(3-2*t);
}

function massif(x,z,peaks) {
  const rise = clamp(max(-z-24,abs(x)-48)/17);
  if (!rise) return 0;
  const u = x+5.4*(noise(.067*x,.07*z)-.5)+1.71*(noise(.21*x,.17*z)-.5);
  const v = z+4.3*(noise(.055*x,.085*z)-.5)+1.46*(noise(.14*x,.23*z)-.5);
  let ridge = 0;
  for (const peak of peaks) {
    const dx = u-peak.x, dz = v-peak.z;
    if (abs(dx)>peak.height+10 || abs(dz)>peak.height+10) continue;
    const run = dx*peak.u+dz*peak.v;
    const cross = dx*peak.v-dz*peak.u;
    const notch = max(0,run-peak.length);
    const spine = max(-1.31*run,peak.pitch*run+.74*notch);
    const horn = max(spine+.54*abs(cross),1.47*abs(cross)+peak.lean*cross+.23*abs(run));
    const spur = spine+1.42*abs(cross-peak.lean*run);
    ridge = max(ridge,peak.height-min(horn,spur));
  }
  const spur = u+.23*v+1.6*noise(u*.11,z*.083);
  const gully = abs(2*noise(spur*.119,v*.071)-1);
  const joint = abs(2*noise(spur*.221+.33*gully,v*.13)-1);
  const tooth = abs(2*noise(u*.35-.22*v,.18*v+.051*u)-1);
  const erosion = 4.58*gully+2.42*joint+1.36*tooth;
  return smooth(rise)*max(0,ridge+2.47-erosion);
}

function apron(x,z) {
  return clamp(max(abs(x)-36,z-6,-16-z)/6);
}

function altitude(x,z,peaks) {
  const ripple = noise(.082*x,.153*z);
  const drift = noise(.102*x+.034*z,.265*z-.096*x+.73*ripple);
  const bank = noise(.046*x+.14*ripple,.091*z-.028*x);
  const hills = .48+1.27*noise(.038*x,.046*z);
  const clearing = smooth(clamp((hypot(x-cabinX,z-cabinZ)-4.7)*.24));
  const radius = hypot(x,z);
  const rolling = min(3.6,max(0,radius-35)*.12)*hills;
  const swell = smooth(clamp((z-26)/17));
  const dune = .5+.5*cos(.53*z-.17*x+4.6*bank+1.32*ripple);
  const cornice = swell*(1.21*dune*dune+.68*bank-.66);
  const rim = smooth(clamp((radius-108)/39));
  const relief = 1.09*bank+.76*ripple+.42*drift**2-.66;
  const base = -.025+smooth(apron(x,z))*(.265+clearing*(rolling+relief+cornice));
  const mountain = massif(x,z,peaks);
  const space = abs(.71*(abs(x)-35.5)-.73*(-16-z));
  const room = max(.01,clearance(x,z)-base-.65-max(0,3.3-space));
  return base+min(room,mountain)-rim*(39+7*bank);
}

function grid(stops) {
  const points = [stops[0][0]];
  for (const [end,count] of stops.slice(1)) {
    const start = points.at(-1);
    for (let i=1;i<=count;i++) points.push(start+(end-start)*i/count);
  }
  return points;
}

export function snowfield(field) {
  const xs = grid([[-160],[-108,2],[-54,12],[-36,9],[36,56],[54,9],[108,12],[160,2]]);
  const zs = grid([[-160],[-108,2],[-72,14],[-40,23],[-16,14],[6,4],[38,30],[62,7],[144,3]]);
  const heights = zs.flatMap(z=>{
    const peaks = summits.filter(peak=>abs(z-peak.z)<=peak.height+13);
    return xs.map(x=>altitude(x,z,peaks));
  });
  for (let pass=0;pass<6;pass++) {
    for (let j=0;j<zs.length && zs[j]<-24;j++) {
      for (let i=1;i<xs.length-1;i++) {
        if (abs(xs[i])>36) continue;
        const k = j*xs.length+i;
        const mean = .5*(heights[k-1]+heights[k+1]);
        const offset = heights[k]-mean;
        if (abs(offset)>1.06) heights[k] = mean+Math.sign(offset)*1.06;
      }
    }
  }
  const depths = new Float64Array(heights.length);
  const width = xs.length;
  function cell(axis,value) {
    let lo = 0, hi = axis.length-1;
    while (hi-lo>1) {
      const mid = (hi+lo)>>1;
      if (axis[mid]<value) lo = mid;
      else hi = mid;
    }
    return lo+(value-axis[lo])/(axis[hi]-axis[lo]);
  }
  function sample(samples,x,z) {
    const i = floor(x), j = floor(z);
    const u = x-i, v = z-j;
    const a = j*width+i;
    return u+v<1 ? samples[a]*(1-u-v)+samples[a+1]*u+samples[a+width]*v
      : samples[a+width+1]*(u+v-1)+samples[a+1]*(1-v)+samples[a+width]*(1-u);
  }
  function ground(x,z,layer=false) {
    return sample(layer ? depths : heights,cell(xs,x),cell(zs,z));
  }
  function offset(dx,dz) {
    const u = xs.map(x=>cell(xs,x+dx));
    const v = zs.map(z=>cell(zs,z+dz));
    return (i,j)=>sample(heights,u[i],v[j]);
  }
  const leeSide = offset(-2.7,.567);
  const sunSide = offset(-2.5,1.06), opposite = offset(2.5,-1.06);
  const rays = [4.5,7,10,14,19,26,35,46].map(d=>({
    ground:offset(-d,.424*d), rise:.45*d, spread:1+.087*d,
  }));
  function skyLight(i,j,y) {
    if (abs(xs[i])>110 || abs(zs[j])>110) return 1;
    const sunward = sunSide(i,j)-y;
    const hollow = sunward+opposite(i,j)-y;
    let horizon = sunward-1.12;
    for (let k=0;k<rays.length;k++) {
      const ray = rays[k];
      horizon = max(horizon,(ray.ground(i,j)-y-ray.rise)/ray.spread);
    }
    return (1-.84*smooth(clamp((horizon+.38)*.94)))*(1-.32*clamp(hollow*.36));
  }
  function slope(k,stride,axis,i) {
    return .5*((heights[k+stride]-heights[k])/(axis[i+1]-axis[i])+
      (heights[k]-heights[k-stride])/(axis[i]-axis[i-1]));
  }
  for (const [j,z] of zs.entries()) {
    for (const [i,x] of xs.entries()) {
      const k = j*width+i, y = heights[k];
      const edge = apron(x,z);
      const drift = noise(.13*x,.26*z-.11*x+.68*noise(.15*x,.15*z));
      const open = clamp((hypot(x-cabinX,z-cabinZ)-3.8)*.4);
      const packed = edge*(.155+.47*smooth(drift))*(.27+.73*open);
      let depth = packed;
      if (abs(x)<108 && abs(z)<108) {
        const dx = slope(k,1,xs,i);
        const dz = slope(k,width,zs,j);
        const lee = leeSide(i,j)-y;
        const shelter = clamp(.38+.54*lee-.83*(dx-.21*dz));
        const retention = 1/(1+1.48*(dx*dx+dz*dz));
        depth = min(.64,packed*(.61+1.17*shelter)*retention);
      }
      depths[k] = depth;
      const shade = skyLight(i,j,y);
      const a = field.vertex(x,y,z,null,1,depth,shade);
      if (!i || !j) continue;
      const b = a-xs.length;
      const catches = edge===1 && abs(x)<90 && abs(z)<85 && (z>13 || z < -24 || abs(x)>46);
      field.triangle(b-1,a-1,b,catches);
      field.triangle(b,a-1,a,catches);
    }
  }
  return ground;
}

export function shadows(trees) {
  const width = 512, height = 384;
  const {pixels,ready}=imprint('valley-shade',width*4,height);
  function cast(x,z,h,lodge=false) {
    const radius = lodge ? 4.6 : .29*h+.6;
    const left = max(1,floor((x-radius+80)*3.2));
    const right = min(width-2,floor((x+radius+2.45*h+80)*3.2));
    const back = max(1,floor((z-radius-1.14*h+72)*3.2));
    const front = min(height-2,floor((z+radius+72)*3.2));
    const spread = lodge ? 1.47 : 1.74/(.56+.137*h);
    const radiusSquared = (h*.056+Math.log(255)/spread)**2;
    const extent = lodge ? 3.6 : .43+.253*h;
    const start = lodge ? -.31 : -.05, end = lodge ? 1.15 : 1.04;
    for (let j=back;j<=front;j++) {
      const dz = (j+.5)/3.2-72-z;
      for (let i=left;i<=right;i++) {
        const dx = (i+.5)/3.2-80-x;
        const offset = 4*(j*width+i);
        const squared = dx*dx+dz*dz;
        if (lodge || squared<radiusSquared) {
          const distance = lodge ? max(abs(dx)-2.4,abs(dz)-2.2) : Math.sqrt(squared)-h*.056;
          pixels[offset] = max(pixels[offset],255*exp(-max(0,distance)*spread));
        }
        const along = .92*dx-.39*dz, across = .39*dx+.92*dz;
        if (abs(across)>extent+.029*abs(along)) continue;
        const length = along/h;
        for (let channel=1;channel<=2;channel++) {
          const t = length/(channel===1 ? 2.57 : 2.26);
          if (t<=start || t>=end) continue;
          const lateral = abs(across+(channel===1 ? -.029 : .029)*along);
          const span = .07+.24*h*(1-t);
          if (!lodge && lateral>span+.334) continue;
          const reach = lodge ? min(3.25,4.7-3.4*t) : span*(.81+.12*cos(42*t+x)+.07*cos(83*t+z));
          const shade = clamp(.55+(reach-lateral)*1.65)*clamp((end-t)/.14)*clamp((t-start)*9);
          pixels[offset+channel] = max(pixels[offset+channel],255*shade);
        }
      }
    }
  }
  if (!ready) {
    for (const tree of trees) cast(tree.x,tree.z,tree.h);
    cast(cabinX,cabinZ,4.6,true);
  }
  const map = new THREE.DataTexture(pixels,width,height);
  map.magFilter = map.minFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  return map;
}

export function valleyUniforms(kit) {
  return {
    ...glacierLight(kit),
    granite:{value:kit.textures?.acquire?.('strata') ?? null},
    graniteRelief:{value:kit.textures?.acquire?.('strata-relief') ?? null},
  };
}

export const valleyFinish = `
  uniform sampler2D shadowField, iceShadow, granite, graniteRelief;
  uniform float iceRise;
  vec2 glacierShade(vec3 q) {
    vec2 uv = (vec2(q.x,q.z+.424*q.x)+vec2(38.,34.))/vec2(104.,58.);
    vec4 sampleIce = texture2D(iceShadow,uv);
    float stretch = sampleIce.a*.009;
    vec4 left = texture2D(iceShadow,uv+vec2(-.004,.006+stretch));
    vec4 right = texture2D(iceShadow,uv+vec2(.004,-.006-stretch));
    float cover = smoothstep(.59*sampleIce.b,.59*sampleIce.b+.38,iceRise);
    vec3 levels = vec3(left.g,sampleIce.g,right.g)*32.-q.y;
    vec3 blocked = smoothstep(vec3(.0),vec3(1.04+stretch*77.),levels);
    float contact = .29*(left.r+right.r)+.42*sampleIce.r;
    float shadow = dot(blocked,vec3(.24,.52,.24));
    float fade = 1.-smoothstep(.45,.5,max(abs(uv.x-.5),abs(uv.y-.5)));
    return vec2(contact,shadow)*cover*fade;
  }
  float bootTrail(vec2 p) {
    float walk = p.y-4.8;
    float stepNumber = floor(walk*1.43);
    float foot = 2.*mod(stepNumber,2.)-1.;
    float offset = -.91*walk+1.43*sin(.48*walk);
    vec2 sole = vec2(p.x-offset-.185*foot,fract(1.43*walk)-.5);
    float tread = length(sole*vec2(6.2,3.1));
    return smoothstep(-.04,.21,walk)*(1.-smoothstep(11.,17.,walk))*
      (smoothstep(.62,1.32,tread)-1.+.24*exp(-8.*abs(tread-1.38)));
  }
  vec3 valley(vec3 normalUp, vec3 sun, float sunrise, float crystal) {
    float farSlope = smoothstep(3.8,10.,p.y);
    vec3 face = normalize(cross(dFdx(p),dFdy(p)));
    if (face.y<0.) face = -face;
    vec2 grainUV = vec2(p.x+.36*p.z+.15*p.y,p.z-.71*p.y);
    float basin = noiseAt(grainUV*.23);
    float flute = noiseAt(grainUV*vec2(1.16,.52)+1.21*basin);
    float wind = noiseAt(grainUV*vec2(.86,3.21)+flute);
    float flakes = .42*flute+.38*wind+.2*crystal;
    float pack = accumulation*buildup;
    float sastrugi = sin(4.9*grainUV.y-2.77*grainUV.x+5.*basin+1.83*flute);
    float comb = sastrugi*(.32+.68*wind)*(1.-farSlope);
    vec3 drift = vec3(.053*comb,0.,-.105*comb);
    vec3 up = normalize(mix(normalUp,face,.19*farSlope+.27*pack)
      +vec3(flute-.5,0.,wind-.5)*.118+drift*(.38+.62*pack));
    vec2 shadowUV = (p.xz+vec2(80.,72.))/vec2(160.,120.);
    vec3 occlusion = texture2D(shadowField,shadowUV).rgb;
    occlusion *= 1.-smoothstep(.48,.5,max(abs(shadowUV.x-.5),abs(shadowUV.y-.5)));
    vec2 ice = glacierShade(p);
    float contact = max(occlusion.x,.81*ice.x);
    float canopy = mix(occlusion.y,occlusion.z,sunrise);
    float shadeLevel = shade*(1.-.94*max(canopy,ice.y));
    float light = dot(up,sun)+.095*(flakes-.5);
    float warm = smoothstep(.12,1.02,light+.16*(basin-.5))*shadeLevel;
    float bank = smoothstep(.14,.76,accumulation+.14*(wind-.5));
    float bounce = bank*(.29+.71*buildup)*(.62+.38*flakes);
    float height = smoothstep(4.,25.,p.y);
    vec3 sky = mix(vec3(.152,.279,.508),vec3(.109,.174,.34),height);
    vec3 powder = sky*(.59+.41*up.y)*(.61+.39*shadeLevel);
    powder += mix(vec3(.78,.525,.36),vec3(1.09,.583,.308),height)*warm;
    powder += vec3(.055,.077,.103)*bounce*(1.-.65*warm);
    powder *= .8+.27*flakes+.11*basin+.047*comb;
    powder /= 1.+.54*max(0.,powder.r-.67);
    powder += vec3(1.21,1.18,1.15)*smoothstep(.995,1.,crystal)*warm*(1.-.85*farSlope);
    vec2 margin = abs(p.xz+vec2(0.,5.))-vec2(29.,5.);
    float cut = length(max(margin,vec2(0.)))-6.8;
    float toe = 1.-smoothstep(-1.3,4.5,cut+5.*(basin-.5)+2.*(flute-.5));
    float hollow = smoothstep(.21,.84,basin+.38*(flute-.5)+.24*(wind-.5));
    vec3 glaze = mix(vec3(.046,.105,.176),vec3(.173,.289,.471),hollow);
    glaze += vec3(.08,.21,.29)*(warm+.56*smoothstep(.58,.92,flakes));
    powder = mix(powder,glaze,toe*(.39+.52*hollow));
    vec3 bed = p*.047;
    bed.y += .19*bed.x+.27*bed.z;
    vec3 weight = up*up;
    weight *= weight;
    weight /= max(.0001,weight.x+weight.y+weight.z);
    vec2 shift = .014*vec2(basin,flute);
    vec2 east = bed.zy+shift;
    vec2 north = bed.xy+shift;
    vec2 top = bed.xz+shift;
    vec3 rock = weight.x*texture2D(granite,east).rgb+weight.z*texture2D(granite,north).rgb
      +weight.y*texture2D(granite,top).rgb;
    vec3 eastNormal = texture2D(graniteRelief,east).xyz*2.-1.;
    vec3 northNormal = texture2D(graniteRelief,north).xyz*2.-1.;
    vec3 split = weight.x*vec3(0.,eastNormal.yx)*step(-.5,eastNormal.z)
      +weight.z*vec3(northNormal.xy,0.)*step(-.5,northNormal.z);
    float value = dot(rock,vec3(.23,.71,.06));
    float luminance = clamp(.78+3.72*(value-.58),.18,1.63);
    vec3 cliff = normalize(mix(up,face,.19)+1.14*split);
    float lit = max(dot(cliff,sun),0.)*shadeLevel;
    vec3 shale = vec3(.043,.062,.112)+vec3(.51,.286,.155)*lit;
    shale *= luminance*mix(vec3(.87,.94,1.),vec3(1.09,.925,.79),basin);
    float shelf = mix(up.y,cliff.y,.59)+.69*(value-.61)+.29*(basin-.5)+.16*(wind-.5);
    shelf += pack*.165+.06*bank-.053-.09*max(0.,-up.x);
    float bedrock = farSlope*(1.-smoothstep(.52,.69,shelf+.039*height));
    vec3 color = mix(powder,shale,bedrock);
    color *= 1.-farSlope*.18*(1.-shade);
    float radius = length(p.xz);
    float range = smoothstep(54.,112.,radius);
    float fog = smoothstep(34.,72.,radius)*(1.-smoothstep(3.,21.,p.y+4.*basin));
    float backlight = smoothstep(-.58,.84,-p.x/max(radius,1.));
    vec3 iceFog = mix(vec3(.298,.403,.622),vec3(.581,.473,.548),backlight);
    vec3 mist = mix(iceFog,vec3(.61,.513,.556),smoothstep(91.,129.,radius));
    color = mix(color,mist,.36*fog+.41*range+.19*smoothstep(103.,131.,radius));
    vec2 cabin = p.xz-vec2(${cabinX},${cabinZ});
    if (cabin.x>-19. && cabin.x<7. && cabin.y>-3. && cabin.y<22.) {
      vec2 delta = cabin-vec2(0.,3.8);
      float pool = exp(-.23*dot(delta,delta))*smoothstep(-1.,.27,delta.y);
      float windows = exp(-.21*abs(delta.y)-.29*abs(abs(delta.x)-2.6));
      windows *= (1.-smoothstep(4.,7.,abs(cabin.x)))*smoothstep(-3.,-.8,cabin.y)
        *(1.-smoothstep(10.,16.,cabin.y));
      color += vec3(1.08,.378,.084)*pool+vec3(.372,.121,.023)*windows;
      float trail = bootTrail(cabin);
      color *= 1.+trail*(.67-.39*buildup);
    }
    return color*(1.-.63*contact);
  }
`;
