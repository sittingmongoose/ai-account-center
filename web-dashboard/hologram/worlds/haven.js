export function naturalBridge(point,facets) {
  const contours=[
    [7.62,-1.57,3.26,-1.46,2.62,.15],
    [7.83,.7,3.72,.15,2.45,-.18],
    [7.51,2.15,3.21,2.38,2.18,.21],
    [7.34,4.18,3.95,4.36,2.54,-.13],
    [7.72,5.73,4.12,7.65,1.98,.22],
    [8.33,6.52,4.84,9.73,1.69,.39],
    [9.26,7.31,6.67,10.23,1.86,.09],
    [10.51,7.7,8.54,10.34,1.48,-.15],
    [11.09,7.5,10.21,10.77,1.36,-.35],
    [11.97,6.27,13.22,10.15,1.81,-.38],
    [12.48,5.31,14.52,10.69,2.09,-.18],
    [12.91,4.12,16.33,9.28,2.26,.32],
    [12.82,2.05,17.09,6.33,2.51,.52],
    [12.79,.56,16.53,2.75,2.43,.16],
    [12.36,-1.61,17.47,-1.56,2.9,.31],
  ];
  const reef=[[.03,-.59],[-.08,.12],[.03,.68],[.22,.93],[.43,1.04],[.51,.88],[.76,.89],[.91,.72],[1,.37],[.98,-.18],[.94,-.69],[.77,-.95],[.42,-1.03],[.29,-.84],[.12,-.86]];
  const n=reef.length;
  let previous;
  for(const [i,[a,h,b,k,depth,slant]] of contours.entries()){
    let base;
    for(const [j,[along,side]] of reef.entries()){
      const s=along+.027*Math.sin(i*5.2+j*.27),m=side+.079*Math.sin(i*2.51+j*3.17);
      const x=a+(b-a)*s+.11*Math.sin(i*5.3+j*3.1);
      const y=h+(k-h)*s+.22*Math.cos(j*7.54+i*.94);
      const z=41-.287*x+depth*m+slant;
      const v=point(x,y,z,0,.45,.36+.49*s,0);
      base??=v;
      if(i) {
        const a=previous+j,b=base+j,c=base+(j+1)%n,d=previous+(j+1)%n;
        facets.push(a,b,c,a,c,d);
      }
    }
    previous=base;
  }
}

export const boathouse={x:-11.91,z:36.05,yaw:.42,doorHeight:2.52};

