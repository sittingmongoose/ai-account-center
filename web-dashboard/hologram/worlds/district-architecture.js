import { finish } from './district-palette.js';

export { finish };

const unit = [[0,0],[1,0],[1,1],[0,1]];
const {lobby,trim,door,pier,canvas,valance,brass,hedge,lantern,fanlight,planter} = finish;

export function plan(x,z,w,d,cut) {
  const a = w/2, b = d/2;
  if (cut<0) {
    const radius=Math.min(a*.94,d*.83,-cut);
    return [[a,b-radius],[a,-b],[-a,-b],[-a,b-radius],[-a+.36*radius,b-.29*radius],
      [-a+radius,b],[a-radius,b],[a-.36*radius,b-.29*radius]].map(([u,v])=>[x+u,z+v]);
  }
  const corners = cut ? [
    [a,b-cut],[a,-b+cut],[a-cut,-b],[-a+cut,-b],
    [-a,-b+cut],[-a,b-cut],[-a+cut,b],[a-cut,b],
  ] : [[a,b],[a,-b],[-a,-b],[-a,b]];
  return corners.map(([u,v]) => [x+u,z+v]);
}

function frontage(solid,a,b,style,seed,tenant) {
  const length = Math.hypot(b[0]-a[0],b[1]-a[1]);
  const dx = (b[0]-a[0])/length, dz = (b[1]-a[1])/length;
  const point = (u,y,r) => [a[0]+dx*u-dz*r,y,a[1]+dz*u+dx*r];
  function face(kind,vertices,uv=unit) {
    const bays = kind===door || kind===lobby ? uv[1][0] : 0;
    solid.polygon(vertices.map(p=>point(...p)),uv,[kind,style,seed,tenant+4*bays]);
  }
  function band(kind,left,right,y,bottom,top,outer,repeat=1) {
    face(kind,[[left,y,bottom],[right,y,bottom],[right,top,outer],[left,top,outer]],
      [[0,0],[repeat,0],[repeat,1],[0,1]]);
  }
  function block(kind,u,y,r,w,h,d) {
    const l=u-w*.5, b=u+w*.5, f=r+d;
    band(kind,l,b,y,f,y+h,f);
    face(kind,[[l,y,r],[l,y,f],[l,y+h,f],[l,y+h,r]]);
    face(kind,[[b,y,f],[b,y,r],[b,y+h,r],[b,y+h,f]]);
    band(kind,l,b,y+h,f,y+h,r);
  }
  return {length,point,face,band,block};
}

export function shopfront(solid,glow,lot) {
  const {x,z,w,d,base,style,seed,corner,landmark} = lot;
  const walls = plan(x,z,w,d,corner);
  let tenants=0;
  for (let i=0;i<walls.length;i++) {
    const tenant = landmark ? 1 : Math.floor(((seed*.71+Math.floor(i/2)*.37)%1)*4);
    const {length,point,face,band,block} = frontage(solid,walls[i],walls[(i+1)%8],style,seed+i*.23,tenant);
    if (i%2) {
      const recess = .18;
      band(door,0,length,0,-recess,base,-recess);
      if (i===7 && !landmark && (style===1 || style===4)) {
        block(brass,length/2,base-.36,-.05,length+.17,.25,.52);
        band(finish.cornice,.01,length-.01,base-.34,.48,base-.12,.48);
        band(trim,-.085,length+.085,base-.36,-.05,base-.36,.47);
      }
      band(trim,0,length,.068,.025,.068,-recess);
      for (const u of [0,length]) {
        const offsets = u===0 ? [0,-recess] : [-recess,0];
        face(brass,[[u,0,offsets[0]],[u,0,offsets[1]],[u,base,offsets[1]],[u,base,offsets[0]]]);
      }
    } else {
      tenants+=tenant*2**i;
      const bays = Math.max(2,Math.round(length/(tenant===1 ? 2.12 : 1.69)));
      band(lobby,0,length,0,0,base,0,bays);
      for (const u of [.16,length-.16]) {
        const q = [[u-.16,0],[u-.106,.14],[u+.106,.14],[u+.16,0]];
        for (let k=0;k<3;k++) {
          const [a,r]=q[k], [b,t]=q[k+1];
          face(pier,[[a,0,r],[b,0,t],[b,base,t],[a,base,r]]);
        }
        glow(...point(u,base-.47,.278),1,.92);
      }
    }
  }
  return tenants;
}

