import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { headlandMaterial, lanternGlow, shade } from './headland-light.js';

const turn = 2*Math.PI;
const basalt = 0, turf = 1, grass = 2, flagstone = 3, masonry = 4, iron = 5, glass = 6, scrub = 7;
const { clamp, lerp, smoothstep } = THREE.MathUtils;

const edgeOnProjectionShare = .1;
const blendPower = 4;
const excessSine = Math.sin(Math.atan((edgeOnProjectionShare/(1-edgeOnProjectionShare)/2)**(1/blendPower)));

function gather(values, sources) {
  const out = new Float32Array(sources.length*3);
  for (let i=0; i<sources.length; i++) out.set(values.subarray(sources[i]*3,sources[i]*3+3),i*3);
  return out;
}

function sharesEdge(index, p, q, vertex) {
  for (let i=p; i<p+3; i++) {
    const other = index[i];
    if (other!==vertex && (other===index[q] || other===index[q+1] || other===index[q+2])) return true;
  }
  return false;
}

function creaseGroups(position, normal, finish, index) {
  const corners = index.length, count = position.length/3;
  const facets = new Float64Array(corners), areas = new Float64Array(corners/3);
  for (let t=0; t<corners; t+=3) {
    const a=index[t]*3, b=index[t+1]*3, c=index[t+2]*3;
    const ux=position[b]-position[a], uy=position[b+1]-position[a+1], uz=position[b+2]-position[a+2];
    const vx=position[c]-position[a], vy=position[c+1]-position[a+1], vz=position[c+2]-position[a+2];
    const x=uy*vz-uz*vy, y=uz*vx-ux*vz, z=ux*vy-uy*vx, length=Math.hypot(x,y,z);
    if (length) facets.set([x/length,y/length,z/length],t);
    areas[t/3]=length;
  }
  const granite = t=>finish[index[t]*3]<.5 || finish[index[t+1]*3]<.5 || finish[index[t+2]*3]<.5;
  const grained = t=>granite(t) && (facets[t]!==0 || facets[t+1]!==0 || facets[t+2]!==0);
  const serves = (x,y,z,t)=>{
    const length = Math.hypot(x,y,z);
    return facets[t]*x+facets[t+1]*y+facets[t+2]*z>0
      && Math.max(Math.abs(x)/length-Math.abs(facets[t]),Math.abs(y)/length-Math.abs(facets[t+1]),Math.abs(z)/length-Math.abs(facets[t+2]))<=excessSine;
  };
  const start = new Uint32Array(count+1), fan = new Uint32Array(corners);
  for (let k=0; k<corners; k++) start[index[k]+1]++;
  for (let v=0; v<count; v++) start[v+1]+=start[v];
  const fill = start.slice(0,count);
  for (let k=0; k<corners; k++) fan[fill[index[k]]++]=k;
  const sources = Array.from({length:count},(_,v)=>v), axes = Array.from(normal), remap = new Uint32Array(index);
  const parent = [], faces = [], members = [], sums = [], copy = new Map();
  const root = i=>{ while (parent[i]!==i) i=parent[i]=parent[parent[i]]; return i; };
  let kept;
  function merge(i, j) {
    const a = root(i), b = root(j);
    if (a===b || a===kept || b===kept) return;
    const sum = sums[a].map((x,k)=>x+sums[b][k]);
    const inside = t=>serves(sum[0],sum[1],sum[2],t);
    if (!members[a].every(inside) || !members[b].every(inside)) return;
    parent[a]=b;
    sums[b]=sum;
    members[b]=members[b].concat(members[a]);
  }
  for (let v=0; v<count; v++) {
    const from = start[v], size = start[v+1]-from;
    faces.length = 0;
    for (let i=0; i<size; i++) faces.push(fan[from+i]-fan[from+i]%3);
    const inside = faces.map(t=>grained(t) && serves(normal[v*3],normal[v*3+1],normal[v*3+2],t));
    if (faces.every((t,i)=>inside[i] || !grained(t))) continue;
    kept = inside.indexOf(true);
    for (let i=0; i<size; i++) {
      const t = faces[i];
      parent[i]=inside[i] ? kept : i;
      members[i]=[t];
      sums[i]=[facets[t]*areas[t/3],facets[t+1]*areas[t/3],facets[t+2]*areas[t/3]];
    }
    for (let i=0; i<size; i++) {
      if (!grained(faces[i])) continue;
      const reached = new Set([i]), open = [i];
      while (open.length) {
        const at = open.pop();
        for (let j=0; j<size; j++) {
          if (reached.has(j) || !sharesEdge(index,faces[at],faces[j],v)) continue;
          reached.add(j);
          if (!grained(faces[j])) open.push(j);
          else merge(i,j);
        }
      }
    }
    const anchor = kept>=0 ? kept : faces.findIndex(grained);
    copy.clear();
    const group = i=>root(grained(faces[i]) || anchor<0 ? i : anchor);
    if (kept>=0) copy.set(kept,v);
    for (let i=0; i<size; i++) {
      if (!copy.has(group(i))) copy.set(group(i),copy.size ? sources.push(v)-1 : v);
      remap[fan[from+i]]=copy.get(group(i));
    }
    for (const [key,id] of copy) {
      if (key===kept) continue;
      const sum = sums[key], length = Math.hypot(...sum);
      for (let k=0; k<3; k++) axes[id*3+k] = length ? sum[k]/length : normal[v*3+k];
    }
  }
  return { sources, axes:new Float32Array(axes), index:remap };
}

