import { optionalScenery } from './scenery.js';

const benches = [
  [
    [-39,17,21,1.2],[-35,16,20.7,1.8],[-31,16.5,21.8,2.3],[-29,18,23.4,2.6],
    [-25,19.8,24.2,2.75],[-22,20,23.5,2.22],[-20.5,20.1,22,1.25],[-18.5,19,21.5,1.7],
    [-16,18.8,21,1],[-15.4,17,19,0.51],
  ],[
    [-15.7,17.6,20,1.1],[-13.5,16.7,21.3,1.8],[-10,16.6,21.3,2.16],[-6,18,20,0.9],
    [-4,18,21,0.64],[-1,18.7,22.1,1.3],[2,20,23.1,2.6],[6,21.8,23.5,0.9],
  ],[
    [10,19,24.1,1.6],[13,17.7,23.5,2.55],[19,16.5,21.8,2.2],[22,17,20,0.94],
    [25.7,17,19.9,1.12],[29,16,20.5,1.39],[34,16,22.5,2.4],[37,17.2,21,1.5],
  ],[
    [-64,19.4,25,2.7],[-59,20.3,28,6.7],[-56,20.9,28.3,6.4],[-55,20.3,31,5.4],
    [-50,18.3,26,4.6],[-47,19.2,28.5,4.4],[-45,19.5,30,3.7],[-41,23,27,2.3],
  ],[
    [-45,32,36,2.1],[-41,29,38,5.6],[-38,28,34,5.2],[-36,27,33,5.5],
    [-32,26,33,5.5],[-31,27,32,4.8],[-29,26,34,5.7],[-24,27,35,6.2],
    [-23,31,36,5.7],[-19,33,37,5.3],[-16,34,36,3.4],
  ],[
    [-20,24,30,1.7],[-17,22,33,5.55],[-13,28,34,6.1],[-9,29,33.2,5.9],
    [-8,27,31,4.2],[-6,27,33,5.8],[-3,25,32.7,5.8],[1,24,31.4,4.7],
    [4,24,29,3.8],[5,26,28,2.2],
  ],[
    [4.8,28,32,2.3],[7,28.1,36.2,6.6],[11,26.4,35.4,6.8],[12.8,26,33.3,5.6],
    [16,24.5,31,5],[19,25,29,4.24],[23,26,29,3.47],[26,26,28,1.6],
  ],[
    [25,23,26,1.5],[28,23.2,28.3,3.6],[33,22.3,27.5,3.9],[36,21,28,4.1],
    [39,24,27,2.5],[43,25,29,4.2],[48,22,30,4.9],[51,23,27,2.8],
  ],[
    [-39,37,43,2.9],[-33,35,44,7.9],[-26,37.4,43,7],[-23,36.7,42.4,6.5],
    [-18,37.5,43,6.9],[-15,37.6,41.6,5.7],[-12,36,42,3.7],[-9,38,42,2.4],
    [-5,37,41,3.5],
  ],[
    [-31,46.4,50.3,1.9],[-21,43,54,9.4],[-16,42,55,9.6],[-13,43.7,51,6.8],
    [-9,42,49,8.9],[-6,41.6,46,7.2],[-4,41,44,2.7],
  ],[
    [-5.4,36.4,41,3.4],[-7,35.4,40,5.5],[-3,36.2,43,8.6],[1,37.6,41.2,6.3],
    [3.4,38,44,5.8],[7,40.6,46,4.6],[11,42,45,2.4],[13.5,39,48,4.7],
    [16,37,46,7.7],[20,34,47,8.9],[23.6,31.4,50,7.3],[26.4,31,40,6.2],
    [31,29.6,35,5.6],[36,31,34,1.6],
  ],[
    [-34,-40,-35,2.4],[-30,-42,-33,5.4],[-26,-40,-30,4.6],[-24,-39,-31,3.5],
    [-21,-38,-32,4.8],[-16,-36,-33,2.3],
  ],
];

