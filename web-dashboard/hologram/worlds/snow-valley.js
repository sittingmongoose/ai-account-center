import { artwork } from './artwork.js';
import { cabinX, cabinZ, clearance } from './snow-clearing.js';
import { imprint } from './scenery.js';
import * as THREE from 'three';
import { alpineNoise as noise } from './alpine-ice.js';
import { snowBench, benchRunout, cableHold, chaletHold, chaletDrift, driftReach, benchFlank, groveBenches, benchSpan, benchStage, plinthFloor, bootTrail, cornices, ledgeShade, iceShelves } from './snow-shelves.js';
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

function mountainRoom(x,z,base) {
  const space = abs(.71*(abs(x)-35.5)-.73*(-16-z));
  return clearance(x,z)-base-.65-max(0,3.3-space);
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
  const room = max(.01,mountainRoom(x,z,base));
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

const subdivisions = 2, blurCells = 1.5, widestBlurredCell = 3;

function refine(axis,from,to) {
  let first = 0, last = axis.length-1;
  while (first<last && axis[first+1]<=from) first++;
  while (last>first && axis[last-1]>=to) last--;
  const points = [], cells = [];
  for (let i=first;i<last;i++) {
    for (let s=0;s<subdivisions;s++) {
      points.push(axis[i]+(axis[i+1]-axis[i])*s/subdivisions);
      cells.push(i+s/subdivisions);
    }
  }
  points.push(axis[last]);
  cells.push(last);
  const spans = points.map((point,s)=>.5*((points[s+1] ?? point)-(points[s-1] ?? point)));
  return {points,cells,spans};
}

function tents(axis,fine,radius) {
  return axis.map((center,i)=>{
    const spacing = .5*((axis[i+1] ?? center)-(axis[i-1] ?? center))*(i>0 && i<axis.length-1 ? 1 : 2);
    const reach = radius ?? blurCells*min(widestBlurredCell,spacing);
    const taps = [], weights = [];
    let total = 0;
    fine.points.forEach((point,s)=>{
      const weight = max(0,1-abs(point-center)/reach)*fine.spans[s];
      if (weight>0) { taps.push(s); weights.push(weight); total += weight; }
    });
    return {taps,weights,total};
  });
}

function blur(values,columns,across,along,i,j) {
  const {taps,weights,total} = across[i], row = along[j];
  if (!total || !row.total) return null;
  let sum = 0;
  for (let t=0;t<row.taps.length;t++) {
    const r = row.taps[t];
    let line = 0;
    for (let s=0;s<taps.length;s++) line += weights[s]*values[r*columns+taps[s]];
    sum += row.weights[t]*line/total;
  }
  return sum/row.total;
}

function benchRow(z,soilAt) {
  if (z<=benchSpan.near || z>=benchSpan.far) return (x,grade)=>grade;
  const [west,east] = [-1,1].map(side=>{
    const rim = side*benchSpan.rim, root = soilAt(rim,z);
    return {root,rim:snowBench(rim,z,root),flank:soilAt(side*benchSpan.foot,z)};
  });
  return (x,grade)=>abs(x)>benchSpan.rim && abs(x)<benchSpan.foot
    ? benchRunout(x,grade,x<0 ? west : east) : snowBench(x,z,grade);
}

function benchRelief(xs,zs,soil,soilAt,trees) {
  const width = xs.length, reach = blurCells*widestBlurredCell;
  const fx = refine(xs,-benchSpan.foot-reach,benchSpan.foot+reach), fz = refine(zs,benchSpan.near-reach,benchSpan.far+reach);
  const columns = fx.points.length, rows = fz.points.length, relief = new Float64Array(columns*rows);
  const base = new Float64Array(relief.length);
  for (let j=0;j<rows;j++) {
    const bench = benchRow(fz.points[j],soilAt);
    for (let i=0;i<columns;i++) {
      const grade = soilAt.cells(fx.cells[i],fz.cells[j]);
      base[j*columns+i] = grade;
      relief[j*columns+i] = bench(fx.points[i],grade);
    }
  }
  groveBenches(fx.points,fz.points,relief,soilAt,trees);
  for (let k=0;k<relief.length;k++) relief[k] -= base[k];
  const across = tents(xs,fx), along = tents(zs,fz), driftRows = tents(zs,fz,driftReach);
  const heights = new Float64Array(width*zs.length);
  for (let j=0;j<zs.length;j++) {
    const z = zs[j], bench = benchRow(z,soilAt);
    for (let i=0;i<width;i++) {
      const k = j*width+i, x = xs[i], grade = soil[k], held = bench(x,grade);
      const blurred = blur(relief,columns,across,along,i,j);
      if (benchStage(x,z) || blurred===null) { heights[k] = held; continue; }
      const hold = chaletHold(x,z);
      const drift = hold && chaletDrift(x,z);
      const court = drift ? held+(grade+blur(relief,columns,across,driftRows,i,j)-held)*drift : held;
      const settled = court+(grade+blurred-court)*(1-hold);
      const raise = max(0,settled-held)*max(cableHold(x,z),benchFlank(x,z));
      heights[k] = max(settled-raise,plinthFloor(x,z));
    }
  }
  groveBenches(xs,zs,heights,soilAt,trees);
  return heights.map((height,k)=>height-soil[k]);
}

const rimStart = 105;

function shapeSpurs(xs,zs,heights,depths) {
  const width = xs.length, neighbors = [-1,1,-width,width,1-width,width-1];
  const low = heights.slice(), high = heights.slice();
  const slopes = [], cells = [];
  function minimumRise(a,b) {
    return heights[b]-heights[a]+min(0,depths[b]-depths[a]);
  }
  for (let j=1;j<zs.length-1;j++) {
    for (let i=1;i<width-1;i++) {
      const k = j*width+i, x = xs[i], z = zs[j], y = heights[k];
      const margin = max(abs(x)-benchSpan.x,z-benchSpan.far);
      if (margin<0 || z<benchSpan.near) continue;
      const radius = hypot(x,z);
      if (radius>rimStart) continue;
      const dx = xs[i+1]-x, dz = zs[j+1]-z;
      const step = max(dx,dz,x-xs[i-1],z-zs[j-1]);
      slopes.push(k);
      if (margin>=step && radius+step<=rimStart) {
        low[k] = y-step;
        high[k] = y+min(step,max(0,mountainRoom(x,z,y)));
      }
      if (max(dx,dz)>=1.5*min(dx,dz)) cells.push(k);
    }
  }
  const retainedRise = .05, cut = .2, fill = 1-retainedRise-cut;
  for (const k of slopes) {
    let uphill = k, rise = 0;
    for (const step of neighbors) {
      const gap = minimumRise(k,k+step);
      if (gap>rise) { uphill = k+step; rise = gap; }
    }
    if (uphill!==k) {
      high[k] = min(high[k],heights[k]+fill*rise);
      low[uphill] = max(low[uphill],heights[uphill]-cut*rise);
    } else {
      low[k] = high[k] = heights[k];
      for (const step of neighbors) {
        const n = k+step, gap = minimumRise(n,k);
        if (gap<=0) low[n] = high[n] = heights[n];
        else high[n] = min(high[n],heights[n]+(1-retainedRise)*gap);
      }
    }
  }
  function shift(k,delta) {
    heights[k] = max(low[k],min(high[k],heights[k]+delta));
  }
  function balance(a,b,c,d,span,otherSpan) {
    const u = 1/span, v = 1/otherSpan;
    const jump = (heights[b]-heights[a])*u-(heights[d]-heights[c])*v;
    const limit = .2;
    if (abs(jump)<=limit) return;
    const correction = (jump-Math.sign(jump)*limit)/(2*(u*u+v*v));
    shift(a,correction*u);
    shift(b,-correction*u);
    shift(c,-correction*v);
    shift(d,correction*v);
  }
  for (let pass=0;pass<12;pass++) {
    for (const k of cells) {
      const i = k%width, j = floor(k/width);
      const dx = xs[i+1]-xs[i], dz = zs[j+1]-zs[j];
      if (dz>dx) balance(k,k+1,k+width-1,k+width,dx,xs[i]-xs[i-1]);
      else balance(k,k+width,k+1-width,k+1,dz,zs[j]-zs[j-1]);
      const short = min(dx,dz);
      balance(k,k+1,k+width,k+width+1,short,short);
    }
  }
}

export function valleyRandom() {
  let state = 37986;
  return () => (state = (Math.imul(state,1664525)+1013904223)>>>0)/4294967296;
}

export function snowfield(field,random=valleyRandom()) {
  const peaksByRange=summits();
  const xs = grid([[-160],[-108,1],[-54,12],[-42,6],[-36,3],[36,50],[42,3],[54,6],[108,12],[160,1]]);
  const zs = grid([[-160],[-108,2],[-72,14],[-40,23],[-16,14],[6,1],[10,1],[38,28],[44,6],[50,4],[62,4],[108,12],[144,1]]);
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
  const timberline = heights.slice();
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
  ground.traverse=(x,z,dx,dz,visit)=>{
    const edges=[0,1];
    function boundaries(axis,start,run) {
      if (!run) return;
      const a=cell(axis,min(start,start+run)), b=cell(axis,max(start,start+run));
      for (let i=floor(a)+1;i<b;i++) edges.push((axis[i]-start)/run);
    }
    boundaries(xs,x,dx);
    boundaries(zs,z,dz);
    edges.sort((a,b)=>a-b);
    for(let j=1;j<edges.length;j++) {
      const a=edges[j-1], b=edges[j];
      if (j>1) visit(a);
      const mid=.5*(a+b);
      const i=floor(cell(xs,x+mid*dx)), k=floor(cell(zs,z+mid*dz));
      const width=xs[i+1]-xs[i], length=zs[k+1]-zs[k];
      const slope=dx/width+dz/length;
      if (slope===0) continue;
      const cross=(1-(x-xs[i])/width-(z-zs[k])/length)/slope;
      if (cross>a && cross<b) visit(cross);
    }
  };
  ground.timberline=(x,z)=>sample(timberline,cell(xs,x),cell(zs,z));
  ground.trees=artwork.alps.planting(random,ground);
  const soilAt=(x,z)=>sample(timberline,cell(xs,x),cell(zs,z));
  soilAt.cells=(u,v)=>sample(timberline,u,v);
  const relief=benchRelief(xs,zs,timberline,soilAt,ground.trees);
  for (let k=0;k<heights.length;k++) heights[k]+=relief[k];
  ground.ice=iceShelves(ground);
  function offset(dx,dz) {
    const u = xs.map(x=>cell(xs,x+dx));
    const v = zs.map(z=>cell(zs,z+dz));
    return (i,j)=>sample(heights,u[i],v[j]);
  }
  const leeSide = offset(-2.7,.567);
  const sunSide = offset(-2.5,1.06), opposite = offset(2.5,-1.06);
  const highSide = offset(1.06,2.5), lowSide = offset(-1.06,-2.5);
  const rays = [4.5,7,10,14,19,26,35,46].map(d=>({
    ground:offset(-d,.424*d), rise:.45*d, spread:1+.087*d,
  }));
  function skyLight(i,j,y) {
    if (abs(xs[i])>110 || abs(zs[j])>110) return 1;
    const sunward = sunSide(i,j)-y;
    const recess = sunward+opposite(i,j)-y;
    const hollow = zs[j]>10 && zs[j]<62 ? max(recess,.72*(highSide(i,j)+lowSide(i,j)-2*y)) : recess;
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
    }
  }
  shapeSpurs(xs,zs,heights,depths);
  const lights = new Float64Array(heights.length);
  for (const [j,z] of zs.entries()) {
    for (const [i,x] of xs.entries()) {
      const k = j*width+i, y = heights[k], depth = depths[k];
      const shade = lights[k] = skyLight(i,j,y)*ledgeShade(x,z,y,ground.ice);
      const radius=hypot(x,z);
      const excess=max(0,radius-rimStart);
      const inset=excess ? (rimStart+9*excess/(9+excess))/radius : 1;
      const a = field.vertex(x*inset,y,z*inset,null,1,depth,shade);
      if (!i || !j) continue;
      const b = a-xs.length;
      const catches = apron(x,z)===1 && abs(x)<90 && abs(z)<85 && (z>13 || z < -24 || abs(x)>46);
      field.triangle(b-1,a-1,b,catches);
      field.triangle(b,a-1,a,catches);
    }
  }
  cornices(field,ground);
  ground.light=(x,z)=>sample(lights,cell(xs,x),cell(zs,z));
  return ground;
}