function batch() {
  const positions = [], surfaces = [], indices = [];
  function vertex(p, kind, shade, tint) {
    positions.push(...p);
    surfaces.push(kind,shade,tint);
    return positions.length/3-1;
  }
  function join(a,b) {
    for (let i=0; i<a.length; i++) {
      const j=(i+1)%a.length;
      indices.push(a[i],a[j],b[j],a[i],b[j],b[i]);
    }
  }
  function cap(row) {
    for (let i=2; i<row.length; i++) indices.push(row[0],row[i-1],row[i]);
  }
  function geometry() {
    const smooth=new THREE.BufferGeometry();
    smooth.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    smooth.setIndex(indices);
    smooth.computeVertexNormals();
    const position=smooth.attributes.position.array, normal=smooth.attributes.normal.array;
    const finish=new Float32Array(surfaces);
    const { sources, axes, index }=creaseGroups(position,normal,finish,smooth.index.array);
    const geo=new THREE.BufferGeometry();
    geo.setAttribute('position',new THREE.BufferAttribute(gather(position,sources),3));
    geo.setAttribute('finish',new THREE.BufferAttribute(gather(finish,sources),3));
    geo.setAttribute('normal',new THREE.BufferAttribute(gather(normal,sources),3));
    geo.setAttribute('grainAxis',new THREE.BufferAttribute(axes,3));
    geo.setIndex(new THREE.BufferAttribute(sources.length>65535 ? new Uint32Array(index) : new Uint16Array(index),1));
    return geo;
  }
  return { positions, surfaces, indices, vertex, join, cap, geometry };
}

const openCoast = { key:'headland', west:[-19,-13], reach:0, corner:0 };
const clockCove = { key:'headland-dial', west:[-19,-13], reach:Infinity, corner:0 };
const weekCove = { key:'headland-week', west:[-40,-39], reach:2.2, corner:2.2 };
const coasts = { dial:clockCove, map:weekCove, city:weekCove };

function setBack({ west, reach, corner }, x, y, z) {
  const bay=smoothstep(x,...west)*(1-smoothstep(x,1,6));
  const shore=.92+2.65*(1-smoothstep(y,1,7));
  const front=Math.min(reach,.70*bay*Math.max(0,z+shore));
  return Math.max(front,corner*(1-smoothstep(x,-23.4,-21))*smoothstep(z,-12,-5));
}

const rim = [
  [-22.3,-4.2],[-21.8,-2.4],[-20.6,-2.04],[-18,-1.84],[-15,-.93],
  [-11,-1.16],[-8,-2.04],[-5.6,-2.24],[-2.5,-2.22],[.3,-3.25],
  [1.6,-5.1],[2.4,-8.2],[1.66,-10.5],[.83,-13.46],[-3.6,-15],
  [-7,-15.8],[-11.4,-15.34],[-15.5,-14.8],[-18.8,-13.3],[-21.9,-11.7],[-22.6,-8],
];

