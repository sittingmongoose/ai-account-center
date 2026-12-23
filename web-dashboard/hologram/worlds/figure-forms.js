export const tau=2*Math.PI;
export const mix=(a,b,t)=>a+(b-a)*t;
export const clamp=(x,lo=0,hi=1)=>Math.min(hi,Math.max(lo,x));
export const ease=(a,b,x)=>{
  const t=clamp((x-a)/(b-a));
  return t*t*(3-2*t);
};
export const bump=(x,s)=>Math.exp(-x*x/(s*s));
export const add=(a,b,t=1)=>a.map((v,i)=>v+t*b[i]);
export const cross=(a,b)=>[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
export const dot=(a,b)=>a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
export const unit=a=>{
  const l=Math.hypot(...a);
  return l ? a.map(v=>v/l) : a;
};
export const steps=(count,from=0,to=1)=>Array.from({length:count+1},(_,i)=>mix(from,to,i/count));

export function curve(rows) {
  const slope=(i,j)=>{
    if(i===0 || i===rows.length-1) return 0;
    const a=(rows[i][j]-rows[i-1][j])/(rows[i][0]-rows[i-1][0]);
    const b=(rows[i+1][j]-rows[i][j])/(rows[i+1][0]-rows[i][0]);
    return a*b<=0 ? 0 : 2*a*b/(a+b);
  };
  return x=>{
    let i=0;
    while(i<rows.length-2 && x>rows[i+1][0]) i++;
    const h=rows[i+1][0]-rows[i][0], t=clamp((x-rows[i][0])/h);
    const u=1-t;
    return rows[i].slice(1).map((v,k)=>{
      const j=k+1;
      return v*(1+2*t)*u*u+slope(i,j)*h*t*u*u+rows[i+1][j]*t*t*(3-2*t)-slope(i+1,j)*h*t*t*u;
    });
  };
}

export function spline(points) {
  const at=i=>points[clamp(i,0,points.length-1)];
  return t=>{
    const s=clamp(t)*(points.length-1), i=Math.min(points.length-2,Math.floor(s)), f=s-i;
    const [a,b,c,d]=[at(i-1),at(i),at(i+1),at(i+2)];
    return b.map((v,k)=>v+.5*f*(c[k]-a[k]+f*(2*a[k]-5*v+4*c[k]-d[k]+f*(3*(v-c[k])+d[k]-a[k]))));
  };
}

export function oval(a,w,d,e=2) {
  const s=Math.sin(a), c=Math.cos(a), k=2/e;
  return [w*Math.sign(s)*Math.abs(s)**k,d*Math.sign(c)*Math.abs(c)**k];
}

export const parts={hang:0,wrap:1,left:2,right:3,head:4,swing:5,carry:6,ground:7};
export const kinds={ground:0,face:1,hair:2,cloth:3,lacquer:4,paper:5,gold:6,lamp:7,skin:8,nylon:9};
export const weaves={plain:0,komon:1,stripe:2,waves:3,blossom:4,brocade:5,check:6,crest:7,meadow:8};

const cell=.02, reach=12;
const looks=Array.from({length:40},(_,i)=>{
  const y=1-2*(i+.5)/40, r=Math.sqrt(1-y*y), a=i*2.39996;
  return [r*Math.cos(a),y,r*Math.sin(a)];
});

function hollows(position,normal,index,make,owner) {
  const shade=new Uint8Array(position.length/3).fill(255);
  const wide=120, high=130, west=-1.2, floor=-.1, north=-1.2;
  const filled=new Uint8Array(wide*high*wide);
  const seat=(x,y,z)=>{
    const i=Math.floor((x-west)/cell), j=Math.floor((y-floor)/cell), k=Math.floor((z-north)/cell);
    return i<0 || j<0 || k<0 || i>=wide || j>=high || k>=wide ? -1 : i+wide*(j+high*k);
  };
  const solid=i=>make[i]%16!==kinds.ground;
  const fill=(a,b,c)=>{
    const x=position[a], y=position[a+1], z=position[a+2];
    const bx=position[b]-x, by=position[b+1]-y, bz=position[b+2]-z, cx=position[c]-x, cy=position[c+1]-y, cz=position[c+2]-z;
    const n=Math.ceil(Math.max(Math.hypot(bx,by,bz),Math.hypot(cx,cy,cz))/(cell*.7));
    for(let i=0;i<=n;i++) for(let j=0;i+j<=n;j++) {
      const s=i/n, t=j/n, spot=seat(x+s*bx+t*cx,y+s*by+t*cy,z+s*bz+t*cz);
      if(spot>=0) filled[spot]=1;
    }
  };
  const clearance=(x,y,z,look)=>{
    for(let step=1;step<reach;step++) {
      const far=step*cell, spot=seat(x+far*look[0],y+far*look[1],z+far*look[2]);
      if(spot>=0 && filled[spot]) return (step-1)/reach;
    }
    return 1;
  };
  for(let person=0;person<=owner.at(-1);person++) {
    filled.fill(0);
    for(let t=0;t<index.length;t+=3) if(owner[index[t]]===person && solid(index[t])) fill(3*index[t],3*index[t+1],3*index[t+2]);
    for(let v=0;v<owner.length;v++) {
      if(owner[v]!==person || !solid(v)) continue;
      const i=3*v, nx=normal[i], ny=normal[i+1], nz=normal[i+2], off=cell*1.5;
      const x=position[i]+off*nx, y=position[i+1]+off*ny, z=position[i+2]+off*nz;
      let open=0, all=0;
      for(const look of looks) {
        const facing=nx*look[0]+ny*look[1]+nz*look[2];
        if(facing<.12) continue;
        all+=facing;
        open+=facing*clearance(x,y,z,look);
      }
      shade[v]=Math.round(255*mix(.28,1,open/all));
    }
  }
  return shade;
}

export function modeller() {
  const position=[], normal=[], rig=[], dye=[], trim=[], make=[], uv=[], index=[];
  let person=0;
  function sheet(across,along,shape,paint,facing) {
    const us=Array.isArray(across) ? across : steps(across), vs=Array.isArray(along) ? along : steps(along);
    const first=position.length/3, wide=us.length, points=[], faces=[];
    for(const v of vs) for(const u of us) points.push(shape(u,v));
    const apart=(a,b)=>Math.hypot(...points[a].map((x,k)=>x-points[b][k]))>1e-5;
    const face=(a,b,c)=>{ if(apart(a,b) && apart(b,c) && apart(c,a)) faces.push([a,b,c]); };
    for(let j=0;j+1<vs.length;j++) for(let i=0;i+1<wide;i++) {
      const a=i+wide*j;
      face(a,a+1,a+wide);
      face(a+1,a+wide+1,a+wide);
    }
    const middle=[0,1,2].map(k=>points.reduce((sum,p)=>sum+p[k],0)/points.length);
    const welded=new Map(), sums=points.map(p=>{
      const key=p.map(x=>Math.round(x*2e4)).join();
      if(!welded.has(key)) welded.set(key,[0,0,0]);
      return welded.get(key);
    });
    let outward=0;
    for(const [a,b,c] of faces) {
      const n=cross(add(points[b],points[a],-1),add(points[c],points[a],-1));
      outward+=facing ? dot(n,facing) : dot(n,add(points[a],middle,-1));
      for(const i of new Set([sums[a],sums[b],sums[c]])) for(let k=0;k<3;k++) i[k]+=n[k];
    }
    const turn=outward<0 ? -1 : 1;
    for(const [a,b,c] of faces) index.push(first+a,first+(turn>0 ? b : c),first+(turn>0 ? c : b));
    for(const [i,p] of points.entries()) {
      const u=us[i%wide], v=vs[Math.floor(i/wide)];
      const {part,ink,edge=ink,kind,at=[u,v]}=typeof paint==='function' ? paint(u,v,p) : paint;
      position.push(...p);
      normal.push(...unit(sums[i]).map(x=>turn*x));
      rig.push(person,...part);
      dye.push(...ink.map(Math.sqrt));
      trim.push(...edge.map(Math.sqrt));
      make.push(kind);
      uv.push(...at);
    }
  }
  function tube(path,radius,count,rows,paint,reach=1) {
    const pointOf=spline(path), size=curve(radius);
    let side=[1,0,0];
    const frames=new Map();
    for(const v of steps(rows)) {
      const p=pointOf(v), t=unit(add(pointOf(Math.min(1,v+.01)),pointOf(Math.max(0,v-.01)),-1));
      const lean=dot(side,t);
      side=unit(add(side,t,-lean));
      frames.set(v,[p,side,cross(t,side)]);
    }
    sheet(count,steps(rows),(u,v)=>{
      const [p,a,b]=frames.get(v), [w,d=w]=size(v), [x,z]=oval(u*tau,w,d,reach*2);
      return add(add(p,a,x),b,z);
    },paint);
  }
  function blob(centre,[w,h,d],count,rows,paint,warp=p=>p) {
    sheet(count,rows,(u,v)=>{
      const a=u*tau, b=v*Math.PI, s=Math.sin(b);
      return add(centre,warp([w*s*Math.sin(a),-h*Math.cos(b),d*s*Math.cos(a)]));
    },paint);
  }
  return {
    sheet,tube,blob,
    next() { person++; },
    get triangles() { return index.length/3; },
    geometry(THREE) {
      const shape=new THREE.BufferGeometry();
      const bytes=(Type,list,scale)=>new THREE.BufferAttribute(Type.from(list,x=>Math.round(clamp(x,-1,1)*scale)),3,true);
      for(const [name,list,size] of [['position',position,3],['rig',rig,4],['make',make,1],['uv',uv,2]]) {
        shape.setAttribute(name,new THREE.BufferAttribute(Float32Array.from(list),size));
      }
      shape.setAttribute('normal',bytes(Int8Array,normal,127));
      shape.setAttribute('dye',bytes(Uint8Array,dye,255));
      shape.setAttribute('trim',bytes(Uint8Array,trim,255));
      const owner=rig.filter((_,i)=>i%4===0);
      shape.setAttribute('shade',new THREE.BufferAttribute(hollows(position,normal,index,make,owner),1,true));
      shape.setIndex(new THREE.BufferAttribute((position.length/3>65535 ? Uint32Array : Uint16Array).from(index),1));
      return shape;
    },
  };
}
