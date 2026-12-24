
const { sin, cos, abs, max, min, PI } = Math;
const smooth = (x) => {
  const t = min(1, max(0, x));
  return t * t * (3 - 2 * t);
};
const bell = x => 1 / (1 + x * x);
const rim = 4.4;
const west = Math.atan2(-20, 51);
const east = Math.atan2(28, 61);
const spurOutlet = .84;
const short = Math.hypot(20, 51);
const long = Math.hypot(28, 61);

function shoreline(a) {
  const shelf = 60 + 7 * sin(a) ** 2 + 1.7 * sin(8*a) + 1.1 * cos(17*a) + .6 * sin(39*a);
  const left = smooth(1 - abs(a-west)/.33);
  const right = smooth(1 - abs(a-east)/.35);
  return min(shelf*(1-left-right) + left*short + right*long, 64 / max(.1,cos(a)));
}

const channels = [
  [-PI,0,6], [-2.21,.26,8], [-1.45,.43,9], [-.89,.35,9],
  [west,.62,14], [-.138,.31,9], [.093,.52,11], [east,1,27],
  [spurOutlet,.46,12], [1.25,.36,10], [1.67,.49,10], [2.32,.22,7], [PI,0,6],
];

const cascades = [
  [0,0],[2,-.36],[6.2,1.43],[9.7,.94],[14.1,-.32],[19,2.61],[23,2.48],
  [28.4,.19],[32,1.02],[37,-1.41],[40.6,-3.56],[46,-3.17],
  [49,-3.75],[53.6,-1.96],[58,-1.12],[long-rim,0],
];

function spillway(s) {
  for (let i=1;i<cascades.length;i++) {
    const [end,to] = cascades[i];
    if (s>end) continue;
    const [start,from] = cascades[i-1];
    const t = (s-start)/(end-start);
    const [before,lower] = cascades[Math.max(0,i-2)];
    const [after,upper] = cascades[Math.min(i+1,cascades.length-1)];
    const slopeIn = (to-lower)*(end-start)/(end-before);
    const slopeOut = (upper-from)*(end-start)/(after-start);
    return from+(to-from)*smooth(t) + t*(1-t)*(slopeIn*(1-t)-slopeOut*t);
  }
  return 0;
}

function course(a,r) {
  const s = max(0,r-rim);
  if (a===spurOutlet) return a-.14*(1-smooth(s/22))+(.5*spillway(s)+.72*sin(.36*s)*smooth(s/9))/r;
  if (!s || abs(a)===PI) return a;
  const sway = .28*sin(s*.71+a*17)+.13*sin(s*1.62+a*4)+.07*sin(s*3.2-a);
  const bend = spillway(s)*smooth(1-abs(a-east)/.91);
  if (a===east) return a+(bend+sway*smooth(s/8)*smooth((long-r)/9))/r;
  const u = min(1,s/(short-rim));
  const tributary = a===west
    ? (2.65*sin(11*u+1)+1.36*sin(21*u)-.85*sin(36*u)+sway)*smooth((1-u)*7)
    : bend+1.48*sin(s*.24+5*a)+sway;
  return a+tributary*smooth(s/16)/r;
}

function crown(a) {
  return 42 + .52*sin(4*a+.65) + .29*sin(11*a) + .15*cos(23*a) + .04*sin(66*a);
}

function block(x,z) {
  let v = Math.imul(x,1619)^Math.imul(z,31337);
  v = Math.imul(v^(v>>>16),0x7feb352d);
  return Math.imul(v^(v>>>15),0x846ca68b)/2147483648;
}

function fault(x,z) {
  const i = Math.floor(x), j = Math.floor(z);
  const u = x-i, v = z-j;
  return block(i,j)*(1-max(u,v))+block(i+1,j+1)*min(u,v)
    +(u>v ? block(i+1,j) : block(i,j+1))*abs(u-v);
}