function shelf(buffer,random) {
  const shore=[], crown=[];
  const center=buffer.vertex([-11,7,-9],turf,1,.5);
  for (const [i,[x,z]] of rim.entries()) {
    const [u,v]=rim[(i+1)%rim.length];
    const n=Math.ceil(Math.hypot(x-u,z-v)/.76);
    for (let j=0; j<n; j++) {
      const a=lerp(x,u,j/n), b=lerp(z,v,j/n);
      const radius=(.82+.1*random())/Math.hypot((a+9)/20,(b+10)/12);
      const dx=(a+9)*(radius-1), dz=(b+10)*(radius-1);
      const row=[buffer.vertex([a,7,b],basalt,.87,random())];
      crown.push(buffer.vertex([a,7,b],turf,.85+.15*random(),random()));
      for (const [r,y] of [[.1,6.1],[.32,4.4],[.6,2.1],[1,-.86]]) {
        const f=r+random()*.09;
        row.push(buffer.vertex([a+dx*f,y-.56*random(),b+dz*f],basalt,.31+.25*random(),random()));
      }
      shore.push(row);
    }
  }
  for (let i=0; i<shore.length; i++) {
    const j=(i+1)%shore.length;
    buffer.indices.push(center,crown[i],crown[j]);
    const a=shore[i], b=shore[j];
    for (let k=1; k<a.length; k++) buffer.indices.push(a[k-1],a[k],b[k],a[k-1],b[k],b[k-1]);
  }
}

