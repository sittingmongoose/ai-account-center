import { shopRows } from './kyoto-site.js';

const {cos,sin,abs,min,max,PI,pow,floor}=Math,tau=2*PI,coverage=[];
const autumnDyes=[
  [.156,.026,.04], [.37,.052,.035], [.57,.122,.036],
  [.58,.238,.058], [.66,.392,.088], [.25,.221,.072],
];

export const HERO_LEAVES=[
  [-10.4,27.8,-49.8,-3.5,0.042,-4.0,10.4,0.14,0.55,1,1.48],
  [-7.4,17.6,-50.4,-6.8,0.042,3.6,9.8,0.565,0.54,-1,1.56],
  [-18.6,30.8,-47.4,-15.5,0.042,4.4,11.0,0.015,0.55,1,1.52],
  [-3.2,24.4,-50.8,3.2,0.042,-13.6,10.2,0.575,0.55,-1,1.44],
  [-27.4,29.8,-43.0,-26.8,0.042,-5.2,11.6,0.48,0.54,1,1.50],
  [-7.6,38.4,-50.6,2.8,0.042,3.2,9.6,0.83,0.55,-1,1.48],
];

const fract=x=>x-floor(x);
const smooth=(a,b,x)=>{const t=min(1,max(0,(x-a)/(b-a)));return t*t*(3-2*t);};

export function sampleHeroLeaf(index,clock){
  const [x0,y0,z0,x1,y1,z1,per,ph,fl,sp,sc]=HERO_LEAVES[index];
  const u=fract(ph+clock/per),s=min(u/fl,1);
  const air=1-smooth(fl-.035,fl,u),fade=smooth(0,.035,u)*(1-smooth(.9,1,u));
  const env=sin(PI*s)*(1-s)*(1-s);
  const gust=sin(.86*clock+.06*x0+.08*z0);
  const arc=s*(11.5+3.5*abs(sp))+ph*tau+clock*.45*sp;
  const x=x0+(x1-x0)*pow(s,.72)+(1.25*cos(arc)+.55*gust)*env*sp;
  const y=max(y1,y1+(y0-y1)*pow(1-s,1.55)+.6*sin(2*arc)*env);
  const z=z0+(z1-z0)*pow(s,1.85)+(.9*sin(arc)+.35*gust)*env;
  const age=u>=fl ? (u-fl)*per : -1;
  return {x,y,z,u,s,air,fade,age,sc,landed:u>=fl,ripple:age>0&&age<1.55};
}

export const heroRippleCalls=HERO_LEAVES.map(([,,,x1,,z1,per,ph,fl])=>
  `hr+=leafRipple(p,vec2(${x1},${z1}),float(${per}),float(${ph}),float(${fl}),clock,aa,water);`
).join('\n');

function palette(THREE) {
  const dyes=autumnDyes.map(rgb=>new THREE.Color(...rgb));
  return (hue,light)=>{
    const t=THREE.MathUtils.clamp(hue,0,1)*(dyes.length-1);
    const i=min(floor(t),dyes.length-2);
    return dyes[i].clone().lerp(dyes[i+1],t-i).multiplyScalar(light);
  };
}