export function escarpments(point,indices,ceiling) {
  for (const bank of benches) {
    let last;
    for (const [x,rear,face,peak] of bank) {
      const crown=Math.min(peak*(.9+.09*Math.sin(x)),ceiling(x,rear));
      const h=Math.min(peak,ceiling(x,face-.37));
      const seam=.56+.08*Math.sin(x*.35+face*.23);
      const toe=.85+.42*Math.cos(x*.57);
      const slant=.31*Math.sin(.26*x+.32*rear)+.12*Math.cos(x*.66+.5*face);
      const bevel=.57+.4*Math.sin(x*.53-.26*rear);
      const brow=.59+.23*Math.cos(face*.73+.31*x);
      const top=point(x,-2,rear-1.4,.45);
      point(x-slant*.4,crown*brow,rear+.49,.72);
      point(x-slant*.23,crown,rear,.95);
      point(x+slant,h,face-bevel,1);
      point(x+slant*.9,h*(.97-.19*bevel),face+.21,.94);
      point(x+slant*.57,h*seam,face-toe,.38);
      point(x+slant*.26,h*(seam-.11),face+.52*toe,.91);
      point(x,-2,face+1.9*toe,.51);
      if (last!==undefined) {
        for (let i=0;i<7;i++) {
          const a=last+i,b=top+i;
          indices.push(a,a+1,b,b,a+1,b+1);
        }
      } else end(top,true);
      last=top;
    }
    end(last,false);
  }
  function end(start,left) {
    for (const [a,b] of [[0,1],[1,2],[2,3],[3,4],[6,7],[7,0]]) {
      indices.push(start+5,start+(left?b:a),start+(left?a:b));
    }
  }
}

function triangle(p,faces,tris,o,bnds,k) {
  const i=o/10*3;
  const a=3*faces[i],b=3*faces[i+1],c=3*faces[i+2];
  const ax=p[a],az=p[a+2],bx=p[b],bz=p[b+2],cx=p[c],cz=p[c+2];
  const u=bx-ax,v=bz-az,s=cx-ax,t=cz-az;
  const area=v*s-u*t;
  if (area<=0) return false;
  tris[o]=ax; tris[o+1]=az; tris[o+2]=s; tris[o+3]=t;
  tris[o+4]=v; tris[o+5]=u; tris[o+6]=area;
  tris[o+7]=p[a+1]; tris[o+8]=p[b+1]; tris[o+9]=p[c+1];
  if (bnds) {
    bnds[k]=Math.floor(Math.min(ax,bx,cx)*.25);
    bnds[k+1]=Math.floor(Math.max(ax,bx,cx)*.25);
    bnds[k+2]=Math.floor(Math.min(az,bz,cz)*.25);
    bnds[k+3]=Math.floor(Math.max(az,bz,cz)*.25);
    bnds[k+4]=o;
  }
  return true;
}

function terrainGrid(p,faces,tris) {
  const bnds=new Int32Array(faces.length/3*5);
  let count=0, minU=Infinity, maxU=-Infinity, minV=Infinity, maxV=-Infinity;
  for (let o=0;o<tris.length;o+=10) {
    const k=count*5;
    if (!triangle(p,faces,tris,o,bnds,k)) continue;
    const x0=bnds[k],x1=bnds[k+1],z0=bnds[k+2],z1=bnds[k+3];
    if (x0<minU) minU=x0;
    if (x1>maxU) maxU=x1;
    if (z0<minV) minV=z0;
    if (z1>maxV) maxV=z1;
    count++;
  }
  if (!count) return new Uint32Array(5);
  const gw=maxU-minU+1, gh=maxV-minV+1, size=gw*gh;
  const counts=new Uint32Array(size);
  let total=0;
  for (let i=0;i<count;i++) {
    const k=i*5, x0=bnds[k]-minU, x1=bnds[k+1]-minU, z0=bnds[k+2]-minV, z1=bnds[k+3]-minV;
    total+=(x1-x0+1)*(z1-z0+1);
    for (let v=z0;v<=z1;v++) {
      const row=v*gw;
      for (let u=x0;u<=x1;u++) counts[row+u]++;
    }
  }
  const grid=new Uint32Array(5+size+total);
  grid.set([minU,minV,gw,gh]);
  const offsets=grid.subarray(4,5+size), cellTris=grid.subarray(5+size);
  for (let i=0;i<size;i++) {
    offsets[i+1]=offsets[i]+counts[i];
    counts[i]=offsets[i];
  }
  for (let i=0;i<count;i++) {
    const k=i*5, o=bnds[k+4], x0=bnds[k]-minU, x1=bnds[k+1]-minU, z0=bnds[k+2]-minV, z1=bnds[k+3]-minV;
    for (let v=z0;v<=z1;v++) {
      const row=v*gw;
      for (let u=x0;u<=x1;u++) cellTris[counts[row+u]++]=o;
    }
  }
  return grid;
}