function outcrops(buffer,random,plant) {
  function rock(x,z,w,d,h,lean,yaw,detail) {
    const c=Math.cos(yaw), s=Math.sin(yaw);
    const hue=random(), tilt=.17+.22*random(), fault=.36+random()*.29;
    const dip=(random()-.5)*.38, rake=(random()-.5)*.5;
    const bevel=.47+.44*random();
    const bands=detail===2 ? [
      [0,1.12,.4],[fault-.13,1.02,.81],[fault-.024,1.01,.99],[fault,.84,.28],
      [fault+.036,1.03,.68],[.89,.96,.97],[1,bevel,1.18],
    ] : detail===1 ? [[0,1.12,.46],[.51,1,.82],[.86,.91,1],[1,bevel,1.09]]
      : [[0,1.14,.49],[.73,.92,.9],[1,bevel,1.06]];
    const rows=bands.map(()=>[]);
    const split=.34+random()*.75;
    const angles=detail===2 ?
      [0,split-.16,split,split+.14,1.49,1.98,2.11,2.24,2.87,3.45,4.16,4.78,5.66,6.06] :
      detail===1 ? [0,.65,1.28,1.91,2.61,3.18,4.38,5.39,5.99] : [0,1.11,1.89,3.04,4.06,5.31];
    for (const [i,angle] of angles.entries()) {
      const a=angle+random()*.073;
      const u=Math.cos(a), v=Math.sin(a);
      const splitFace=detail===2 && (i===2 || i===6);
      const radius=(.83+.24*random())/(u**4+v**4)**.25;
      const crest=.091*random()+tilt*(1-u)*.72+.066*(1+v);
      const cut=(h+.65)*Math.min(.44,crest*Math.min(1,w*2/h));
      const offset=.095*u+.041*v+.06*(random()-.5);
      bands.forEach(([level,r,ambient],j)=>{
        const t=level+(level>0 && level<.8 ? offset : 0);
        const crack=splitFace ? .44+.32*random() : 1;
        const scale=radius*r*crack*(.88+.24*random());
        const dx=u*w*scale, dz=v*d*scale;
        const px=x+c*dx-s*dz-lean*(1-t)+dip*w*t*(1-t);
        const pz=z+s*dx+c*dz+rake*d*t*(1-t);
        const y=lerp(-.65,h-cut,t);
        rows[j].push(buffer.vertex([px,y,pz],basalt,ambient*(splitFace ? .33 : 1),hue));
      });
    }
    for (let j=1; j<rows.length; j++) buffer.join(rows[j-1],rows[j]);
    const top=buffer.vertex([x,h,z],basalt,1.07,hue);
    const edge=rows.at(-1);
    for (let i=0; i<edge.length; i++) buffer.indices.push(top,edge[i],edge[(i+1)%edge.length]);
  }
  for (const ridge of [
    [-28.35,-7.3,1.22,1.42,5.97,.21,-.18],[-26.86,-8.7,1.31,2.73,8.63,1.67,.12],
    [-25.71,-10.1,1.28,2.02,10.12,2.28,-.19],[-24.82,-10.75,1.52,2.57,11.66,2.75,.16],
    [-23.16,-11.4,1.83,2.26,12.33,3.34,.23],[-21.01,-13.71,1.54,2.27,14.43,2.32,-.23],
    [-19.47,-14.27,1.08,1.64,13.61,2.52,.29],[-18.16,-14.81,1.36,1.43,12.04,1.2,.14],
    [-16.5,-16,1.76,2.14,9.83,1.55,.31],[-22.42,-8.73,1.38,1.86,11.47,3.6,.2],
    [-24.05,-7.69,1.18,1.61,10.25,3.14,-.11],[-25.99,-6.52,1.13,1.57,8.04,2.3,.27],
    [-23.04,-6.31,1.31,1.32,8.97,3.42,.42],[-26.34,-4.91,1.39,1.31,6.83,2.76,.18],
    [-20.84,-1.23,1.53,1.12,5.37,-.21,-.27],[-18.71,-1.32,2.23,1.47,6.58,-1.18,-.19],
    [-16.16,-.94,2.71,1.93,5.31,-1.51,.18],[-13.16,-.62,1.85,1.41,4.2,.72,-.41],
    [-10.18,-.87,2.21,1.62,6.98,-1.04,-.18],[-8.61,-1.07,1.19,1.48,5.61,-1.51,.17],
    [-6.13,-1.96,2.01,1.66,5.17,-1.67,.32],[-3.96,-1.93,2.34,1.77,6.92,-1.69,-.25],
    [-1.81,-2.17,1.7,1.71,6.18,-1.6,.31],[.48,-3.32,1.88,1.81,6.87,-2.23,-.16],
    [1.97,-5.59,1.85,2.26,6.56,-2.03,.2],[3.31,-7.1,2.08,2.27,6.81,-2.19,-.29],
    [4.41,-4.7,2.38,2,4.47,-1.47,.31],[6.82,-6.01,1.44,1.57,5.32,-1.26,-.17],
    [8.23,-7.84,1.14,1.89,3.66,-1.73,.4],[9.11,-5.04,1.27,1.28,2.42,-1.05,.24],
    [10.48,-6.03,1.02,1.21,2.35,-.64,-.18],[11.8,-6.67,.72,.91,1.48,-.39,.23],
  ]) rock(...ridge,2);
  for (const bench of [
    [-27.37,-3.47,1.17,1.02,5.47,1.41],[-26.38,-2.54,1.19,1.02,4.58,1.88],
    [-24.82,-3.98,1.81,1.16,6.78,2.41],[-22.7,-4.52,1.35,1.13,6.95,1.76],
    [-22.27,-1.08,1.41,1.16,4.71,-.5],[-23.49,-.54,1.13,1.01,3.43,.22],
    [-20.64,-.26,1.43,.96,3.56,-1.24],[-19.18,-.32,1.45,.92,2.6,-.19],
    [-17.64,.04,2.29,1.37,3.24,-1.56],[-15.03,.47,1.32,1.16,2.88,-1.41],
    [-11.85,.4,1.67,1.21,3.18,1.51],[-9.17,.81,1.64,1.13,2.29,-.83],
    [-6.81,.1,1.69,1.37,4.06,-1.9],[-5.38,.37,1.49,1.15,2.22,-1.29],
    [-2.85,-.23,1.66,1.17,4.89,-1.31],[-.89,-.54,1.84,1.23,2.66,-1.01],
    [1.18,-1.29,1.78,1.28,4.52,-1.36],[2.74,-2.57,1.37,1.31,5.26,-1.32],
    [4.93,-2.19,1.86,1.43,3.08,-1.65],[6.39,-3.51,1.26,1.38,4.06,-1.02],
    [8.43,-3.21,1.24,1.34,2.28,-.49],[9.98,-4.18,.72,.87,1.68,-.76],
  ]) rock(...bench,random()*.88-.44,2);
  for (let i=0;i<31;i++) {
    const a=(i+.43*random())*3.25/31-.06;
    const x=-10+15.84*Math.cos(a), z=-10-7.85*Math.sin(a);
    rock(x,z,1.24+random()*.91,1.27+random()*.53,3.41+3.32*random(),-1.26*Math.cos(a),.26-a,1);
  }
  for (let i=0;i<85;i++) {
    const a=(i+random())*turn/85;
    const r=.82+.11*random();
    const x=-9+19.8*r*Math.cos(a), z=-10+11.42*r*Math.sin(a);
    if (x< -18 && z> -4.6) continue;
    const h=.58+(.95-r)*11+1.53*random();
    rock(x,z,.55+random()*.82,.53+random()*.63,h,-.82*Math.cos(a),a+random()*.42,1);
  }
  for (let i=0;i<124;i++) {
    const a=(i+random())*turn/124;
    const x=-9+(18.34+1.91*random())*Math.cos(a);
    const z=-10+((a>Math.PI ? 9.62 : 10.33)+1.31*random())*Math.sin(a);
    if (x< -19 && z> -3.45) continue;
    const w=.23+random()**2*.79;
    rock(x,z,w,w*.66,w*(.5+1.21*random()),w*Math.cos(a)*-.31,random()*turn,0);
  }
  for (let i=0;i<32;i++) {
    const a=i/31*2.68+.44, w=.32+random()*.47;
    rock(-22.59+4.43*Math.cos(a),-1.16+2.71*Math.sin(a),w,w*.71,.24+random()*.35,0,a,0);
  }
  for (const [x,y,z] of [[-24.82,11.66,-10.75],[-25.99,8.04,-6.52],[-23.04,8.97,-6.31],
    [-18.71,6.58,-1.32],[-13.16,4.2,-.62],[-3.96,6.92,-1.93],[1.97,6.56,-5.59]]) {
    plant(x,y,z,.54);
  }
}

