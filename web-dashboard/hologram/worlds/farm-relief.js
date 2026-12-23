import * as THREE from 'three';

export const pumpBench = 1.57;
export const farmBench = 4.32;
export const farmBenchBounds = { minX: 25.55, maxX: 48, minZ: -17, maxZ: 11, cornerX: 26.77, height: farmBench };

const smooth = THREE.MathUtils.smoothstep;
const rows = [-96,-76,-55,-36,-24,-17,-8,3,11,22,33,44,54,63,75,84];

function rowZ(x,j) {
  const z = 12*j;
  if (j<=-8 || j>=7 || Math.abs(x)>=108) return z;
  return THREE.MathUtils.lerp(rows[j+8],z,smooth(Math.abs(x),72,108));
}

export function wagonRoad(z) {
  const axis=24+.38*z+4*Math.sin(.077*z);
  if (z<0 || z>=22) return axis;
  const curve=Math.max(0,.8-Math.abs(axis-28.8+.065*z));
  const lane=Math.max(axis,28.8-.065*z)+curve*curve/3.2;
  return lane+3.24*smooth(z,6.75,11.85)*(1-smooth(z,12,22));
}

function elevation(x,z) {
  const d = Math.hypot(x,z);
  const bank = smooth(z,12,45)*(1-smooth(d,57,106));
  const rise = 1.86+1.32*Math.sin(.094*x+.107*z)+.97*Math.cos(.144*z-.051*x);
  const meadow = bank*rise+smooth(d,45,132)*(5.4+3.8*Math.sin(x*.047+z*.024)+2.13*Math.cos(.082*z-.025*x)+1.6*Math.sin(.13*x+.086*z));
  if (x>=farmBenchBounds.minX && x<=farmBenchBounds.maxX && z>=farmBenchBounds.minZ && (z<farmBenchBounds.maxZ || (z===farmBenchBounds.maxZ && x>=farmBenchBounds.cornerX))) return farmBench;
  if (d>=94) return meadow;
  const shoulder = THREE.MathUtils.clamp((-x-28.9)/18.65,0,1);
  const hill = smooth(x,48,61);
  const basin = 1-smooth(d,61,94);
  const track = 24+.38*z+4*Math.sin(.077*z);
  const east = smooth(z,11,30)*smooth(x,24,42);
  const west = shoulder*smooth(z,-36,-6)*(1-.036*smooth(z,-14,-6)-.065*smooth(z,-4,4));
  const flank = hill*smooth(z,-39,-3);
  const crown = 2.35*Math.sin(.14*x-.082*z)+2.1*Math.cos(.19*z+.049*x);
  const knoll = 2.75+1.41*Math.sin(.163*z+.11*x);
  const ditch = east*(1-smooth(Math.abs(x-track),0,11));
  const spur = 7.15*smooth(-z,8,34)*(1-smooth(-z,31,59))*(1-smooth(x,-13,11));
  const relief = west*(9.16+.25*knoll+.18*crown)+Math.max(east,flank)*(6.65+knoll+crown)-ditch*3.35+spur;
  if (z<11) return meadow+basin*relief;
  const slope = .208*(z-2)+.21+.31*Math.cos(.154*x+.14*z);
  const crest = slope+1.48*Math.sin(.183*x-.118*z)+1.58*Math.cos(.203*z+.105*x);
  const swell = .95*smooth(x,-51,-24)*(1-smooth(x,0,24))*smooth(z,22,33)*(1-smooth(z,33,44));
  const ridge = z<=11 ? pumpBench : z<=22 ? pumpBench+.542+smooth(x,-24,0)*1.96+smooth(-x,24,36)*1.54 :
    z<=33 ? 7.16+swell+.11*Math.sin(.142*x)-1.99*smooth(x,12,24) :
    z<=44 ? 8.72+.42*Math.cos(.15*x)-2.45*smooth(-x,0,12)*(1-smooth(-x,12,24)) : Math.min(crest,slope);
  const apron = smooth(x,-48,-36)*(1-smooth(x,24,36));
  const field = THREE.MathUtils.lerp(meadow+relief,ridge,apron)-1.6*smooth(-x,48,60)*(1-smooth(-x,60,72));
  const lip = .216*(z-2)+.14+swell+.12*Math.sin(.14*x+.19*z);
  return THREE.MathUtils.lerp(meadow,Math.min(field,lip+6*(x<0 ? smooth(-x,36,51) : smooth(x,48,65))),basin);
}

const side = 41;
function plot(i) {
  let x = i%side*12-240;
  let z = rowZ(x,Math.floor(i/side)-20);
  if (z>=-17 && z<=3) {
    if (x===-36) x=-28.9;
    else if (x===-48) x=-43.5-2*smooth(z,-8,3);
    else if (x===-60) x=-58;
    else if (x===-72) x=-70;
  }
  if (z===22 && x===24) x=33.5;
  if (z>=-17 && z<=11) {
    if (x>=24 && x<=60) {
      if (z===-17) z=farmBenchBounds.minZ;
      else if (z===11) z=farmBenchBounds.maxZ;
    }
    if (x===24) {
      if (z===farmBenchBounds.minZ) x=18;
      else if (z===-8) x=22;
      else if (z===3) x=22.95;
    } else if (x===36) x = z> -8 ? farmBenchBounds.cornerX : farmBenchBounds.minX;
    else if (x===48) x = Math.min(farmBenchBounds.maxX-1,Math.max(36,farmBenchBounds.cornerX+1));
    else if (x===60) x = farmBenchBounds.maxX;
    else if (x===72) x = Math.max(60,farmBenchBounds.maxX+1);
  }
  return [x,Math.fround(elevation(x,z)),Math.fround(z)];
}