function escarpment(a,r) {
  const x = r*sin(a-east), z = r*cos(a-east);
  const fold = fault(.119*x+.044*z,.093*z-.062*x);
  const slab = fault(.21*x-.058*z,.17*z+.12*x);
  const shale = fault(.6*x+.24*z,.51*z-.38*x);
  const joint = fault(.29*x+.063*z+.32*fold,.094*z-.078*x);
  const ridge = fault(.059*x-.017*z,.053*z+.021*x);
  const step = smooth(4*slab+1.17*fold+.37*shale);
  const flutes = fault(.54*x-.055*z+.48*joint,.086*z+.07*x);
  const breccia = fault(1.32*x+.13*z,.61*z-.22*x);
  const plates = 1.84*smooth(5*flutes+.73*shale)-2.86*bell(14*flutes);
  return 5.68*ridge+3.42*fold+3.18*slab+1.64*shale+1.97*step+plates+.87*breccia
    -3.1*bell(8*joint)-2.57*bell(6*fold+1.7*slab);
}

function bedHeight(s,u) {
  const drop = .35*sin(.86*s)+.54*sin(.43*s+.7);
  return 42*(1-u)*(1-.42*u)+drop*sin(PI*u);
}

function bankLimit(rings) {
  const river = rings.map(r=>r*sin(course(east,r)-east));
  const floor = rings.map(r=>bedHeight(r-rim,(r-rim)/(long-rim)));
  return (row,a,y)=>{
    const r = rings[row];
    if (abs(a-east)>.54 || r<12 || r>long) return y;
    const x = r*sin(a-east);
    for (let i=row-1;i>=max(4,row-12);i--) {
      const gap = abs(x-river[i]);
      if (gap>7) continue;
      y = min(y,max(floor[row]+.08,floor[i]-.21+max(0,gap-.39)*1.36));
    }
    return y;
  };
}

function height(a,r,d,strength,outlet) {
  const s = r-rim;
  if (s<=0) return crown(a)+s*2.5;
  const t = s/(shoreline(a)-rim);
  const u = s/(outlet-rim);
  const floor = bedHeight(s,u);
  const slope = 42*(1-t)*(1-.42*t);
  const exposure = smooth(s/7)*smooth((1-t)*5);
  const shoulder = 4.3*bell((t-.27)*5)+1.4*bell((t-.83)*18);
  const rock = slope+exposure*(escarpment(a,r)+shoulder);
  const main = smooth((strength-.64)/.35);
  const width = .38+main*(.34+.67*smooth(s/17)+.56*smooth((u-.8)*5));
  const distance = abs(d)-width;
  const bed = smooth(1-distance/(1.98+main*1.22))*smooth(strength/.22);
  const sill = 2.85*smooth(s/8)*smooth((29-s)/23);
  const gully = floor+(sill-.66*exposure)*(1-smooth((strength-.52)/.1));
  const cut = fault(.146*s,Math.sign(d)*2.38);
  const spur = .78+1.49*smooth((s-17)/28)+.68*cut;
  const wall = (4.09+2.5*cut+1.41*fault(.51*s,.68*d))
    *bell((distance-spur)*1.23)*smooth(distance*1.5)*main*smooth(s/9)*smooth((1-u)*5);
  const perched = smooth(strength/.22)*(1-main)*smooth((s-3)/18)*smooth((1-u)*4);
  const crest = 1.05+.55*cut;
  const reach = smooth((strength-.22)/.4);
  const lip = distance<crest ? 1 : bell((distance-crest)*2.4);
  const moat = bell((distance-crest-1.35)*1.2)*smooth((distance-crest)*1.6);
  const levee = perched*((3+4.8*reach)*lip-(2.3+3.2*reach)*moat);
  const y = rock*(1-bed)+bed*gully+wall+levee+(crown(a)-42)*(1-smooth(s/5));
  return min(y,(64.5-r*cos(a))*1.8,43-s*.32);
}