function awning({length,face,band},base,style) {
  const left=.34, right=length-.34;
  const ribs=Math.round((right-left)*3);
  const hem=base-(style===2 ? .47 : .36);
  band(canvas,left,right,hem,.38,base-.055,.018,ribs);
  band(valance,left,right,hem-.115,.38,hem,.38,ribs);
  for (const u of [left,right]) {
    const cloth=[[u,hem,0],[u,hem,.38],[u,base-.055,0]];
    face(canvas,u===left ? cloth : cloth.reverse(),unit);
  }
}

function hedgeBox({block,face},u,seed) {
  block(planter,u,0,.015,1.08,.36,.34);
  block(brass,u,.32,.012,1.12,.055,.36);
  for (let i=0;i<6;i++) {
    const c=u-.45+.18*i;
    const h=.57+.19*Math.abs(Math.sin(seed+i*3.74));
    const peak=[c+.06*Math.sin(i*7),h,.18];
    for (let j=0;j<5;j++) {
      const r=seed+i*1.15+j*2.4;
      const tip=[c+.137*Math.cos(r),h+.14*Math.sin(r*5.),.19+.153*Math.sin(r)];
      const blade=[[c-.057,.39,.175],[c+.057,.39,.213],tip];
      face(hedge,blade);
      face(hedge,blade.reverse());
    }
    const rim = [[c-.14,.34,.037],[c-.15,.4,.36],[c+.16,.36,.35],[c+.13,.35,.03]];
    for (let j=0;j<4;j++) face(hedge,[rim[j],rim[(j+1)%4],peak]);
  }
}

function arcade(side,base,style,seed,landmark) {
  const {length,block,band} = side;
  awning(side,base,style);
  for (const u of [.16,length-.16]) {
    block(brass,u,base-.74,.13,.185,.51,.06);
    block(lantern,u,base-.67,.18,.118,.38,.076);
    block(trim,u,0,.045,.34,.39,.155);
  }
  if (landmark) {
    hedgeBox(side,.98,seed);
    hedgeBox(side,length-.98,seed+2);
    block(brass,length*.5,.05,0,length-.65,.083,.063);
    const bays=Math.round(length/2.12);
    for (let j=1;j<bays;j++) {
      const u=j*length/bays;
      block(trim,u,0,-.017,.123,base-.45,.131);
      block(brass,u,.19,.105,.034,base-.69,.022);
    }
    band(lantern,.34,length-.34,base-.468,.31,base-.468,.369);
  }
}

function portal({length,block,band,face},base,landmark) {
  const mid=length/2;
  block(trim,mid,0,-.01,length+.07,.076,.21);
  block(brass,mid,.076,-.025,length,.022,.046);
  for (const u of [.055,mid,length-.055]) block(brass,u,.068,-.179,.068,base-.085,.078);
  for (const s of [-1,1]) {
    const u=mid+s*.102;
    block(brass,u,.69,-.18,.03,.52,.123);
    block(brass,mid+s*.237,.17,-.179,.366,.135,.023);
  }
  block(brass,mid,base*.727,-.171,length,.084,.079);
  if (landmark) {
    band(fanlight,0,length,base-.19,.414,base+.46,.414);
    for (const u of [0,length]) {
      const cap=[[u,base-.19,0],[u,base-.19,.414],[u,base+.46,.414],[u,base+.46,0]];
      face(brass,u===0 ? cap : cap.reverse());
    }
    band(brass,0,length,base+.46,.414,base+.46,-.08);
    band(brass,0,length,base-.19,-.08,base-.19,.414);
  }
}