const beyond = {seam:104,tuck:3,end:184,span:38,shear:.55,sectors:240,rings:30,drifts:4};

export function outerRange(range,ground) {
  const {seam,tuck,end,span,shear,sectors,rings,drifts} = beyond;
  const radii = Array.from({length:rings+1},(_,j)=>seam-tuck+(end-seam+tuck)*j/rings);
  let snow = radii.map(radius=>{
    const turns = max(0,radius-seam)/span, within = min(radius,seam)-span*(1-abs(turns%2-1));
    return Array.from({length:sectors},(_,i)=>{
      const angle = 2*Math.PI*i/sectors+shear*turns, x = within*cos(angle), z = within*sin(angle);
      return [ground(x,z),ground(x,z,true),ground.light(x,z)];
    });
  });
  for (let pass=0;pass<drifts;pass++) {
    snow = snow.map((ring,j)=>radii[j]<=seam || j===rings ? ring : ring.map((spot,i)=>{
      const around = [ring[(i+1)%sectors],ring[(i+sectors-1)%sectors],snow[j-1][i],snow[j+1][i]];
      return spot.map((value,k)=>.5*value+.125*around.reduce((sum,next)=>sum+next[k],0));
    }));
  }
  for (const [j,radius] of radii.entries()) {
    for (let i=0;i<=sectors;i++) {
      const angle = 2*Math.PI*i/sectors, [height,depth,light] = snow[j][i%sectors];
      const a = range.vertex(radius*cos(angle),height-.5*max(0,seam-radius),radius*sin(angle),null,1,depth,light);
      if (!i || !j) continue;
      const b = a-sectors-1;
      range.triangle(b-1,b,a-1);
      range.triangle(b,a,a-1);
    }
  }
}