const peaks = [
  [-180,-134,16,58,39],[-135,-142,22,48,32],[-91,-163,24,56,37],
  [-52,-158,19,42,31],[-10,-187,21,59,40],[33,-199,19,53,36],
  [78,-200,16,53,32],[122,-229,13,56,35],
  [-105,-101,13,39,21],[-70,-113,11,29,17],[17,-143,12,31,18],[49,-156,9,32,17],
];

function terrain() {
  const positions = [], flows = [], indices = [];
  function point(x,y,z,d,strength,run) {
    positions.push(x,y,z);
    flows.push(d,strength,run,1);
  }
  function stitch(start,count) {
    for (let i=start;i<start+count;i++) {
      const next = i+count+1;
      indices.push(i,next,i+1,i+1,next,next+1);
    }
  }
  const joins = [];
  return { positions, flows, indices, joins, point, stitch };
}

function summit({positions,joins,indices,point,stitch}) {
  const rings = [1.6,3,4,rim];
  for (const end of [short,long,73]) {
    const start = rings.at(-1), steps = Math.ceil((end-start)/.85);
    for (let j=1;j<=steps;j++) rings.push(start+(end-start)*j/steps);
  }
  const limit = bankLimit(rings);
  const edges = [];
  for (const [i,[base,strength,n]] of channels.entries()) {
    const outlet = base === west ? short : base === east ? long : shoreline(base);
    for (const [row,r] of rings.entries()) {
      const mid = course(base,r);
      const lo = i ? (course(channels[i-1][0],r)+mid)*.5 : mid;
      const hi = i+1<channels.length ? (course(channels[i+1][0],r)+mid)*.5 : mid;
      const start = positions.length/3;
      for (let j=lo===mid ? 0 : -n;j<=(hi===mid ? 0 : n);j++) {
        const a = j<0 ? mid+(lo-mid)*(-j/n) : mid+(hi-mid)*(j/n);
        const d = (a-mid)*r;
        const power = strength*(1-smooth((abs(j/n)-.66)/.34));
        const y = limit(row,a,height(a,r,d,power,outlet));
        point(-20+r*sin(a),y,-88+r*cos(a),d,power,r-rim);
      }
      if (i) joins.push(edges[row],start);
      edges[row]=positions.length/3-1;
      if (i===channels.length-1) joins.push(edges[row],row*(channels[0][2]+1));
      if (row) {
        const count = positions.length/3-start;
        stitch(start-count,count-1);
      }
    }
  }
  const center = positions.length/3;
  point(-20,37,-88,0,0,-rim);
  for (let j=0;j<=72;j++) {
    const a = 2*PI*j/72;
    point(-20+3*sin(a),37,-88+3*cos(a),0,0,-rim);
    if (j) indices.push(center,center+j,center+j+1);
  }
}

function foothills({positions,joins,indices,point,stitch}) {
  peaks.forEach(([x,z,h,w,l],i)=>{
    const top = positions.length/3;
    point(x,h,z,0,0,90);
    for (let row=1;row<=15;row++) {
      const t = row/15;
      const start = positions.length/3;
      for (let j=0;j<=40;j++) {
        const a = j*2*PI/40, b = a+i;
        const flank = .17*sin(5*b)+.1*cos(9*b+2*t)+.075*sin(16*b-t*3);
        const radius = t*(1+flank);
        const dx = w*(radius*sin(a)+.12*t*sin(i)), dz = l*radius*cos(a);
        const spine = fault((dx+.36*dz)/19+i,dz/7);
        const spur = fault(dx*.23,dz*.14-i);
        const broken = fault(dx*.61+i,dz*.43);
        const rise = .32*spine+.19*spur+.097*broken-.18*bell(spur*7);
        const terrace = .38*smooth((t-.18-.07*spine)/.17)+.62*t;
        const y = h*(1-terrace+rise*sin(PI*t)) - 2*t;
        point(x+dx,y,z+dz,0,0,90);
        if (row===1 && j) indices.push(top,start+j-1,start+j);
      }
      joins.push(start,start+40);
      if (row>1) stitch(start-41,40);
    }
  });
}