function spray(single=false) {
  const key=Number(single);
  if(coverage[key]) return coverage[key];
  const size=256,data=new Uint8Array(size*size*4);
  let seed=93671;
  const random=()=>(seed=seed*16807%2147483647)/2147483647;
  function stamp(x,y,a,l,w,shade,thin,hue){
    const c=cos(a),s=sin(a),r=Math.ceil(l+w)+1;
    for(let j=max(4,floor(y)-r);j<=min(251,y+r);j++) for(let i=max(4,floor(x)-r);i<=min(251,x+r);i++){
      const u=((i-x)*c+(j-y)*s)/l;
      if(u<0||u>1) continue;
      const v=((j-y)*c-(i-x)*s)/w;
      const b=thin ? pow(u,.62)*pow(1-u,.86)*2.52 : 1-.42*u;
      const serr=thin ? 1+(single?.16:.11)*sin(u*(single?44:30))*sin(u*PI) : 1;
      const e=(b*serr-abs(v))*w;
      if(e<=0) continue;
      const k=(i+size*j)*4;
      const er=abs(v)/max(.06,b);
      const rv=min(255,shade*(thin?(abs(v)<.09?1.26:v<0?1.05:.8)*(.8+.26*u):.9+.22*u));
      const gv=thin?min(255,thin*(.3+.52*u+.3*pow(er,1.35))):0;
      const bv=min(255,hue+(thin?22*u+14*er:0));
      if(single){
        const ridge=1-smooth(.032,.148,abs(v));
        const vein=abs(fract(u*10.5-abs(v)*1.12+.12*er*er+.36)-.5);
        const filament=max(ridge,(1-smooth(.01,.1,vein))*(1-er*.73)*.74);
        data[k]=rv*(.52+.37*u+.07*cos(60*u+v*3));
        data[k+1]=gv;
        data[k+2]=thin?255*max(0,filament):0;
        data[k+3]=255;
        continue;
      }
      const a2=min(255,e*340),o=data[k+3]/255,na=a2/255,q=o*(1-na),wt=na+q;
      data[k]=min(255,(rv*na+data[k]*q)/wt+.5);
      data[k+1]=min(255,(gv*na+data[k+1]*q)/wt+.5);
      data[k+2]=min(255,(bv*na+data[k+2]*q)/wt+.5);
      data[k+3]=max(data[k+3],a2);
    }
  }
  function palm(x,y,a,l,shade,hue,five=false){
    const n=five?2:3,step=five?.58:.51;
    for(let j=-n;j<=n;j++){
      const len=l*(1-(five?.2:.125)*abs(j))*(.93+.08*random());
      stamp(x,y,a+step*j,len,len*(single?.148:.195),shade,shade,hue+11*abs(j));
    }
    if(single) stamp(x,y,a+PI,l*.72,2.8,58,0,20);
  }
  if(single){
    palm(128,112,PI*.5,116,238,132,false);
  }else{
    stamp(127,24,PI*.5+.02,166,1.45,48,0,20);
    for(let pass=0;pass<4;pass++){
      seed=93671+pass*7919;
      for(let i=0;i<9;i++){
        const side=i===8?0:i%2?1:-1,tier=i>>1;
        const bx=128+side*4,by=26+tier*44+(i%2)*6;
        const ang=PI*.5+side*(1.18-tier*.16)+(random()-.5)*.14;
        const reach=(i===8?58:104-tier*7)*(.92+.14*random());
        const ex=bx+cos(ang)*reach,ey=by+sin(ang)*reach;
        if(!pass){ stamp(bx,by,ang,reach*.68,1.2-tier*.14,46,0,20); continue; }
        const n=pass===1?4:pass===2?5:4;
        for(let k=0;k<n;k++){
          const t=.05+(k+.38*random())/n*.95;
          const ox=bx+(ex-bx)*t+(random()-.5)*19,oy=by+(ey-by)*t+(random()-.5)*16;
          const l=(pass===1?25+random()*9:pass===2?24+random()*9:21+random()*8)*(1-.05*tier-.04*t);
          palm(ox,oy,ang+(k-n*.45)*.4+(random()-.5)*.42,l,pass===1?78+random()*46:pass===2?138+random()*58:198+random()*57,pass===1?144+random()*92:pass===2?82+random()*140:44+random()*164,(k+i+pass)%3===0);
        }
      }
    }
    const cp=new Uint8Array(data.length);
    for(let st=0;st<2;st++){
      cp.set(data);
      for(let y=1;y<255;y++) for(let x=1;x<255;x++){
        const k=(x+size*y)*4;
        if(cp[k+3]) continue;
        let r=0,g=0,b=0,n=0;
        for(const d of [-4,4,-1024,1024]){
          const nk=k+d;
          if(cp[nk+3]>24||cp[nk]||cp[nk+1]||cp[nk+2]){ r+=cp[nk]; g+=cp[nk+1]; b+=cp[nk+2]; n++; }
        }
        if(n){ data[k]=r/n; data[k+1]=g/n; data[k+2]=b/n; }
      }
    }
  }
  coverage[key]=data;
  return data;
}

function leafTexture(THREE,single){
  const map=new THREE.DataTexture(THREE.scenery(single?'petal':'branch',()=>spray(single)),256,256);
  map.magFilter=THREE.LinearFilter;
  map.minFilter=THREE.LinearMipmapLinearFilter;
  map.generateMipmaps=true;
  map.needsUpdate=true;
  return map;
}

function frond(THREE){
  const g=new THREE.BufferGeometry();
  const pos=[
    -.5,-.48,-.08,.5,-.48,-.08,.48,.5,-.15,-.48,.5,-.12,.02,.53,.245,
    -.45,-.46,-.23,.45,-.47,.13,.43,.5,.22,-.42,.48,-.13,
  ];
  g.setAttribute('position',new THREE.Float32BufferAttribute(pos,3));
  g.setAttribute('uv',new THREE.Float32BufferAttribute([0,0,1,0,1,1,0,1,.52,1,0,0,1,0,1,1,0,1],2));
  g.setIndex([0,1,4,1,2,4,3,0,4,5,6,8,6,7,8]);
  g.computeVertexNormals();
  const nm=g.attributes.normal,v=new THREE.Vector3(),n=new THREE.Vector3();
  for(let i=0;i<nm.count;i++){
    v.set(pos[i*3],pos[i*3+1],pos[i*3+2]+.36).normalize();
    n.fromBufferAttribute(nm,i).lerp(v,.56).normalize();
    nm.setXYZ(i,n.x,n.y,n.z);
  }
  return g;
}

