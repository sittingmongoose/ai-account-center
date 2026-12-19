import { artwork } from './artwork.js';
import { cabinX, cabinZ, clearance } from './snow-clearing.js';
import { imprint } from './scenery.js';
import * as THREE from 'three';
import { alpineNoise as noise } from './alpine-ice.js';
import { glacierLight } from './alpine-shadow.js';

const { sin, cos, abs, exp, min, max, hypot, floor } = Math;
const clamp = value => max(0,min(1,value));

export { cabinX, cabinZ, clearance };

function summits() {
  return artwork.alps.summits.map(([x,z,height,dx,dz])=>{
    const length = hypot(dx,dz);
    return {x,z,height,length,u:dx/length,v:dz/length,lean:.36*sin(x),pitch:.65+.18*cos(z)};
  });
}

function smooth(t) {
  return t*t*(3-2*t);
}

function massif(x,z,peaks) {
  const rise = clamp(max(-z-24,z-44,abs(x)-48)/17);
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
  return clamp(max(abs(x)-42,z-10,-16-z)/6);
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
  const peaksByRange=summits();
  const xs = grid([[-160],[-108,1],[-54,12],[-42,6],[-36,3],[36,50],[42,3],[54,6],[108,12],[160,1]]);
  const zs = grid([[-160],[-108,2],[-72,14],[-40,23],[-16,14],[6,1],[10,1],[38,28],[62,8],[108,12],[144,1]]);
  const heights = zs.flatMap(z=>{
    const peaks = peaksByRange.filter(peak=>abs(z-peak.z)<=peak.height+13);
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
      const radius=hypot(x,z);
      const excess=max(0,radius-105);
      const inset=excess ? (105+9*excess/(9+excess))/radius : 1;
      const a = field.vertex(x*inset,y,z*inset,null,1,depth,shade);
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
    iceScale:kit.phase?.iceScale ?? {value:new THREE.Vector2(1,0)},
    granite:{value:kit.textures?.acquire?.('strata') ?? null},
    graniteRelief:{value:kit.textures?.acquire?.('strata-relief') ?? null},
  };
}