let vertices, cells;
function grid() {
  return vertices??=Array.from({length:side*side},(_,i)=>plot(i));
}

const benchBack = [[[3,-3],[3,-4],[2,-3]],[[3,-3],[3,-4],[4,-3]]];
const benchSide = [[[3,-3],[2,-3],[2,-2]],[[3,-3],[3,-2],[2,-2]],[[2,-2],[2,-1],[3,-1]]];

export function farmBenchSolid() {
  const corner = ([column,row]) => grid()[(row+20)*side+column+20];
  const [[minX],[,,minZ],[maxX]] = [[2,-3],[3,-4],[6,-3]].map(corner);
  const slope = face => {
    const { normal, constant } = new THREE.Plane().setFromCoplanarPoints(...face.map(at => new THREE.Vector3(...corner(at))));
    return [-constant/normal.y,-normal.x/normal.y,-normal.z/normal.y];
  };
  return { minX, minY: -1, minZ, maxX, maxY: farmBenchBounds.height, maxZ: farmBenchBounds.maxZ, back: benchBack.map(slope), side: benchSide.map(slope) };
}

export function terrainGeometry() {
  const g = new THREE.PlaneGeometry(480,480,40,40);
  const points = g.attributes.position, plots=grid();
  for (let i=0; i<plots.length; i++) points.setXYZ(i,...plots[i]);
  g.computeVertexNormals();
  return g;
}

const cell = v => Math.min(39,Math.max(0,Math.floor(v/12)+20));

function groundCells() {
  const plots=grid();
  const bins = Array.from({length:40*40},()=>[]);
  function sampleFace(a,b,c) {
    const ax=b[0]-a[0], az=b[2]-a[2], bx=c[0]-a[0], bz=c[2]-a[2];
    const det=ax*bz-az*bx;
    const dx=((b[1]-a[1])*bz-(c[1]-a[1])*az)/det;
    const dz=((c[1]-a[1])*ax-(b[1]-a[1])*bx)/det;
    const face={x:a[0], y:a[1], z:a[2], dx,dz, ax:ax/det,az:az/det,bx:bx/det,bz:bz/det};
    const endX=cell(Math.max(a[0],b[0],c[0])), endZ=cell(Math.max(a[2],b[2],c[2]));
    for(let j=cell(Math.min(a[2],b[2],c[2]));j<=endZ;j++)
      for(let i=cell(Math.min(a[0],b[0],c[0]));i<=endX;i++) bins[j*40+i].push(face);
  }
  for(let j=0;j<40;j++) for(let i=0;i<40;i++) {
    const n = j*side+i;
    sampleFace(plots[n],plots[n+side],plots[n+1]);
    sampleFace(plots[n+side+1],plots[n+1],plots[n+side]);
  }
  return bins;
}

function groundFace(x,z) {
  cells??=groundCells();
  for(const f of cells[cell(z)*40+cell(x)]) {
    const u=x-f.x, v=z-f.z;
    const a=u*f.bz-v*f.bx, b=v*f.ax-u*f.az;
    if(a>=-1e-8 && b>=-1e-8 && a+b<=1.00000001) return f;
  }
  throw Error('Outside the prairie');
}

export function groundHeight(x,z) {
  if (Math.max(Math.abs(x),Math.abs(z))>240) return elevation(x,z);
  const f=groundFace(x,z);
  return f.y+(x-f.x)*f.dx+(z-f.z)*f.dz;
}

export function seedBed(x,z) {
  const f=groundFace(x,z);
  const u=x-f.x, v=z-f.z;
  const y=f.y+u*f.dx+v*f.dz;
  const a=u*f.bz-v*f.bx, b=v*f.ax-u*f.az;
  const span=(x,z)=>.84*(Math.abs(x)+Math.abs(z));
  let tuck=0;
  if (a<span(f.bz,f.bx) || b<span(f.az,f.ax) || 1-a-b<span(f.bz-f.az,f.ax-f.bx)) {
    for(let i=-2;i<=2;i++)for(let j=-2;j<=2;j++) {
      const dx=i*.42, dz=j*.42;
      tuck=Math.max(tuck,y+f.dx*dx+f.dz*dz-groundHeight(x+dx,z+dz));
    }
  }
  return {y,dx:f.dx,dz:f.dz,tuck};
}

const heights = Array.from({length:24},(_,i)=>(elevation(i%6*12-36,11+Math.floor(i/6)*11)-pumpBench).toFixed(6));
export const pumpGround = `
vec3 receiver(vec2 q) {
  const float heights[24] = float[24](${heights.join(',')});
  vec2 pos=clamp(q/vec2(12.,11.)+vec2(3.,-1.),vec2(0.),vec2(5.,3.));
  ivec2 cell=min(ivec2(pos),ivec2(4,2));
  int index=cell.x+cell.y*6;
  vec2 uv=pos-vec2(cell);
  float a=heights[index+1], b=heights[index+6];
  bool lower=uv.x+uv.y<=1.;
  float h=lower ? heights[index] : heights[index+7];
  vec2 grade=lower ? vec2(a,b)-h : h-vec2(b,a);
  return vec3(h+dot(grade,lower ? uv : uv-1.),grade/vec2(12.,11.));
}
float pGround(float x,float z) {
  return receiver(vec2(x,z)).x;
}
vec2 castToField(vec3 p,vec2 sun) {
  float reach=max(0.,p.y*.76);
  for(int i=0;i<3;i++){
    vec3 face=receiver(p.xz+sun*reach);
    reach=clamp(reach+(p.y-reach-face.x)/max(.1,1.+dot(face.yz,sun)),0.,max(0.,p.y));
  }
  return p.xz+sun*reach;
}
`;