function grow(THREE,mapleColor,face,random,fans) {
  const {Vector3:V,Matrix4:M}=THREE;
  const bark=[.074,.035,.024];
  function branch(a,b,w,r){
    const dir=b.clone().sub(a);
    if(dir.lengthSq()<1e-5) return b;
    dir.normalize();
    const z=abs(dir.z)>.9,axis=new V(0,+z,+!z).cross(dir).normalize(),other=dir.clone().cross(axis);
    const n=w>.38 ? 7 : w>.15 ? 4 : 3;
    const ring=(p,d)=>Array.from({length:n},(_,i)=>p.clone().addScaledVector(axis,d*cos(i*tau/n)).addScaledVector(other,d*sin(i*tau/n)).toArray());
    const start=ring(a,w),end=ring(b,r);
    for(let i=0;i<n;i++){
      const j=(i+1)%n;
      face(0,bark,r<.02?[start[i],b.toArray(),start[j]]:[start[i],end[i],end[j],start[j]]);
    }
    return b;
  }
  const grove=[
    [-38.6,-32.3,37.2,.14,12,-.18], [38.0,-35.6,37.2,.44,11,.22],
    [-25.4,-53.8,31.8,.76,9,.16],   [22.2,-68.2,32.2,.18,9,-.22],
    [-17.3,-96.5,24.8,.24,7,-.14],  [15.4,-109.5,20.6,.78,7,.16],
  ];
  let heroFork;
  for(const [treeIdx,[x,z,h,tint,count,lean]] of grove.entries()){
    const s=Math.sign(x),spread=h/37,depthScale=z>-42?.52:.88,row=shopRows[+(s>0)];
    function fit(p,pad,arc=pad){
      p.z=min(p.z,-14.3-pad*1.15);
      let eave=48;
      for(let i=0;i<7;i++) if(abs(p.z-(7-i*24+s*2))<14.4+pad) eave=min(eave,row[i]-4.83);
      const lane=min(eave-pad-1.2,p.z<-88?(s>0?7.8:7.4):p.z<-48?(s>0?11.2:8.2):s>0?16.5:11);
      if(s*p.x<lane+pad*.45) p.x=s*(lane+pad*.45);
      if(s*p.x>eave-pad){
        if(p.y>30.8) p.y=max(p.y,33.4+.24*(s*p.x-eave)+pad*.72);
        else p.x=s*(eave-pad);
      }
      if(z>-42) p.z=min(p.z,-Math.sqrt(max(0,(46.2+arc)**2-p.x*p.x)));
      return p;
    }
    function sprayPad(o,a,th,rk,hu,ly,sc=1){
      const yaw=th+(ly%2?1:-1)*(.36+.6*ly)+(random()-.5)*.4,dp=-.24+.3*rk+(random()-.5)*.26;
      const sp=min(3.68,(2.35+random()*1.25)*(h<28?.86:h<34?.95:1)*sc);
      const m=new M().makeRotationFromEuler(new THREE.Euler(dp-PI*.5,-PI*.5-yaw,(random()-.5)*.38,'YXZ'));
      const p=o.clone().lerp(a,ly*.5).add(new V(cos(yaw)*sp*.22-sin(yaw)*(random()-.5)*.8,(random()-.5)*.6+.16*ly,sin(yaw)*sp*.22+cos(yaw)*(random()-.5)*.8));
      m.scale(new V(sp,sp*.96,sp*.88)).setPosition(fit(p,sp*.74,sp*.74));
      const vr=random(),ot=.42+.58*(1-ly);
      fans.push([m,mapleColor(hu+.09*cos(yaw)+.18*(vr-.5)-.08*(1-ot),(.7+.34*vr)*(.78+.26*rk)*(.86+.18*ot))]);
    }
    const pt=(u,v,w,pad=.5,arc=pad)=>fit(new V(x-s*u*spread,h*v,z+w*depthScale),pad,arc);
    const foot=branch(new V(x,0,z),pt(.6,.13,.7,.45,.6),1.16,.76);
    const fork=branch(branch(foot,pt(2.35,.26,-.8,.45,1.4),.78,.55),pt(1.95,.36,.5,.55,2.2),.56,.4);
    if(treeIdx===0) heroFork=fork.clone();
    const arms=[];
    for(let i=0;i<4;i++){
      const wDir=[-5.4,4.2,-2.6,1.6][i],uMul=[.78,1.18,1.12,.52][i],v0=[.41,.47,.54,.61][i],vs=[.055,.095,.11,.13][i];
      const a=branch(fork,pt(3.8*uMul,v0,wDir+lean*2.2,.65,2.5),.33,.21);
      const b=branch(a,pt(7.2*uMul+lean*1.6,v0+vs,wDir*1.3+lean*2.8,.85,2.6),.22,.125);
      arms.push([a,b,branch(b,pt(10.2*uMul+lean*2.2,v0+vs*1.75,wDir*1.4+lean*2.6,1.25,2.6),.13,.048)]);
      const sh=branch(fork.clone().lerp(a,.42),fit(fork.clone().lerp(a,.72).add(new V(-s*1.5*spread,.55,wDir*.32*depthScale)),1.95,2.5),.1,.025);
      const sa=Math.atan2(sh.z-fork.z,sh.x-fork.x),shu=tint+random()*.3-.06;
      for(let k=0;k<4;k++) sprayPad(sh,a,sa,i*.22,shu,k/3,.98);
    }
    for(let i=0;i<count;i++){
      const rank=(i+random()*.4)/count,[a,b,c]=arms[i%4];
      const start=rank<.5 ? a.clone().lerp(b,rank*2) : b.clone().lerp(c,2*rank-1);
      const sweep=-1.15+2.35*((i%5)/4)+(random()-.5)*.5,r=(3.6+random()*3.6)*(1-.28*rank);
      const tip=fit(start.clone().add(new V(-s*(.34+.58*cos(sweep))*r*spread,.45+rank*1.4+random()*1.4,sin(sweep)*r*depthScale)),1.95,2.65);
      const elbow=branch(start,fit(start.clone().lerp(tip,.5).add(new V(-s*.4,.72,(random()-.5)*.8)),1.5,2.6),.15,.08);
      branch(elbow,tip,.082,.028);
      const hue=tint+random()*.34-rank*.12,ba=Math.atan2(tip.z-elbow.z,tip.x-elbow.x);
      for(let k=0;k<2;k++) sprayPad(elbow,start,ba+(k?1.15:-1.15),rank*.8,hue,.6+.25*k,.95);
      for(let j=0;j<3;j++){
        const theta=ba+(j-1)*.82+(random()-.5)*.34,reach=1.35+random()*1.8,anchor=j?tip:elbow.clone().lerp(tip,.65);
        const twig=fit(anchor.clone().add(new V(cos(theta)*reach*spread,random()*1.05-.38,sin(theta)*reach*depthScale)),2.25,2.7);
        branch(anchor,twig,.042,.012);
        for(let k=0;k<5;k++) sprayPad(twig,anchor,theta,rank,hue,k/4,1.04);
      }
    }
  }
  const rowL=shopRows[0];
  function heroFit(p,pad){
    p.z=min(p.z,-14.5-pad*1.15);
    let eave=48;
    for(let i=0;i<7;i++) if(abs(p.z-(7-i*24-2))<14.4+pad) eave=min(eave,rowL[i]-4.83);
    if(-p.x>eave-pad) p.x=-(eave-pad);
    const minR=46.6+pad;
    if(p.x*p.x+p.z*p.z<minR*minR) p.z=-Math.sqrt(max(0,minR*minR-p.x*p.x));
    return p;
  }
  function cluster(anchor,dir,hue,count,spread,lift,sc){
    const baseYaw=Math.atan2(dir.z,dir.x);
    for(let k=0;k<count;k++){
      const f=k/max(1,count-1);
      const yaw=baseYaw+(k%2?1:-1)*(.28+.85*f)+(random()-.5)*.45;
      const pitch=-.32+.57*f+(random()-.5)*.71;
      const sp=min(3.74,(2.46+random()*1.48)*sc);
      const m=new M().makeRotationFromEuler(new THREE.Euler(pitch-PI*.5,-PI*.5-yaw,(random()-.5)*.34,'YXZ'));
      const offset=new V(cos(yaw)*spread*(.22+.86*f)-sin(yaw)*(random()-.5)*1.1,lift*1.9*(f-.4)+(random()-.5)*1.28,sin(yaw)*spread*(.35+.65*f)+cos(yaw)*(random()-.5)*.9);
      const pos=heroFit(anchor.clone().add(offset),sp*.74);
      if(k%3===1) branch(anchor,pos,.092,.023);
      m.scale(new V(sp,sp*.94,sp*.86)).setPosition(pos);
      const vr=random(),edge=smooth(.2,.95,f);
      const h=THREE.MathUtils.clamp(hue+.24*edge+.18*(vr-.5),.18,.92);
      const lt=THREE.MathUtils.clamp((.84+.24*vr)*(.9+.16*edge),.62,1.12);
      const col=mapleColor(h,lt);
      if(col.r>.72) col.multiplyScalar(.72/col.r);
      fans.push([m,col]);
    }
  }
  const elbows=new Map();
  function limb(a,b,r0,r1){
    const bend=a.clone().lerp(b,.56);
    bend.y+=.67*sin(b.x*.38-b.z*.54);
    bend.x+=.39*sin(a.y*1.5);
    bend.z-=.64*cos(b.y*.66);
    elbows.set(b,bend);
    const joint=r0*.38+r1*.62;
    branch(a,bend,r0,joint);
    return branch(bend,b,joint*1.07,r1);
  }
  const b1=limb(heroFork,new V(-34.6,23.6,-36.8),0.79,0.63);
  const b2=limb(b1,new V(-27.4,29.8,-43.0),0.64,0.51);
  const b3=limb(b2,new V(-18.6,30.8,-47.4),0.51,0.397);
  const b4=limb(b3,new V(-10.4,27.8,-49.8),0.397,0.275);
  const b5=limb(b4,new V(-3.2,24.4,-50.8),0.275,0.103);
  const l1=limb(b2,new V(-23.4,23.8,-45.2),0.34,0.265);
  const l2=limb(l1,new V(-15.8,19.8,-48.6),0.28,0.202);
  const l3=limb(l2,new V(-7.4,17.6,-50.4),0.22,0.175);
  const l4=limb(l3,new V(-3.6,15.8,-51.0),0.175,0.084);
  const u1=limb(b2,new V(-22.8,36.2,-45.4),0.365,0.27);
  const u2=limb(u1,new V(-14.8,39.8,-49.0),0.27,0.215);
  const u3=limb(u2,new V(-7.6,38.4,-50.6),0.22,0.146);
  const u4=limb(u3,new V(-3.2,35.8,-51.4),0.146,0.066);
  const n1=limb(b1,new V(-35.1,21.7,-33.4),0.297,0.174);
  const n2=limb(n1,new V(-36.2,19.5,-32.4),0.17,0.066);
  const twigs=[
    [b2,new V(-29.8,33.2,-41.8),new V(1,.2,-.3),.44,12,2.1,.85,1.02],
    [b3,new V(-19.8,34.0,-47.2),new V(1,.1,-.3),.38,14,2.4,.95,1.04],
    [b4,new V(-10.8,30.4,-49.8),new V(1,-.1,-.2),.50,15,2.3,.9,1.02],
    [b5,new V(-2.2,25.6,-51.0),new V(1,-.2,-.1),.56,12,2.0,.75,.96],
    [l1,new V(-24.2,21.6,-44.8),new V(.9,-.3,-.3),.42,10,1.9,.65,.95],
    [l2,new V(-15.6,17.8,-48.8),new V(1,-.25,-.2),.52,13,2.1,.75,.98],
    [l3,new V(-6.8,16.2,-50.6),new V(1,-.2,-.15),.58,12,2.0,.7,.94],
    [l4,new V(-2.6,14.8,-51.2),new V(1,-.2,-.1),.64,8,1.5,.5,.86],
    [u2,new V(-14.2,42.2,-49.2),new V(.9,.2,-.2),.46,13,2.2,.95,1.02],
    [u3,new V(-6.8,40.4,-50.8),new V(1,-.1,-.15),.56,12,2.0,.8,.96],
    [u4,new V(-2.2,36.6,-51.5),new V(1,-.2,-.1),.64,8,1.6,.6,.88],
    [n1,new V(-34.3,24.1,-34.6),new V(-.3,.2,.9),.40,10,1.8,.75,.98],
    [n2,new V(-34.5,18.9,-34.8),new V(.4,-.2,.8),.54,11,1.7,.65,.94],
  ];
  for(const [base,tip,dir,hue,cnt,spr,lift,sc] of twigs){
    const t=heroFit(tip.clone(),1.4);
    branch(base,t,.156,.091);
    const sub=heroFit(t.clone().add(new V(dir.x*1.4,dir.y*.9-.35,dir.z*1.1)),1.6);
    branch(t,sub,.095,.035);
    cluster(t,dir,hue,cnt,spr,lift,sc);
    if(base.x>-31){
      const extension=new V(2.7*sin(t.x),2.25*cos(t.y*.61),-1.9);
      const split=heroFit(base.clone().lerp(t,.31).add(extension),1.52);
      branch(base,split,.136,.055);
      cluster(split,dir,hue-.14,6,2.32,lift,sc*.94);
    }
  }
  const sprays=[
    [b1,b2,.28],[b2,b3,.37],[b3,b4,.49],[b4,b5,.55],
    [b2,l1,.26],[l1,l2,.43],[l2,l3,.54],[l3,l4,.65],
    [b2,u1,.32],[u1,u2,.47],[u2,u3,.54],[u3,u4,.48]
  ];
  for(const [i,[from,to,hue]] of sprays.entries()){
    const bend=elbows.get(to);
    const phase=2.4*i+.27;
    const sweep=Math.atan2(to.z-from.z,to.x-from.x);
    for(let k=0;k<3;k++){
      const s=phase+k*2.22;
      const frac=.19+k*.31+.067*sin(s);
      const stem=frac<=.56 ? from.clone().lerp(bend,frac/.56) : bend.clone().lerp(to,(frac-.56)/.44);
      const yaw=sweep+.95*cos(s);
      const reach=1.15+.65*sin(1.3*s);
      const v=new V(cos(yaw)*reach,.82*sin(s)+.35,sin(yaw)*reach-.38);
      const joint=heroFit(stem.clone().add(v),1.45);
      branch(stem,joint,.065,.022);
      for(let j=0;j<4;j++){
        const az=yaw+((j%2)*2-1)*(.46+.185*j);
        const size=2.82+.66*cos(s+j*3.1);
        const dy=.57*sin(1.5*s+j*1.82)-.11;
        const end=new V(cos(az),dy,sin(az)).multiplyScalar(size*(.38+(j>1?.15:0)));
        const center=heroFit(joint.clone().add(end),size*.75);
        const tilt=new THREE.Euler(Math.atan(dy)-PI*.5,-PI*.5-az,.34*cos(s+j),'YXZ');
        const matrix=new M().makeRotationFromEuler(tilt).scale(new V(size,size,.93*size)).setPosition(center);
        fans.push([matrix,mapleColor(hue+.16*sin(j*1.42+phase),.82+.14*cos(1.4*s+j))]);
      }
    }
  }
}