export function streetDetail(solid,lot) {
  const {x,z,w,d,base,style,seed,corner,landmark} = lot;
  const walls=plan(x,z,w,d,corner);
  const sideX=x>28 ? 4 : 0, sideZ=z<11 ? 6 : 2;
  const entry=sideX===0 && sideZ===6 ? 7 : (sideX+sideZ)/2;
  for (const i of [sideX,sideZ,entry]) {
    const side=frontage(solid,walls[i],walls[(i+1)%8],style,seed+i*.23,1);
    if (i===entry) portal(side,base,landmark);
    else arcade(side,base,style,seed,landmark);
  }
}

export function crown(solid,lot,width,depth,bottom,height,cut) {
  const {x,z,seed,style}=lot;
  const walls=plan(x,z,width,depth,cut);
  for (let i=0;i<8;i++) {
    const {length,block}=frontage(solid,walls[i],walls[(i+1)%8],style,seed,1);
    const count=i%2 ? 1 : Math.round(length/1.2);
    for (let j=0;j<count;j++) {
      const u=length*j/count;
      const edge=j===0;
      const h=height-bottom+(edge ? .53 : .11);
      block(pier,u+.065,bottom,-.034,edge ? .235 : .145,h,.158);
      if (edge) {
        block(brass,u+.065,bottom+h-.17,-.048,.245,.08,.187);
        block(lantern,u+.065,bottom+h-.72,.12,.067,.45,.023);
      }
    }
  }
}

export function parapet(solid,lot,cx,cz,y,width,depth,cut) {
  const edge=plan(cx,cz,width,depth,cut);
  const inner=plan(cx,cz,width-.21,depth-.21,cut*.97);
  const p=(ring,i,h)=>[ring[i][0],y+h,ring[i][1]];
  const profile=[[edge,0],[edge,.168],[inner,.168],[inner,0]];
  for (let i=0;i<edge.length;i++) {
    const j=(i+1)%edge.length;
    const pairs=profile.map(([ring,h])=>[p(ring,i,h),p(ring,j,h)]);
    for (let k=0;k<3;k++) {
      solid.polygon([...pairs[k],pairs[k+1][1],pairs[k+1][0]],unit,[trim,lot.style,lot.seed,1]);
    }
  }
}

export function cistern(solid,x,z,y,style,seed) {
  const point=(i,h,r)=>[x+Math.cos(-Math.PI*i/4)*r,y+h,z+Math.sin(-Math.PI*i/4)*r];
  for (let i=0;i<8;i++) {
    const at=([h,r])=>[point(i,h,r),point(i+1,h,r)];
    const base=at([.39,.83]), top=at([1.86,.83]);
    solid.polygon([...base,...top.reverse()],unit,[finish.tank,style,seed,1]);
    solid.polygon([...at([1.86,.94]),point(i,2.45,0)],unit,[finish.copper,style,seed,1]);
  }
}

export function hotelSign(solid,lot,width,depth,cut,bottom,height) {
  const {x,z,style,seed}=lot;
  const walls=plan(x,z,width,depth,cut);
  const index=x<0 ? 6 : 4;
  const {length,block,band}=frontage(solid,walls[index],walls[index+1],style,seed,1);
  const u=length*.5;
  const h=Math.min(height-bottom,5.7);
  block(brass,u,bottom,0,1.06,h,.27);
  band(finish.enamel,u-.46,u+.46,bottom+.09,.282,bottom+h-.09,.282);
}

export function conservatory(solid,lot,x,z,y,w,d,h) {
  const {seed,style}=lot;
  const panes=Math.round(w*1.3);
  const section=[[-.5,0],[-.5,.51],[-.33,.84],[0,1],[.33,.84],[.5,.51],[.5,0]];
  const point=(s,[r,t])=>[x+w*s,y+t*h,z+r*d];
  for (const s of [-.5,.5]) {
    const edge=s>0 ? section : section.slice().reverse();
    solid.polygon(edge.map(p=>point(s,p)),edge.map(([r,t])=>[(r+.5)*4,t]),[finish.atrium,style,seed,1]);
  }
  for (let i=0;i<6;i++) {
    const a=section[i],b=section[i+1];
    solid.polygon([point(-.5,a),point(-.5,b),point(.5,b),point(.5,a)],
      [[0,0],[0,1],[panes,1],[panes,0]],[finish.atrium,style,seed,i]);
  }
}
