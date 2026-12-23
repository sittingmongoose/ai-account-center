import * as THREE from 'three';

const { lerp, smoothstep } = THREE.MathUtils;

function hash(i,j) {
  let h = Math.imul(i,374761393) + Math.imul(j,668265263);
  h = Math.imul(h ^ (h >>> 13),1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

const pitch = 128;
let lattice;
function noiseGrid() {
  const values = new Float64Array(pitch*64);
  for (let j=-32;j<32;j++) {
    for (let i=-64;i<64;i++) values[(j+32)*pitch+i+64] = hash(i,j);
  }
  return values;
}

export { noise as alpineNoise };

function noise(x,z) {
  lattice ??= noiseGrid();
  const i = Math.floor(x), j = Math.floor(z);
  const u = x-i, v = z-j;
  const a = u*u*(3-2*u), b = v*v*(3-2*v);
  if (i < -64 || i >= 63 || j < -32 || j >= 31) {
    return lerp(lerp(hash(i,j),hash(i+1,j),a),lerp(hash(i,j+1),hash(i+1,j+1),a),b);
  }
  const k = (j+32)*pitch+i+64;
  return (1-b)*((1-a)*lattice[k]+a*lattice[k+1])+
    b*((1-a)*lattice[k+pitch]+a*lattice[k+pitch+1]);
}

export function alpineNormals(geometry) {
  const pos = geometry.attributes.position.array, indices = geometry.index.array;
  const normals = new Float32Array(pos.length);
  for (let i=0;i<indices.length;i+=3) {
    const a = indices[i]*3, b = indices[i+1]*3, c = indices[i+2]*3;
    const ux = pos[c]-pos[b], uy = pos[c+1]-pos[b+1], uz = pos[c+2]-pos[b+2];
    const vx = pos[a]-pos[b], vy = pos[a+1]-pos[b+1], vz = pos[a+2]-pos[b+2];
    const x = uy*vz-uz*vy, y = uz*vx-ux*vz, z = ux*vy-uy*vx;
    normals[a]+=x; normals[a+1]+=y; normals[a+2]+=z;
    normals[b]+=x; normals[b+1]+=y; normals[b+2]+=z;
    normals[c]+=x; normals[c+1]+=y; normals[c+2]+=z;
  }
  for (let i=0;i<normals.length;i+=3) {
    const x = normals[i], y = normals[i+1], z = normals[i+2];
    const scale = 1/(Math.sqrt(x*x+y*y+z*z)||1);
    normals[i]*=scale; normals[i+1]*=scale; normals[i+2]*=scale;
  }
  geometry.setAttribute('normal',new THREE.BufferAttribute(normals,3));
}

function sections(spans) {
  const columns = [], strips = [], lines = [];
  function column(x,height,item) {
    const state = item.value === null ? -1 : item.state === 'projected' ? 1 : 0;
    const prev = columns.at(-1);
    if (prev?.x === x && prev.height === height && prev.state === state) return columns.length-1;
    columns.push({ x,height,state });
    return columns.length-1;
  }
  function join(a,b,item) {
    strips.push({ a,b,item });
  }
  for (const [i,span] of spans.entries()) {
    const { a,b,low,high,item,isolated,forecast } = span;
    const prev = spans[i-1], next = spans[i+1];
    const measured = item.value !== null;
    const left = measured && prev?.b === a && prev.item.value !== null;
    const right = measured && next?.a === b && next.item.value !== null;
    const n = Math.max(measured && !left && !right ? 2 : 1,Math.ceil((b-a)*4.6));
    if (measured && !left) column(a,0,item);
    const before = columns.length-1;
    let last = column(a,low,item);
    if (measured && (!left || prev.high !== low)) {
      const rising = !left || low > prev.high;
      const owner = rising ? item : prev.item;
      join(before,last,owner);
      if (left) lines.push({ a,b:a,low:Math.min(prev.high,low),high:Math.max(prev.high,low),item:owner });
    }
    for (let j=1;j<=n;j++) {
      const x = j === n ? b : lerp(a,b,j/n);
      const y = j === n ? high : lerp(low,high,j/n);
      const k = column(x,y,item);
      if (measured && !isolated) {
        lines.push({ a:columns[last].x,b:x,low:columns[last].height,high:y,item,forecast });
      }
      join(last,k,item);
      last = k;
    }
    if (measured && !right) join(last,column(b,0,item),item);
  }
  return { columns,strips,lines };
}

function shapeRow(columns,profile,d,z) {
  const slope = 6.7 / (d+.065)**1.08;
  for (let i=0;i<columns.length;i++) {
    const { x,height,state } = columns[i];
    const dx = i ? Math.max(0,x-columns[i-1].x) : 0;
    const rise = dx && dx*slope*(.58+.87*noise(x*.41,z*.25));
    columns[i].rise = rise;
    profile[i] = i && state >= 0 ? Math.min(height,profile[i-1]+rise) : height;
  }
  for (let i=columns.length-2;i>=0;i--) {
    if (columns[i].state >= 0) profile[i] = Math.min(profile[i],profile[i+1]+columns[i+1].rise);
  }
}

function relief(x,z,d,altitude) {
  if (d === 0 || d === 1) return 1-d;
  const basin = noise(.19*x,.18*z);
  const flow = x+.16*z+1.27*(basin-.5);
  const slab = noise(.56*flow,.32*z);
  const rib = Math.abs(noise(1.19*flow+.62*slab,.49*z)-.5)*2;
  const arch = 4*d*(1-d);
  const tongue = d+arch*(.31*(basin-.5)+.135*(slab-.5)+.041*rimCut(rib));
  const ledge = noise(.29*x+.23*z,4.7);
  const first = .11+.28*ledge;
  const second = .57+.19*noise(.43*x-.14*z,9.2);
  const upper = smoothstep(tongue,first,first+.058+.11*slab);
  const fall = smoothstep(tongue,second,second+.073+.12*basin);
  const scarp = .55*tongue+.28*upper+.17*fall;
  const shelf = Math.abs(noise(.34*flow+.024*z,1.41*z+.43*slab)-.46);
  const chasm = (1-smoothstep(shelf,0,.14))*smoothstep(slab,.29,.72);
  const cut = .077*chasm+.157*rimCut(rib)*smoothstep(basin,.2,.67);
  const rift = Math.abs(noise(.86*flow+.32*z+.61*slab,.67*z+.62*basin)-.5);
  const broken = (1-smoothstep(altitude,.8,5.2))*arch;
  const floor = .46+.47*slab+.24*rib-.42*(1-smoothstep(rift,0,.18));
  const low = Math.max(.08,floor+(.116-.15*chasm)*Math.sin(3.9*z+flow));
  const bank = smoothstep(d,.58,.79)*(1-smoothstep(d,.79,1));
  const talus = (.24*basin+.09*slab+.13*rib)*bank;
  const high = (1-scarp-arch*cut)*(1-smoothstep(d,.7,1))+.31*talus;
  const base = low*(1-smoothstep(d,.59,1));
  return Math.max(0,Math.min(1,lerp(high,base,broken)));
}

function rimCut(distance) {
  return 1-smoothstep(distance,0,.37);
}

function bandLimit(columns,surface,stride,rear) {
  const across = surface.slice(), sculpted = surface.slice();
  const interior = j => j > 0 && j < stride-1 && j !== rear;
  function joins(i,step) {
    let n = i+step;
    while (n >= 0 && n < columns.length && columns[n].x === columns[i].x) n += step;
    return n >= 0 && n < columns.length && columns[n].state >= 0 ? n : i;
  }
  for (let i=0;i<columns.length;i++) {
    if (columns[i].state < 0) continue;
    const left = joins(i,-1)*stride, right = joins(i,1)*stride, self = i*stride;
    for (let j=1;j<stride-1;j++) {
      if (interior(j)) across[self+j] = .25*(surface[left+j]+2*surface[self+j]+surface[right+j]);
    }
  }
  for (let i=0;i<columns.length;i++) {
    if (columns[i].state < 0) continue;
    for (let k=i*stride+1;k<(i+1)*stride-1;k++) {
      if (interior(k-i*stride)) sculpted[k] = .25*(across[k-1]+2*across[k]+across[k+1]);
    }
  }
  return sculpted;
}

function shadeIce(columns,rest,geology,stride) {
  const horizon = new Float32Array(columns.length*stride);
  for (let i=0;i<columns.length;i++) {
    const start = i*stride;
    const dx = i ? columns[i].x-columns[i-1].x : 0;
    const last = start-1;
    let left = start-stride;
    for (let k=start;k<start+stride;k++) {
      const y = rest[k*3+1];
      horizon[k] = y;
      if (!i || !columns[i].height || columns[i].state<0) continue;
      const z = rest[k*3+2]+.424*dx;
      while (left<last && rest[3*(left+1)+2]<z) left++;
      if (left===last || z<rest[3*left+2]) continue;
      const t = (z-rest[3*left+2])/(rest[3*(left+1)+2]-rest[3*left+2]);
      const blocker = lerp(horizon[left],horizon[left+1],t)-dx*.45;
      horizon[k] = Math.max(y,blocker);
      geology[k*3+2] = smoothstep(blocker-y,0,2.3);
    }
  }
}

function webSurface({ z,back,width },columns,strips,steps,rear) {
  const stride = steps+1, count = columns.length*stride;
  const rest = new Float32Array(count*3), geology = new Float32Array(count*3);
  const profile = new Float32Array(columns.length);
  for (const column of columns) {
    const { x } = column;
    column.front = (.56+.24*noise(x*.16,1)+.14*noise(x*.54,2)+.06*noise(x*1.46,6))*(back+width-z);
    column.shoulder = .28+.55*noise(x*.32,z*.47);
    column.rear = (.53+.31*noise(x*.26,3)+.16*noise(x,4))*(back-z);
  }
  const altitudes = new Float64Array(count), surface = new Float64Array(count);
  for (let j=0;j<=steps;j++) {
    const d = j < rear ? (rear-j)/rear : (j-rear)/(steps-rear);
    const crest = 1-smoothstep(d,0,.18);
    if (d > 0 && d < 1) shapeRow(columns,profile,d,lerp(z,j < rear ? back : back+width,d));
    for (let i=0;i<columns.length;i++) {
      const { x,height,state,front,rear:behind,shoulder } = columns[i];
      const reach = state < 0 ? d : d*(1+shoulder*(1-d));
      const depth = z+reach*(j < rear ? behind : front);
      const v = i*stride+j, k = 3*v;
      const altitude = d > 0 && d < 1 ? lerp(profile[i],height,crest) : height;
      altitudes[v] = altitude;
      surface[v] = state < 0 ? 1-smoothstep(d,0,.52) : relief(x,depth,d,altitude);
      rest[k] = x;
      rest[k+2] = depth;
      geology[k] = d;
      geology[k+1] = state;
    }
  }
  const sculpted = bandLimit(columns,surface,stride,rear);
  for (let v=0;v<count;v++) rest[3*v+1] = altitudes[v]*sculpted[v];
  shadeIce(columns,rest,geology,stride);
  const indices = [], owners = [];
  function vertex(i,j) {
    const k = i*stride+j;
    if (i && columns[i].x === columns[i-1].x && columns[i].state === columns[i-1].state
      && rest[k*3+1] === rest[(k-stride)*3+1]) return k-stride;
    return k;
  }
  for (const { a,b,item } of strips) {
    let left = vertex(a,0), right = vertex(b,0);
    for (let j=0;j<steps;j++) {
      const nextLeft = vertex(a,j+1), nextRight = vertex(b,j+1);
      if (left !== right) {
        indices.push(left,nextLeft,right);
        owners.push(item);
      }
      if (nextLeft !== nextRight) {
        indices.push(right,nextLeft,nextRight);
        owners.push(item);
      }
      left = nextLeft;
      right = nextRight;
    }
  }
  return { rest,geology,indices,pick: hit => owners[hit.faceIndex] };
}

let nativeSurface;
export function installGlacierSurface(surface) {
  nativeSurface = surface;
}

export function glacier(lane,budget) {
  const { spans,z } = lane;
  const { columns,strips,lines } = sections(spans);
  const steps = Math.max(2,Math.min(62,Math.floor(budget/strips.length)));
  const rear = Math.max(1,Math.round(steps*.33));
  const stride = steps+1, count = columns.length*stride;
  const { rest,geology,indices,normal,pick } = nativeSurface?.(lane,columns,strips,steps,rear)
    ?? webSurface(lane,columns,strips,steps,rear);
  const geometry = new THREE.BufferGeometry();
  const position = new THREE.BufferAttribute(rest.slice(),3).setUsage(THREE.DynamicDrawUsage);
  geometry.setAttribute('position',position);
  geometry.setAttribute('geology',new THREE.BufferAttribute(geology,3));
  geometry.setIndex(indices);
  if (normal) geometry.setAttribute('normal',new THREE.BufferAttribute(normal,3));
  else alpineNormals(geometry);
  const bounds = new THREE.Box3();
  for (let i=0;i<count;i+=stride) {
    bounds.min.x = Math.min(bounds.min.x,rest[i*3]);
    bounds.max.x = Math.max(bounds.max.x,rest[i*3]);
    bounds.min.z = Math.min(bounds.min.z,rest[i*3+2]);
    bounds.max.z = Math.max(bounds.max.z,rest[(i+steps)*3+2]);
    bounds.max.y = Math.max(bounds.max.y,rest[(i+rear)*3+1]);
  }
  bounds.min.y = 0;
  geometry.boundingBox = bounds;
  geometry.boundingSphere = bounds.getBoundingSphere(new THREE.Sphere());
  const scales = new Float64Array(columns.length).fill(1);
  function reveal(rise) {
    let changed = false;
    for (let i=0;i<count;i+=stride) {
      const scale = rise(rest[i*3]);
      if (scales[i/stride] === scale) continue;
      scales[i/stride] = scale;
      changed = true;
      for (let j=i;j<i+stride;j++) {
        position.setY(j,rest[j*3+1]*scale);
        position.setZ(j,scale === 0 ? z : rest[j*3+2]);
      }
    }
    if (changed) position.needsUpdate = true;
  }
  return { geometry,rest,lines,reveal,pick };
}