function pinnacles(buffer,random,plant) {
  const section=[
    [1,.08],[.74,.68],[.23,.96],[.08,.62],[-.04,.93],[-.66,.82],
    [-1,.32],[-.85,-.43],[-.23,-1],[.61,-.71],
  ];
  function blade(x,z,w,d,h,lean,tilt) {
    const hue=random(), fault=.36+.29*random();
    const ribs=section.map(([u,v])=>[u,v,.82+.28*random(),.13*u+.07*v+.05*random()]);
    let last;
    for (const [t,r,shade] of [[0,1.63,.34],[fault,1.2,.79],[fault+.025,1,.29],
      [fault+.056,1.18,.73],[.89,.94,.95],[1,.7,1.18]]) {
      const row=ribs.map(([u,v,width,cut],i)=>{
        const level=t>0 && t<.8 ? t+cut : t;
        const size=r*width*(.92+.14*random());
        const px=x+u*w*size-lean*(1-level);
        const pz=z+v*d*size+.41*(1-level);
        const y=lerp(-.69,h-(1+u*tilt+v*.27)*w*.39,level);
        return buffer.vertex([px,y,pz],basalt,shade*(i===3 ? .29 : 1),hue);
      });
      if (last) buffer.join(last,row);
      last=row;
    }
    const apex=buffer.vertex([x,h,z],basalt,1.17,hue);
    for (let i=0;i<last.length;i++) buffer.indices.push(apex,last[i],last[(i+1)%last.length]);
  }
  for (const tooth of [
    [-29.53,-2.28,.61,.87,6.44,-.92,.67],[-29.87,-2.22,.41,.61,4.38,-.68,.35],
    [-28.67,-3.55,.73,1.04,4.38,.57,-.56],[-28.14,-4.84,.86,1.15,8.08,1.07,-.75],
    [-26.83,-5.22,.97,1.19,10.18,1.94,-.56],[-25.68,-5.32,.71,1.08,9.68,2.23,.83],
    [-25.04,-6.36,1.25,1.19,12.00,2.84,-.63],[-23.83,-5.65,1.06,.86,11.65,2.82,.74],
    [-22.41,-7.34,1.05,1.28,12.88,-.74,.78],[-22.02,-9.32,.63,.83,13.62,-.85,.84],
    [-20.63,-12.61,.77,1.11,14.31,-1.65,.81],[-19.19,-13.33,.62,.67,13.5,-1.51,.63],
  ]) blade(...tooth);
  for (const [x,y,z,r] of [[-26.83,10.18,-5.22,.58],[-25.04,12,-6.36,.39],
    [-23.83,11.65,-5.65,.77],[-22.41,12.88,-7.34,.96],[-28.14,8.08,-4.84,.47]]) plant(x,y,z,r);
}