function shadeRavines(THREE,{positions,indices,flows},sunlight,first,last,begin,end) {
  if (first===last) return;
  const bounds = new THREE.Box2(), point = new THREE.Vector2();
  for (let i=first;i<last;i++) bounds.expandByPoint(point.set(positions[3*i],positions[3*i+2]));
  const left = Math.floor(bounds.min.x)-6, back = Math.floor(bounds.min.y)-6;
  const stride = Math.ceil(bounds.max.x)-left+7;
  const heights = new Float32Array(stride*(Math.ceil(bounds.max.y)-back+7)).fill(-12);
  for (let i=begin;i<end;i+=3) {
    const a = indices[i]*3, b = indices[i+1]*3, c = indices[i+2]*3;
    const x = positions[a], z = positions[a+2];
    const bx = positions[b]-x, bz = positions[b+2]-z;
    const cx = positions[c]-x, cz = positions[c+2]-z;
    const inverse = 1/(bx*cz-bz*cx);
    const x0 = Math.ceil(x+min(0,bx,cx)), x1 = x+max(0,bx,cx);
    const z0 = Math.ceil(z+min(0,bz,cz)), z1 = z+max(0,bz,cz);
    for (let j=z0;j<=z1;j++) for (let k=x0;k<=x1;k++) {
      const u = ((k-x)*cz-(j-z)*cx)*inverse;
      const v = ((j-z)*bx-(k-x)*bz)*inverse;
      if (u<0 || v<0 || u+v>1) continue;
      const cell = k-left+(j-back)*stride;
      const y = (1-u-v)*positions[a+1]+u*positions[b+1]+v*positions[c+1];
      heights[cell] = max(heights[cell],y);
    }
  }
  const horizon = heights.slice();
  for (let row=0;row<horizon.length;row+=stride) {
    for (let i=row+stride-2;i>=row;i--) horizon[i] = max(horizon[i],horizon[i+1]-.43);
  }
  const offsets = [1,-1,stride,-stride,stride+1,stride-1,-stride+1,-stride-1];
  for (let i=first;i<last;i++) {
    const x = Math.round(positions[3*i])-left;
    const z = Math.round(positions[3*i+2])-back;
    const cell = x+z*stride;
    const y = positions[3*i+1];
    const occluder = .6*horizon[cell+1]+.2*(horizon[cell+1-stride]+horizon[cell+1+stride]);
    sunlight[i] = Math.round(255*smooth((y+1.22-occluder)/1.43));
    let exposure = 0;
    for (const offset of offsets) {
      const near = heights[cell+offset*2];
      const far = heights[cell+offset*5];
      exposure += max(-1,min(1,(y-max(near,far-1.5))*.5));
    }
    flows[4*i+3] = max(.16,min(1.22,.74+.097*exposure));
  }
}

export function volcanicRelief(THREE,part = 'all') {
  const mesh = terrain();
  if (part!=='foothills') summit(mesh);
  const split = mesh.positions.length/3, boundary = mesh.indices.length;
  if (part!=='summit') foothills(mesh);
  const { positions, flows, indices, joins } = mesh;
  const geometry = new THREE.BufferGeometry();
  const sunlight = new Uint8Array(positions.length/3);
  shadeRavines(THREE,mesh,sunlight,0,split,0,boundary);
  shadeRavines(THREE,mesh,sunlight,split,sunlight.length,boundary,indices.length);
  geometry.setAttribute('sunlight',new THREE.Uint8BufferAttribute(sunlight,1,true));
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('channel',new THREE.Float32BufferAttribute(flows,4));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  const normal = geometry.attributes.normal;
  const a = new THREE.Vector3(), b = new THREE.Vector3();
  for (let i=0;i<joins.length;i+=2) {
    a.fromBufferAttribute(normal,joins[i]);
    b.fromBufferAttribute(normal,joins[i+1]);
    a.add(b).normalize();
    normal.setXYZ(joins[i],a.x,a.y,a.z);
    normal.setXYZ(joins[i+1],a.x,a.y,a.z);
  }
  return geometry;
}