export function shadows(trees,ground) {
  const width = 512, height = 384;
  const {pixels,ready}=imprint('valley-shade',width*4,height);
  function cast(x,z,h,lodge=false) {
    const base = ground(x,z);
    const reach = h+max(0,min(4,base));
    const radius = lodge ? 4.6 : .29*h+.6;
    const left = max(1,floor((x-radius+80)*3.2));
    const right = min(width-2,floor((x+radius+2.45*reach+80)*3.2));
    const back = max(1,floor((z-radius-1.14*reach+72)*3.2));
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
        const height = (ground(x+dx,z+dz)-base)/h;
        for (let channel=1;channel<=2;channel++) {
          const t = height+length/(channel===1 ? 2.57 : 2.26);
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
    for (const z of [-1.5,3.52]) cast(cabinX+5.08,cabinZ+z,2.12);
    for (let j=0;j<height;j++) {
      const z=(j+.5)/3.2-72;
      if(z<16 || z>44) continue;
      for (let i=0;i<width;i++) {
        const x=(i+.5)/3.2-80;
        if(x< -3 || x>26) continue;
        const k=4*(j*width+i);
        const edge=max(abs(x-cabinX-4.135)-1.15,abs(z-cabinZ-1)-2.64);
        pixels[k]=max(pixels[k],203*exp(-max(0,edge)*2.32));
        const walk=bootTrail(x,z);
        const ski=z-cabinZ-4.2;
        const skis=hypot(x-cabinX-2-.22*ski-.72*sin(.29*ski),max(0,-ski, ski-8.7));
        const track=max(1-smooth(clamp((walk-.44)*1.46)),.76*(1-smooth(clamp((skis-.18)*1.86))));
        pixels[k+3]=255*track;
      }
    }
  }
  return linearMap(pixels,width,height);
}

function linearMap(pixels,width,height) {
  const map = new THREE.DataTexture(pixels,width,height);
  map.magFilter = map.minFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  return map;
}

function spread(values,count,lines,stride,pitch,radius) {
  const reach = Math.ceil(3*radius), weights = [];
  for (let d=-reach;d<=reach;d++) weights.push(exp(-.5*(d/radius)**2));
  const result = new Float64Array(values.length);
  for (let line=0;line<lines;line++) {
    for (let s=0;s<count;s++) {
      let sum = 0, total = 0;
      for (let d=max(-reach,-s);d<=min(reach,count-1-s);d++) {
        sum += weights[d+reach]*values[line*pitch+(s+d)*stride];
        total += weights[d+reach];
      }
      result[line*pitch+s*stride] = sum/total;
    }
  }
  return result;
}

export function contours(ground) {
  const {left,near,texel,width,height,base,span,depth,blur} = artwork.alps.reliefFrame;
  const {pixels,ready}=imprint('valley-relief',width*4,height);
  if (!ready) {
    const [heights,layers] = [false,true].map(layer=>{
      const field = new Float64Array(width*height);
      for (let j=0;j<height;j++) {
        for (let i=0;i<width;i++) field[j*width+i] = ground(left+(i+.5)*texel,near+(j+.5)*texel,layer);
      }
      return spread(spread(field,width,height,1,width,blur/texel),height,width,width,1,blur/texel);
    });
    for (let k=0;k<width*height;k++) {
      const level = Math.round(65535*clamp((heights[k]-base)/span));
      pixels.set([level>>8,level&255,Math.round(255*clamp(layers[k]/depth)),255],4*k);
    }
  }
  return linearMap(pixels,width,height);
}

export function snowLevel({image:{data}}) {
  const {left,near,texel,width,height,base,span} = artwork.alps.reliefFrame;
  const level = (i,j) => {
    const k = 4*(width*max(0,min(height-1,j))+max(0,min(width-1,i)));
    return base+span*(256*data[k]+data[k+1])/65535;
  };
  return (x,z) => {
    const u = (x-left)/texel-.5, v = (z-near)/texel-.5, i = floor(u), j = floor(v);
    const row = k => level(i,k)+(level(i+1,k)-level(i,k))*(u-i);
    return row(j)+(row(j+1)-row(j))*(v-j);
  };
}

export function valleyUniforms(kit) {
  return {
    ...glacierLight(kit),
    iceScale:kit.phase?.iceScale ?? {value:new THREE.Vector2(1,0)},
    granite:{value:kit.textures?.acquire?.('strata') ?? null},
    graniteRelief:{value:kit.textures?.acquire?.('strata-relief') ?? null},
  };
}