function scree(buffer,random) {
  const outline=[[1,.4],[.19,1],[-.66,.67],[-1,-.07],[-.54,-.91],[.68,-.69]];
  function shard(x,z,w,h,yaw) {
    const c=Math.cos(yaw), s=Math.sin(yaw);
    const tint=random(), dip=random()-.5;
    const foot=[], shoulder=[], top=[];
    for (const [u,v] of outline) {
      const radius=w*(.74+random()*.34);
      const dx=radius*(c*u-.61*s*v), dz=radius*(s*u+.61*c*v);
      const y=h*(.73+dip*u*.48-.19*v+.11*random());
      foot.push(buffer.vertex([x+dx*.91,-.49,z+dz*.91],basalt,.23,tint));
      const breakHeight=y-h*(.11+.24*random());
      if (w>.68) shoulder.push(buffer.vertex([x+dx,breakHeight,z+dz],basalt,.66,tint));
      top.push(buffer.vertex([x+dx*.76+.12*w,y,z+dz*.76],basalt,1.15,tint));
    }
    if (shoulder.length) {
      buffer.join(foot,shoulder);
      buffer.join(shoulder,top);
    } else buffer.join(foot,top);
    buffer.cap(top);
  }
  for (const [x,z,w,h,yaw] of [
    [-29.37,-1.11,1.07,1.96,-.61],[-28.36,-1.36,1.36,2.59,.24],[-27.86,-.86,.86,1.27,-.75],
    [-17.52,1.02,1.56,2.58,.28],[-15.48,1.37,1.29,2.11,-.33],[-14.16,1.13,1.01,1.51,.78],
    [-13.52,.95,1.59,2.71,-.42],[-12.24,1.39,1.11,1.32,-.87],[-10.58,1.26,1.52,1.77,.27],
    [-7.89,1.21,1.91,1.52,-.3],[-6.94,1.06,1.43,2.41,-.15],[-5.34,.94,1.82,1.74,.69],
    [-2.22,.79,1.76,2.24,-.53],[.44,.34,1.71,1.63,-.41],[2.62,-.76,1.65,2.86,.56],
    [4.16,-.98,1.87,1.96,-.26],[6.34,-1.78,1.67,2.62,-1.15],[7.42,-2.16,1.54,1.55,-.22],
    [8.96,-2.56,1.34,1.16,-.47],[10.38,-3.77,1.17,1.76,-.81],
  ]) {
    shard(x,z,w,h,yaw);
    for (const side of [-1,1]) {
      const size=w*(.21+.26*random());
      shard(x+side*.53*w,z+.38*w,size,h*(.24+.45*random()),yaw+random()*2);
    }
  }
}

function tussocks(buffer,random) {
  return (x,y,z,size)=>{
    const count=9+Math.floor(9*random());
    const tint=random();
    for (let i=0; i<count; i++) {
      const a=turn*random(), l=size*(.48+.63*random());
      const s=Math.sin(a), c=Math.cos(a);
      const w=l*(.033+.048*random()), spread=l*(.27+.66*random());
      const blade=(r,h,side,light)=>buffer.vertex(
        [x+c*r*spread-s*w*side+.23*h*l,y-.052+h*l,z+s*r*spread+c*w*side],grass,light,tint);
      const base=blade(.02,0,0,.19);
      const left=blade(.33,.54,1,.72), right=blade(.33,.54,-1,.72);
      const tip=blade(1,1-.47*spread/l,0,1.34);
      buffer.indices.push(base,left,right,left,tip,right);
    }
  };
}

function shrubs(buffer,random) {
  function clump(x,y,z,r) {
    const tint=random();
    const bottom=buffer.vertex([x,y-r*.85,z],scrub,.23,tint);
    const crown=buffer.vertex([x+r*.21,y+r*.76,z],scrub,1.08,tint);
    const ring=[];
    for (let i=0;i<9;i++) {
      const a=turn*i/9, d=r*(.71+random()*.56);
      const u=Math.cos(a), v=Math.sin(a);
      const px=x+u*d, py=y+r*(random()-.43), pz=z+v*d*.81;
      ring.push(buffer.vertex([px,py,pz],scrub,.65+.32*random(),tint));
      for (let j=0;j<3;j++) {
        const q=r*(.18+random()*.39);
        const bx=lerp(px,x,random()*.47), bz=lerp(pz,z,random()*.47);
        const base=buffer.vertex([bx,py-q*.61,bz],scrub,.47,tint);
        const tip=buffer.vertex([bx+q*(u+.51),py+q,bz+v*q],scrub,1.21,random());
        const side=buffer.vertex([bx+q*v,py+q*.45,bz-q*u],scrub,.94,tint);
        buffer.indices.push(base,tip,side);
      }
    }
    for (const [i,a] of ring.entries()) {
      const b=ring[(i+1)%ring.length];
      buffer.indices.push(bottom,a,b,crown,b,a);
    }
  }
  function bush(x,y,z,r) {
    clump(x,y,z,r);
    for (let i=0;i<6;i++) {
      const a=turn*i/6;
      clump(x+r*(Math.cos(a)*.84+.21),y+r*(.1+.54*random()),z+r*Math.sin(a)*.72,r*(.49+.36*random()));
    }
  }
  bush(-22.41,12.92,-7.34,.83);
  bush(-23.83,11.66,-5.65,.55);
  bush(-23.16,12.43,-11.4,1.01);
  bush(-22.46,12.13,-10.37,.83);
  bush(-24.71,11.7,-10.53,.58);
  bush(-25.87,8.09,-6.52,.56);
  bush(-23.18,6.86,-5.51,.57);
  bush(-18.71,6.58,-1.32,.73);
  bush(-16.16,5.31,-.94,.79);
}