function trees(THREE,mapleColor,batch,env) {
  const {random,add,depth,uniforms,finish,atmosphere,instances,lights,tint}=env;
  const fans=[];
  batch('Japanese maple boughs',face=>grow(THREE,mapleColor,face,random,fans));
  const leaves=leafTexture(THREE,false);
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,leaves:{value:leaves},lights:{value:lights},glow:{value:new THREE.Color(tint==='cool'?0x47daff:0xffa04d)}},side:THREE.DoubleSide,
    vertexShader:env.perspective+`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord;
      uniform float clock;
      uniform vec4 lights[5];
      void main(){
        coord=uv;
        ink=instanceColor;
        leafNormal=normalize(mat3(instanceMatrix)*normal);
        p=(instanceMatrix*vec4(position,1.)).xyz;
        float tip=smoothstep(.06,1.,uv.y),sway=smoothstep(9.,36.,p.y)*(.14+.86*tip);
        float gust=sin(.86*clock+.06*p.x+.08*p.z),swell=sin(1.48*clock+.11*p.x-.07*p.z),fl=sin(2.45*clock+.34*p.x+.27*p.z);
        p.xz+=vec2(.88,.38)*(.22*gust+.085*swell+.042*fl*tip)*sway+vec2(-.38,.88)*(.048*fl*tip*sway);
        p.y+=(.06*sin(1.9*clock+.31*p.x+.23*p.z)-.055*tip*pow(.5+.5*sin(3.1*clock+p.x*1.4+p.z*1.1),6.))*sway;
        beam=vec4(0.,0.,0.,0.);
        for(int i=0;i<5;i++){
          vec4 l=lights[i];
          vec3 toL=vec3(l.x,l.w,l.y)-p;
          float d2=dot(toL,toL);
          float q=1./(1.+.0018*d2);
          beam+=vec4(toL,1.)*(l.z*q*q);
        }
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord;
      uniform sampler2D leaves;
      uniform vec3 glow;
      ${atmosphere}
      void main(){
        vec4 mask=texture2D(leaves,coord);
        if(mask.a<mix(.44,.2,clamp(log2(max(length(fwidth(coord)*256.),1.))*.25,0.,1.))) discard;
        float openSky=exposure(p);
        vec3 n=normalize(leafNormal),eye=normalize(viewer-p),vn=dot(n,eye)<0.?-n:n,sun=vec3(-.42,.81,.4);
        vec3 gr=fleck(p.xz*.38+p.y*.27).rgb;
        float ambient=gr.r,top=smoothstep(-.35,.85,n.y);
        vec3 leaf=mask.rgb;
        float blade=smoothstep(.04,.22,leaf.g),ao=mix(.64,1.08,smoothstep(.06,.84,coord.y))*(.74+.26*top);
        float nearBough=(1.-smoothstep(44.,68.,length(p.xz)))*(1.-smoothstep(-40.,-4.,p.z));
        float goldEdge=smoothstep(.54,.95,leaf.g)*blade;
        vec3 trans=mix(vec3(.74,.17,.04),mix(vec3(.92,.54,.1),vec3(.44,.48,.13),smoothstep(.64,.96,leaf.b)),smoothstep(.24,.78,leaf.b));
        vec3 vermilion=ink*mix(vec3(1.),.56+trans*1.18,.46)*(.34+.78*leaf.r)*ao;
        vermilion=mix(vermilion,vermilion*.72+vec3(.78,.42,.06),goldEdge*(.28+.34*nearBough));
        vec3 pigment=mix(vec3(.072,.032,.022),vermilion,blade);
        float backlit=pow(clamp(dot(-eye,sun),0.,1.),2.)+max(0.,-dot(n,eye)*dot(n,sun));
        float wax=pow(max(0.,dot(vn,normalize(sun+eye))),24.)*(.5+.5*leaf.r);
        float rim=pow(1.-clamp(dot(vn,eye),0.,1.),3.);
        float bead=pow(fleck(p.xz*.92+vec2(0.,clock*.55)+p.y*.4).g,4.)*top*openSky;
        vec3 cool=vec3(.64,.82,1.16)*(.14+.22*ambient)*(.62+.38*top);
        vec3 ray=vec3(.88,.91,1.)*(.22+.54*(.22+.78*max(0.,dot(n,sun))));
        vec3 c=pigment*(cool+openSky*(ray+trans*leaf.g*(.26+.78*backlit+.34*(1.-top))));
        if(vista.z>0.) {
          float distant=smoothstep(23.,75.,-p.z);
          c+=pigment*(vec3(.36,.22,.05)*(.42+leaf.g)+vec3(.84,.34,.056)*clamp(.78-abs(dot(n,eye)),0.,1.)*openSky*distant*leaf.g)*blade;
          c*=1.-.14*distant*(1.-ambient);
        }
        float lamp=(exp(-.125*abs(p.y-15.5))*smoothstep(7.,24.,abs(p.x))*(.68+.32*cos(p.z*.26+gr.b*2.))+.76*exp(-.00095*dot(p.xz,p.xz)-.055*abs(p.y-20.)))*(1.+.035*sin(clock*2.1+p.z*.19));
        c+=pigment*vec3(.92,.54,.16)*(.22+.72*leaf.g)*mix(1.14,.48,smoothstep(-.55,.45,n.y))*lamp*blade;
        vec3 ld=normalize(beam.xyz+vec3(0.,-.01,.01));
        float lPow=beam.w/(1.+.55*beam.w);
        float lFace=max(0.,dot(vn,ld))*.65+max(0.,-dot(n,eye)*dot(n,ld))*.85*leaf.g+.32*max(0.,-vn.y);
        c+=(pigment+vec3(.24,.11,.02)*goldEdge)*glow*lPow*(.38+.85*lFace)*blade*(.68+.62*nearBough);
        c+=vec3(.94,.52,.11)*goldEdge*nearBough*(.12+.22*rim+.16*openSky);
        c+=vec3(.095,.14,.22)*openSky*(wax+rim*(.24+.34*top)+.52*bead)+vec3(.007,.013,.026)*(.46+ambient);
        gl_FragColor=vec4(veil(c,p),1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=instances('kyoto-canopy',frond(THREE),material,fans.length,tree=>{
    fans.forEach(([m,c],i)=>{
      tree.setMatrixAt(i,m);
      tree.setColorAt(i,c);
      env.light.spray(m,leaves.image);
    });
  });
  add('Autumn maples',mesh,true);
}

function heroShaderSwitch(){
  return HERO_LEAVES.map(([x0,y0,z0,x1,y1,z1,per,ph,fl,sp,sc],i)=>
    `${i?'else ':''}if(hid==${i}){h0=vec3(${x0},${y0},${z0});h1=vec3(${x1},${y1},${z1});hp=vec4(${per},${ph},${fl},${sp});hs=${sc};}`
  ).join('\n');
}

function drift(THREE,mapleColor,{random,instances,add,aloft,depth,uniforms,finish,atmosphere,perspective,tint,lights,rainLevel}){
  const {Vector3:V,Matrix4:M}=THREE;
  const leaf=new THREE.BufferGeometry();
  leaf.setAttribute('position',new THREE.Float32BufferAttribute([-1,.19,-1,0,0,-1,1,.13,-1,-1,.22,1,0,.09,1,1,.2,1],3));
  leaf.setAttribute('uv',new THREE.Float32BufferAttribute([0,0,.5,0,1,0,0,1,.5,1,1,1],2));
  leaf.setIndex([0,1,3,3,1,4,1,2,4,4,2,5]);
  const leaves=leafTexture(THREE,true);
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,leaves:{value:leaves},lights:{value:lights},glow:{value:new THREE.Color(tint==='cool'?0x47daff:0xffa04d)}},side:THREE.DoubleSide,
    vertexShader:perspective+`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord,state;
      varying float heroFlag;
      uniform float clock;
      uniform vec4 lights[5];
      ${rainLevel}
      mat2 rot(float a){float c=cos(a),s=sin(a);return mat2(c,s,-s,c);}
      vec4 falling(vec3 o,float time){
        vec3 h=fract(o*.17);
        float a=fract(o.x+o.z),wide=step(.5,a),side=step(.5,fract(o.y+o.x))*2.-1.;
        float u=fract(h.y+time/(18.+10.*h.z)),t=min(u/.74,1.);
        vec3 bough=vec3(12.+9.*a,15.+8.*h.z+8.*wide+68.*step(.75,a),-52.-22.*h.x*(1.-.7*wide));
        float across=mix(bough.x-(7.+10.*h.z)*t,mix(bough.x,41.+2.*h.z,smoothstep(0.,.6,t))+3.5*smoothstep(.7,1.,t),wide);
        float along=mix(bough.z-3.*t,mix(bough.z,24.+8.*h.y,smoothstep(0.,.8,t)),wide);
        return vec4(side*across,mix(bough.y,.045,t*(.4+1.8*t-1.2*t*t)),along,u);
      }
      void main(){
        coord=uv;
        vec3 o=instanceMatrix[3].xyz,q=position,d;
        float air=0.,wet=0.,fade=1.,isHero=0.;leafNormal=vec3(0.,1.,0.);
        if(o.y>180.){
          isHero=1.;
          int hid=int(floor(o.y-199.5));
          vec3 h0=vec3(-10.4,27.8,-49.8),h1=vec3(-3.5,.042,-4.);
          vec4 hp=vec4(10.6,.28,.54,1.);
          float hs=1.46;
          ${heroShaderSwitch()}
          float u=fract(hp.y+clock/hp.x),s=min(u/hp.z,1.),sp=hp.w;
          air=1.-smoothstep(hp.z-.035,hp.z,u);
          fade=smoothstep(0.,.035,u)*(1.-smoothstep(.9,1.,u));
          float env=sin(3.14159265*s)*(1.-s)*(1.-s);
          float gust=sin(.86*clock+.06*h0.x+.08*h0.z);
          float arc=s*(11.5+3.5*abs(sp))+hp.y*6.283185+clock*.45*sp;
          o=vec3(
            mix(h0.x,h1.x,pow(s,.72))+(1.25*cos(arc)+.55*gust)*env*sp,
            max(h1.y,h1.y+(h0.y-h1.y)*pow(1.-s,1.55)+.6*sin(2.*arc)*env),
            mix(h0.z,h1.z,pow(s,1.85))+(.9*sin(arc)+.35*gust)*env
          );
          float age=max(0.,(u-hp.z)*hp.x);
          float settle=1.-smoothstep(.64,1.,s);
          float sway=settle*settle*smoothstep(0.,.1,s);
          float rock=exp(-age*2.6)*sin(age*15.)*(1.-air)*.015;
          float f=.24+.76*air;
          q.y*=f;
          vec3 n=vec3(-.36*q.x*f,1.,-.12*q.z*f);
          mat2 mz=rot((.88*sin(arc)+.26*gust)*sway+rock);
          mat2 mx=rot((.62*cos(arc*1.18)+.34*sin(2.*arc))*sway+sp*6.283185*smoothstep(.08,.747,s)+rock*.6);
          mat2 my=rot(hp.y*6.283185+sp*(4.8*s+.62*sin(arc)*sway));
          q.xy=mz*q.xy;n.xy=mz*n.xy;
          q.yz=mx*q.yz;n.yz=mx*n.yz;
          q.xz=my*q.xz;n.xz=my*n.xz;
          d=q*(hs*fade);
          wet=1.-air;
          leafNormal=n;
          if(cameraPosition.y<0.) d*=smoothstep(0.,.65,air);
        }else if(o.y>1.){
          vec3 h=fract(o*.17);float a=fract(o.x+o.z),wide=step(.5,a),w=6.283;
          vec4 at=falling(o,clock);float u=at.w,t=min(u/.74,1.);o=at.xyz;
          air=1.-smoothstep(.67,.74,u);fade=1.-smoothstep(.92,1.,u);float sway=air*smoothstep(0.,.14,t);
          float gust=sin(.86*clock+.06*o.x+.08*o.z),ph=t*(9.+7.*a)+h.x*w+clock*(.55+.35*h.z),sp=sin(ph),cp=cos(ph);
          o.z+=(.7*sp+.35*gust)*sway;o.y=max(.045,o.y+.5*sp*cp*sway*(1.-t));
          o.x=clamp(o.x+(1.2*cp+.8*gust)*sway,-22.-28.*wide,22.+28.*wide);
          float f=.28+.72*air,g=.18*gust;q.x*=.9+.2*a;q.y*=f;vec3 n=vec3(-.35*q.x*f,1.,0.);
          mat2 mz=rot((.85*sp+g)*sway),mx=rot(floor(max(0.,4.*a-1.5))*w*smoothstep(0.,.95,t)+(.4*cp+g)*sway),my=rot(h.x*w+t*(8.*a-4.)+.55*sway*cp);
          q.xy=mz*q.xy;n.xy=mz*n.xy;q.yz=mx*q.yz;n.yz=mx*n.yz;q.xz=my*q.xz;n.xz=my*n.xz;
          d=q*((.72+.34*h.z+.5*wide)*smoothstep(0.,.06,u)*fade);leafNormal=n;
          if(cameraPosition.y<0.) d*=smoothstep(0.,.65,air);
          if(cameraPosition.y<0.) d*=1.-smoothstep(28.,34.,abs(o.x));
        }else{
          vec3 plane=landing(o.xz);
          o.y+=plane.x;
          q.y*=.22;d=mat3(instanceMatrix)*q*1.7;
          d.y+=dot(d.xz,plane.yz);
          leafNormal=normalize(vec3(-plane.y,1.,-plane.z));
          if(abs(abs(o.x)-38.1)<.39&&o.z>.39&&o.z<19.){
            float tr=fract((o.z-.39+clock*(1.17+.66*sin(4.2*o.x)))/18.61);wet=1.;
            o.z=.39+tr*18.61;o.x+=.14*sin(o.z*1.42+clock);o.y+=.019*sin(4.2*clock+o.z);
            d.xz=rot(1.36*sin(.89*o.z))*d.xz;d*=1.1*smoothstep(0.,.05,tr)*(1.-smoothstep(.96,1.,tr));
          }
          if(cameraPosition.y<0.&&plane.x==0.) d=vec3(0.);
        }
        p=o+d;ink=instanceColor*(.45+.55*fade);state=vec2(air,wet);heroFlag=isHero;
        vec2 eave=vec2(abs(p.x)-mix(22.,47.5,smoothstep(-68.,10.,p.z)),p.y-12.);
        float lantern=.83*exp(-.0058*dot(eave,eave))*(1.-smoothstep(15.,32.,p.z));
        beam=vec4(vec3(-sign(p.x)*eave.x,-eave.y,0.)*(lantern+.001),lantern);
        for(int i=0;i<5;i++){
          vec4 l=lights[i];
          vec3 toLight=vec3(l.x,l.w,l.y)-p;
          float falloff=1./(1.+.0022*dot(toLight,toLight));
          beam+=vec4(toLight,1.)*(l.z*falloff*falloff);
        }
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord,state;
      varying float heroFlag;
      uniform sampler2D leaves;
      uniform vec3 glow;
      ${atmosphere}
      void main(){
        vec4 mask=texture2D(leaves,coord);
        if(mask.a<.24) discard;
        float openSky=exposure(p);
        vec3 n=normalize(leafNormal),eye=normalize(viewer-p),vn=dot(n,eye)<0.?-n:n,sun=vec3(-.42,.81,.4);
        vec3 leaf=mask.rgb/max(mask.a,.31);
        float blade=smoothstep(.04,.22,leaf.g),air=state.x,wet=max(state.y,smoothstep(.5,.65,fleck(p.xz*.09).r));
        float goldEdge=smoothstep(.54,.94,leaf.g)*blade;
        vec3 wd=normalize(beam.xyz+vec3(0.,.01,0.)),cool=vec3(.64,.82,1.16);
        float lamp=.14+1.96*beam.w/(1.+.82*beam.w);
        vec3 base=mix(vec3(.075,.034,.024),ink*(.46+.78*leaf.r),blade);
        base=mix(base,base*.74+vec3(.82,.45,.07),goldEdge*(.22+.38*heroFlag));
        vec3 pigment=base*mix(.66-.14*wet+.1*heroFlag,1.06+.12*heroFlag,air);
        vec2 h=max(vec2(0.),vec2(dot(vn,normalize(sun+eye)),dot(vn,normalize(wd+eye))));h*=h;h*=h;h*=h;
        float rim=1.-abs(dot(vn,eye)),gl=.09+.18*wet+.08*air+.08*heroFlag;
        vec3 c=pigment*(cool*(.22+.09*vn.y)+openSky*vec3(.88,.91,1.)*(.22+.52*max(0.,dot(vn,sun))))+(pigment+pigment.r*.22+vec3(.22,.11,.02)*goldEdge*heroFlag)*glow*lamp*(.34+.64*max(0.,dot(vn,wd))+air*(.34*max(0.,-vn.y)+(.28+.72*max(0.,-dot(n,eye)*dot(n,wd)))*leaf.g))*(1.+.28*heroFlag);
        c+=cool*openSky*(gl*h.x+air*rim*rim*(.12+.14*heroFlag))+glow*lamp*gl*h.y*(1.+.35*heroFlag);
        c+=vec3(.92,.52,.11)*goldEdge*heroFlag*(.1+.22*air+.18*rim*rim);
        float vein=leaf.b*heroFlag;
        c=mix(c,c*vec3(.46,.53,.41)+vec3(.25,.062,.017)*vein,heroFlag);
        c+=heroFlag*blade*(vec3(.075,.014,.005)+vec3(.32,.126,.029)*goldEdge*air);
        vec3 filtered=veil(c,p);
        gl_FragColor=vec4(filtered,1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const heroColors=[.42,.52,.36,.62,.48,.58],airborne=HERO_LEAVES.length+10;
  const mesh=instances('kyoto-drift',leaf,material,486,scatter=>{
    for(let i=0;i<scatter.count;i++){
      const hero=i<HERO_LEAVES.length,falling=!hero&&i<airborne,afloat=i>=scatter.count-20;
      const underBough=!hero&&!falling&&!afloat&&i<76;
      const x=hero ? HERO_LEAVES[i][0] : afloat ? (i%2 ? -1 : 1)*(37.89+.42*random()) : underBough ? -34+random()*31 : (random()-.5)*79;
      const z=hero ? HERO_LEAVES[i][2] : falling ? -50-random()*28 : afloat ? .4+random()*18.5 : underBough ? -36+random()*32 : 5+random()*51+5*sin(x*.43);
      const y=hero ? 200+i : falling ? 80+random()*44 : .037;
      const m=new M().makeRotationY(random()*tau);
      const r=hero ? .42 : .15+random()**2*.34;
      m.scale(new V(r,r,r)).setPosition(x,y,z);
      scatter.setMatrixAt(i,m);
      const col=hero ? mapleColor(heroColors[i],1.06) : mapleColor(random()**1.46,.56+.39*random());
      if(col.r>.72) col.multiplyScalar(.72/col.r);
      scatter.setColorAt(i,col);
    }
  });
  mesh.frustumCulled=false;
  add('Fallen and drifting momiji',mesh,true);
  aloft('Momiji on the wind',mesh,airborne);
}

export function autumn(THREE,batch,env) {
  const mapleColor=palette(THREE);
  trees(THREE,mapleColor,batch,env);
  drift(THREE,mapleColor,env);
}