export function bedrock(geometry,key) {
  const {position:{array:p}}=geometry.attributes,faces=geometry.index.array;
  const tris=new Float64Array(faces.length/3*10);
  const build=()=>terrainGrid(p,faces,tris);
  const grid=key ? optionalScenery(key,build) : build();
  const minU=grid[0]|0, minV=grid[1]|0, gw=grid[2], gh=grid[3], size=gw*gh;
  const offsets=grid.subarray(4,5+size), cellTris=grid.subarray(5+size);
  if (offsets.length!==size+1 || offsets[size]!==cellTris.length) throw Error('Invalid terrain grid');
  const sub=new Array(size);
  function splitCell(start,end,cu,cv) {
    const slots=new Array(16);
    const ox=cu*4, oz=cv*4;
    for (let j=start;j<end;j++) {
      const o=cellTris[j], fi=o/10*3;
      const a=3*faces[fi], b=3*faces[fi+1], c=3*faces[fi+2];
      const ax=p[a], az=p[a+2], bx=p[b], bz=p[b+2], cx=p[c], cz=p[c+2];
      let x0=Math.floor(ax<bx ? (ax<cx ? ax : cx) : (bx<cx ? bx : cx))-ox;
      let x1=Math.floor(ax>bx ? (ax>cx ? ax : cx) : (bx>cx ? bx : cx))-ox;
      let z0=Math.floor(az<bz ? (az<cz ? az : cz) : (bz<cz ? bz : cz))-oz;
      let z1=Math.floor(az>bz ? (az>cz ? az : cz) : (bz>cz ? bz : cz))-oz;
      if (x0<0) x0=0;
      if (x1>3) x1=3;
      if (z0<0) z0=0;
      if (z1>3) z1=3;
      for (let v=z0;v<=z1;v++) for (let u=x0;u<=x1;u++) (slots[u+(v<<2)]??=[]).push(o);
    }
    return slots;
  }
  return (x,z)=>{
    const cu=Math.floor(x*.25), cv=Math.floor(z*.25);
    const gx=cu-minU, gz=cv-minV;
    if (gx<0 || gx>=gw || gz<0 || gz>=gh) return -Infinity;
    const idx=gz*gw+gx, start=offsets[idx], end=offsets[idx+1];
    if (start===end) return -Infinity;
    let y=-Infinity;
    let list=cellTris, first=start, last=end;
    if (end-start>10) {
      let bins=sub[idx];
      if (!bins) bins=sub[idx]=splitCell(start,end,cu,cv);
      list=bins[(Math.floor(x)&3)+((Math.floor(z)&3)<<2)];
      if (!list) return -Infinity;
      first=0;
      last=list.length;
    }
    for (let j=first;j<last;j++) {
      const o=list[j];
      if (tris[o+6]===0) triangle(p,faces,tris,o);
      const dx=x-tris[o], dz=z-tris[o+1];
      const dm=dz*tris[o+2]-dx*tris[o+3];
      if (dm<0) continue;
      const dn=dx*tris[o+4]-dz*tris[o+5];
      const area=tris[o+6];
      if (dn<0 || dm+dn>area*1.000000000001) continue;
      const m=dm/area, n=dn/area;
      if (m+n>1) continue;
      const h=tris[o+7]*(1-m-n)+tris[o+8]*m+tris[o+9]*n;
      if (h>y) y=h;
    }
    return y;
  };
}