function trail(buffer,random,coast) {
  const lamps=[];
  function rod(a,b,r,top=r,kind=iron,n=5) {
    const axis=b.clone().sub(a).normalize();
    const u=new THREE.Vector3(0,0,1);
    if (Math.abs(axis.z)>.9) u.set(1,0,0);
    u.cross(axis).normalize();
    const v=new THREE.Vector3().crossVectors(axis,u);
    function ring(center,radius) {
      return Array.from({length:n},(_,i)=>{
        const angle=turn*i/n;
        const p=center.clone().addScaledVector(u,radius*Math.cos(angle)).addScaledVector(v,radius*Math.sin(angle));
        return buffer.vertex(p.toArray(),kind,1,.5);
      });
    }
    const start=ring(a,r), end=ring(b,top);
    buffer.join(start,end);
    if (kind===glass || r>.065) {
      buffer.cap(start);
      buffer.cap(end);
    }
  }
  const up=(point,h)=>new THREE.Vector3(point.x,point.y+h,point.z);
  function lamp(p) {
    for (const [low,high,radius,width,kind] of [
      [0,.28,.103,.074,iron],[.26,1.46,.063,.042,iron],[1.44,1.55,.064,.193,iron],
      [1.55,1.95,.136,.182,glass],[1.95,2.02,.229,.203,iron],[2.02,2.21,.202,.025,iron],
    ]) rod(up(p,low),up(p,high),radius,width,kind,8);
    for (const [x,z] of [[1,1],[1,-1],[-1,1],[-1,-1]]) {
      rod(up(p,1.54).add(new THREE.Vector3(x*.1,0,z*.1)),up(p,1.96).add(new THREE.Vector3(x*.13,0,z*.13)),.016);
    }
    return up(p,1.74);
  }
  function lookout() {
    const edge=[
      [.65335,-8.10193],[2.13,-7.06],[3.76,-6.69],[5.42,-6.73],
      [5.38,-8.54],[3.74,-8.61],[2.14,-8.99],[.51,-9.73],[-.9627,-8.52457],
    ];
    const row=(y,scale,kind,shade)=>edge.map(([x,z])=>
      buffer.vertex([lerp(2.3,x,scale),y,lerp(-8.2,z,scale)],kind,shade,.57));
    const footing=row(3.78,.82,masonry,.34), wall=row(6.83,.96,masonry,.82);
    buffer.join(footing,wall);
    const sill=row(6.78,1,flagstone,.45), lip=row(7.09,1.031,flagstone,.93);
    const deck=row(7.15,1.017,flagstone,1.14);
    buffer.join(row(6.71,.94,flagstone,.35),sill);
    buffer.join(sill,lip);
    buffer.join(lip,deck);
    for (let i=0;i<3;i++) {
      const j=edge.length-2-i;
      buffer.indices.push(deck[i],deck[i+1],deck[j],deck[i],deck[j],deck[j+1]);
    }
    buffer.indices.push(deck[3],deck[4],deck[5]);
    const posts=edge.map(([x,z])=>new THREE.Vector3(x,7,z));
    for (let i=1;i<posts.length;i++) {
      const post=posts[i];
      rod(up(post,.13),up(post,1.28),.059);
      rod(up(post,.12),up(post,.32),.105,.082);
      rod(up(post,1.16),up(post,1.31),.092);
      for (const h of [.512,.829,1.216]) rod(up(posts[i-1],h),up(post,h),h>1 ? .067 : .043);
    }
    return lamp(up(posts[1],.82));
  }
  const path=new THREE.CatmullRomCurve3([
    [-20.006,-4.1276],[-21.13,-4.11],[-22.07,-3.39],[-22.9,-2.43],[-24.19,-1.68],
    [-25.14,-.78],[-25.03,.58],[-23.92,1.51],[-21.8,1.8],[-20.13,1.72],
  ].map(([x,z])=>new THREE.Vector3(x,0,z-setBack(coast,x,0,z))));
  const rows=Array.from({length:41},(_,i)=>{
    const p=path.getPointAt(i/40), t=path.getTangentAt(i/40);
    if (i===0) t.set(-.244,0,-.06).normalize();
    const y=7.035-.203*clamp(i-8,0,31);
    return [-.8352,.8352].map(side=>new THREE.Vector3(p.x-side*t.z,y,p.z+side*t.x));
  });
  for (let i=1; i<rows.length; i++) {
    const [l,r]=rows[i-1], [a,b]=rows[i];
    const slab=[l,r,b,a];
    const shade=random();
    function frame(y,inset,kind,light) {
      return slab.map((p,k)=>{
        const other=kind===masonry ? slab[k^1] : slab[(k+2)%4];
        return buffer.vertex([lerp(p.x,other.x,inset),y,lerp(p.z,other.z,inset)],kind,light,shade);
      });
    }
    const foot=frame(-.8,.054,masonry,.49), sill=frame(l.y-.14,.054,masonry,.89);
    buffer.join(foot,sill);
    const base=frame(l.y-.19,0,flagstone,.44);
    const lip=frame(l.y-.025,0,flagstone,1.18);
    const top=frame(l.y,.026,flagstone,1);
    buffer.join(base,lip);
    buffer.join(lip,top);
    buffer.cap(top);
  }
  for (const side of [0,1]) {
    const posts=rows.filter((_,i)=>i%4===0).map((row,i)=>row[side].clone().lerp(row[1-side],i===0 ? 0 : .065));
    for (let i=1; i<posts.length; i++) {
      const p=posts[i];
      rod(up(p,-.09),up(p,1.04),.048);
      rod(up(p,.96),up(p,1.06),.071);
      if (side===1 && (i===3 || i===7)) lamps.push(lamp(p));
      for (const [h,landing] of [[.41,.477],[.69,.794],[1,1.181]]) {
        rod(up(posts[i-1],i===1 ? landing : h),up(p,h),h===1 ? .052 : .034);
      }
    }
  }
  return {lamps,lookout:lookout()};
}