export function landing(point,facets) {
  const {yaw}=boathouse,c=Math.cos(yaw),s=Math.sin(yaw);
  const red=[.66,.039,.018],vermilion=[.97,.121,.037],eaves=[.094,.032,.024];
  const tar=[.038,.06,.075],timber=[.271,.142,.075],dry=[.434,.237,.11];
  const chalk=[.9,.838,.652],plank=[.64,.528,.35],teal=[.028,.127,.145];
  const honey=[1,.446,.099,5],brass=[.703,.328,.08],iron=[.075,.096,.112];
  function vertex([u,h,v],[r,g,b,m=4],weight=0) {
    return point(boathouse.x+c*u+s*v,h,boathouse.z+c*v-s*u,r,g,b,m,weight);
  }
  function panel(a,b,d,e,paint){
    const i=vertex(a,paint);
    for(const p of [b,d,e]) vertex(p,paint);
    facets.push(i,i+1,i+3,i+1,i+2,i+3);
  }
  function beam(a,b,width,depth,tint) {
    const [dx,dy,dz]=b.map((v,i)=>v-a[i]);
    const l=Math.hypot(dx,dy,dz);
    const k=Math.hypot(dx,dz);
    const rx=k?dz/k:1,rz=k?-dx/k:0;
    const d=[rx*width*.5,0,rz*width*.5];
    const n=[-rz*dy/l,-k/l,rx*dy/l].map(v=>v*depth*.5);
    const p=(x,y,z)=>x.map((v,i)=>v+d[i]*y+n[i]*z);
    const near=[],far=[];
    for(const [u,v] of [[-1,-1],[1,-1],[1,1],[-1,1]]) {
      near.push(p(a,u,v));
      far.push(p(b,u,v));
    }
    for(let i=0;i<4;i++) {
      const j=(i+1)%4;
      panel(near[i],far[i],far[j],near[j],tint);
    }
    panel(...near,tint);
    panel(...far.reverse(),tint);
  }
  function box(u,h,v,w,l,d,tint){
    beam([u,h-l*.5,v],[u,h+l*.5,v],w,d,tint);
  }
  for(const u of [-3.3,-1.1,1.1,3.3]){
    for(const v of [-2.51,0,2.51]) box(u,1.72,v,.31,5.95,.31,tar);
    beam([u,4.59,-2.74],[u,4.59,2.72],.37,.5,timber);
  }
  for(const sign of [-1,1]) {
    const z=2.51*sign;
    for(const u of [-3.3,-1.1,1.1]) {
      beam([u,.66,z],[u+2.2,4.53,z],.22,.22,dry);
      beam([u,4.53,z-.21],[u+2.2,.66,z-.21],.22,.22,timber);
    }
    beam([-3.75,4.22,z],[3.75,4.22,z],.28,.43,tar);
  }
  for(let i=0;i<14;i++)box(0,4.91,(i-6.5)*.414,7.84,.23,.404,i%3===0?dry:timber);
  for(const side of [-1,1]){
    const z=side===1?1.17:-2.31;
    panel([-2.72,4.96,z],[2.72,4.96,z],[2.72,8.57,z],[-2.72,8.57,z],chalk);
    const tip=vertex([0,10.57,z],plank);
    vertex([-2.72,8.57,z],plank);
    vertex([2.72,8.57,z],plank);
    facets.push(tip,tip+1,tip+2);
    const face=z+side*.07;
    for(const x of [-2.75,2.75])box(x,6.86,face,.19,3.77,.22,red);
    box(0,8.61,face,5.74,.23,.19,red);
    box(0,9.33,face,.9,.86,.12,tar);
    for(const h of [9.14,9.38,9.62])box(0,h,face+side*.07,.83,.07,.09,dry);
    for(const d of [-1,1]) {
      const x=d*3.06;
      beam([0,10.72,face+.19*side],[x,8.41,face+.19*side],.24,.26,chalk);
      beam([0,10.66,face],[2.66*d,8.56,face],.29,.4,eaves);
    }
    for(const x of [-1.93,1.93]){
      box(x,7.16,face,.99,1.3,.23,teal);
      box(x,7.16,face+.127*side,.79,1.06,.05,honey);
      box(x,7.16,face+.173*side,.07,1.11,.062,tar);
      box(x,7.16,face+.173*side,.89,.072,.064,tar);
      box(x,6.45,face,.1+1,.087,.37,red);
    }
    box(0,6.4,face,2.48,2.8,.217,red);
    for(const x of [-.61,.61]){
      box(x,6.37,face+.12*side,1.08,boathouse.doorHeight,.07,teal);
      beam([2*x-.34*Math.sign(x),5.22,face+.23*side],[0,7.5,face+.23*side],.14,.12,plank);
    }
    box(0,7.98,face+.18*side,.36,.37,.36,honey);
    box(0,8.23,face+.18*side,.56,.14,.46,iron);
  }
  for(const d of [-1,1]){
    box(2.67*d,6.78,-.6,.19,3.67,3.5,plank);
    for(let i=0;i<3;i++){
      const z=-1.73+i*1.12;
      box(2.79*d,7.07,z,.12,1.37,.8,red);
      box(2.87*d,7.07,z,.05,1.05,.63,honey);
      box(2.91*d,7.07,z,.066,.09,.72,teal);
    }
    beam([0,10.71,-.56],[3.13*d,8.35,-.56],4.34,.25,red);
    for(let i=0;i<=8;i++) {
      const z=-2.65+i*.526;
      beam([0,10.9,z],[3.13*d,8.54,z],.091,.135,i%3===0?vermilion:eaves);
    }
    for(let j=0;j<4;j++){
      const x=d*(.94+j*.92);
      box(x,5.55,2.73,.115,1.13,.14,chalk);
    }
    for(const y of [5.44,6.09]) beam([d*.94,y,2.73],[3.78*d,y,2.73],.104,.11,chalk);
  }
  box(0,10.88,-.55,.37,.23,4.39,vermilion);
  box(-1.63,10.14,-1.54,.58,2.17,.6,eaves);
  box(-1.63,11.25,-1.54,.86,.24,.84,tar);
  const post=3.44;
  box(post,8.42,2.51,.119,7.02,.125,chalk);
  box(post,11.96,2.51,.29,.28,.29,brass);
  let last;
  for(let i=0;i<=9;i++){
    const t=i/9,r=2.48*t,h=11.29-.11*t;
    const start=vertex([post+.1+r,h+.54*(1-t*.72),2.51],[1,.14,.03,6],t);
    vertex([post+.1+r,h-.54*(1-t*.72),2.51],[.97,.61,.14,6],t);
    if(i)facets.push(last,last+1,start,start,start-1,start+1);
    last=start;
  }
}