function coastline(coast) {
  let seed=319406;
  const random=()=>((seed=Math.imul(seed,1664525)+1013904223>>>0)/4294967296);
  const island=batch(), foliage=batch(), steps=batch();
  const plant=tussocks(foliage,random);
  shelf(island,random);
  outcrops(island,random,plant);
  for (const [i,[x,z]] of rim.entries()) {
    const [u,v]=rim[(i+1)%rim.length];
    for (let j=0; j<6; j++) {
      const t=random();
      const a=lerp(lerp(x,u,t),-10,.009+random()*.029);
      const b=lerp(lerp(z,v,t),-9,.012+random()*.044);
      if ((a< -18.85 && b> -4.7) || (a< -10 && b> -2.5)) continue;
      plant(a,7,b,.24+random()*.46);
    }
  }
  pinnacles(island,random,plant);
  shrubs(foliage,random);
  const lights=trail(steps,random,coast);
  scree(island,random);
  for (const { positions } of [island, foliage]) {
    for (let k=0;k<positions.length;k+=3) {
      positions[k+2]-=setBack(coast,positions[k],positions[k+1],positions[k+2]);
    }
  }
  const noise=new Uint8Array(32**3*4);
  for (let i=0; i<noise.length; i++) noise[i]=random()*256;
  const halos=batch();
  for (const lamp of [...lights.lamps,lights.lookout]) {
    const quad=[[-1,-1],[1,-1],[1,1],[-1,1]].map(([u,v])=>
      halos.vertex([lamp.x+u,lamp.y+v,lamp.z],glass,u,v));
    halos.cap(quad);
  }
  return {
    rock:island.geometry(), grass:foliage.geometry(), steps:steps.geometry(), halos:halos.geometry(),
    shadeMap:shade([island,steps,foliage]), noise,
    lamps:new Float32Array([...lights.lamps,lights.lookout].flatMap(lamp=>lamp.toArray())),
  };
}

export function headland(kit,light) {
  const coast=coasts[kit.exhibit?.heatView] ?? openCoast;
  const part=scenerySet(coast.key,()=>coastline(coast));
  const positions=part('lamps');
  const lamps=[];
  for (let i=0;i<positions.length;i+=3) lamps.push(new THREE.Vector3().fromArray(positions,i));
  const lookout=lamps.pop();
  const material=headlandMaterial(kit,light,{lamps,lookout},part('shadeMap'),part('noise'));
  function attach(key,name,finish=material) {
    const mesh=new THREE.Mesh(part(key),finish);
    mesh.name=name;
    mesh.userData.crosses=finish===material;
    mesh.userData.light=mesh.userData.unlit=true;
    mesh.raycast=()=>{};
    kit.root.add(mesh);
  }
  attach('rock','Weathered headland');
  attach('grass','Sea grass');
  attach('steps','Keeper trail');
  attach('halos','Lantern halos',lanternGlow(light));
}
