export const gardens=`
  vec3 windows(vec3 image,vec2 pane,vec3 wall,vec3 view,vec3 base,float aa,float frame,float bronze){
    vec2 floorID=floor(pane);
    vec2 f=fract(pane)-.5;
    vec3 key=fract((floorID.xyx+floor(base.xzy+vec3(.51,setback.y+.51,.51)))*vec3(.1207,.2614,.3219));
    key+=dot(key,key.yzx+16.);
    vec3 room=fract((key.xxy+key.yzz)*key.zyx);
    float tilt=max(.22,abs(dot(view,wall)));
    vec2 slope=vec2(view.z*wall.x-view.x*wall.z,-view.y)/tilt;
    vec2 stop=(.5-sign(slope)*f)/max(abs(slope),.01);
    float reach=min(.38,min(stop.x,stop.y));
    vec2 interior=f+reach*slope;
    float shade=.61+.39*smoothstep(-.47,.24,interior.y);
    float blinds=band(interior.y-.43,.12+room.z*.23,aa);
    float light=smoothstep(.62,.83,room.x+bronze*.089);
    float ceiling=band(interior.y-.229,.039,aa);
    float soffit=band(abs(interior.x)-.414,.054,aa);
    vec3 inside=mix(vec3(.036,.114,.179),vec3(.127,.146,.176),room.z)*shade;
    inside+=mix(vec3(1.,.44,.122),vec3(.776,.678,.552),room.y)*light*(.16+.47*ceiling+.26*soffit)*(1.-.76*blinds);
    float topBand=smoothstep(13.,21.,p.y);
    vec3 reflected=mix(image,image*vec3(.71,.94,1.05),.43+.24*room.y);
    float depth=smoothstep(.03,.37,reach);
    inside*=.42+.58*depth;
    float shadeLine=band(f.y-.34,.091,.12+aa);
    reflected*=1.-.36*shadeLine*(.34+.66*bronze);
    float clear=(1.-smoothstep(.11,.32,aa))*(1.-frame);
    vec3 result=mix(reflected,inside,clear*(.57+.26*room.g)*(1.-.56*topBand));
    result+=vec3(.029,.056,.071)*step(.73,room.y)*blinds*clear;
    return result;
  }
vec4 tiers(vec3 u,mat2 tn,float tl,float tr){
vec3 v=vec3(tn*u.xz,u.y+.18*tr).xzy,r=vec3(.6,.35,.6);
vec4 b=vec4(0.,1.,0.,-9.);
for(int i=0;i<7;i++){
float f=float(i),t=step(5.5,f),m=step(2.5,f)*(1.-t),a=f*2.1+m,d=(.45-.1*m)*(1.-t)+.1*tl*t;
vec3 e=(v-vec3(cos(a)*d,.04+.28*m+.5*t+tl*.1*sin(a),sin(a)*d))/r;
float y=e.y<0.?1.3:.9;e.y*=y;
float l=max(1e-4,length(e)),w=1.-l,k=clamp(.5+5.*(w-b.w),0.,1.);
b=vec4(mix(b.xyz,vec3(e.x,e.y*y,e.z)/(r*l),k),mix(b.w,w,k)+.1*k*(1.-k));
}
return b;
}
vec3 gn(vec3 q,vec2 s,float l){return textureLod(grit,(q.xz+q.y*vec2(.67,-.53))*.028+s,l).rgb;}
vec3 canopy(vec3 start,vec3 d,vec3 center,vec3 daylight,vec3 albedo,float px){
center.z+=setback.y;
vec3 h=fract(sin(dot(center,vec3(12.,78.,37.))+vec3(0.,2.,4.))*4375.),hs=dims*.5,ro=start*dims,dm=d*dims,sd=d+step(abs(d),vec3(1e-4))*1e-4,tb=(sign(sd)*.501-start)/sd;
float tr=step(dims.z,1.3),wd=step(2.6,dims.x),tl=(h.y-.5)*.3,ag=mix(h.x*6.28,tl*1.4,tr),dl=max(1e-4,length(dm)),tm=max(0.,min(tb.x,min(tb.y,tb.z)))*dl,lo=clamp(log2(max(1.,px*19.)),0.,4.),wp=clock*.95+center.x*.16-center.z*.14;
mat2 tn=mat2(cos(ag),sin(ag),-sin(ag),cos(ag));
vec2 bz=step(1e-4,abs(clock))*(vec2(.86,.5)*sin(wp)+vec2(-.5,.86)*.3*sin(wp*2.1+h.x*6.));
vec3 rd=dm/dl,wb=vec3(bz.x,0.,bz.y)*hs.x,fp=vec3(tl*.14,-.35+.12*wd-.14*tr,(h.z-.5)*.08)*hs+wb*.006,oa=ro-fp;
vec4 wo=vec4(0.,1.,0.,99.);
float r0=.08+.04*wd-.015*tr,ra=dot(rd,oa);
for(int i=0;i<7;i++){
float f=float(i-1),u=step(2.5,f),a=f*2.1+u;
vec2 x=vec2(cos(a),sin(a))*tn*(.45-.12*u);
vec3 ba=(i==0?vec3(0.,dims.x>2.&&tr<.5?-.73:-.98,0.):vec3(x.x,.04+.25*u+tl*.1*sin(a)-.18*tr,x.y))*hs+wb*(i==0?0.:.025)-fp;
float br=dot(ba,rd),s=clamp((dot(ba,oa)-ra*br)/max(1e-4,dot(ba,ba)-br*br),0.,1.),t=s*br-ra,r=mix(r0*(.75-.15*u),i==0?r0:.04,s);
vec3 q=fp+s*ba,o=ro+t*rd-q;
float k=r*r-dot(o,o);
if(k>0.){float j=t-sqrt(k);if(j>0.&&j<wo.w)wo=vec4(normalize(ro+j*rd-q),j);}
}
vec3 qw=ro,n1=vec3(.5),f=n1;
float dt=min(tm,wo.w)/14.,tp=0.,dp=-1.,th=99.,ga=1.+.25*min(lo,2.5),cl=.5,lf=.5;
for(int i=0;i<14;i++){
float t=(float(i)+.5)*dt;
qw=ro+rd*t;qw-=wb*(.1*smoothstep(-.35,.65,qw.y/hs.y));
float ev=tiers(qw/hs,tn,tl,tr).w,dn=-1.;
if(ev>0.){
n1=clamp((gn(qw,h.xy*4.,lo)-.5)*ga+.5,0.,1.);
f=gn(qw.yzx*2.7,h.yz*4.+bz*.01,lo+1.);
cl=smoothstep(.15,.85,n1.r);lf=smoothstep(.15,.85,f.r);
dn=ev-(.02+.3*(1.-cl)+.25*(1.-lf*(.5+.5*cl)));
}
if(dn>0.){th=i>0?mix(tp,t,clamp(-dp/max(1e-4,dn-dp),0.,1.)):t;break;}
tp=t;dp=dn;
}
if(th>=wo.w){
if(wo.w>tm)discard;
vec3 wh=ro+rd*wo.w;
float sh=.3+.7*smoothstep(-.5,.3,-wh.y/hs.y),sb=max(0.,dot(wo.xyz,daylight)),rm=1.-clamp(dot(wo.xyz,-rd),0.,1.);
return vec3(.03,.02,.01)*(1.+2.2*gn(wh*vec3(5.,1.4,5.),h.xy,lo).r)*(.25+.4*sh+amber*1.2*sb*sh)+amber*.25*rm*rm*(.3+.7*sb);
}
qw=ro+rd*th;qw-=wb*(.1*smoothstep(-.35,.65,qw.y/hs.y));
vec3 uh=qw/hs;
vec4 pd=tiers(uh,tn,tl,tr);
float df=1.-smoothstep(1.8,4.,lo),oc=0.;
vec3 N=normalize(normalize(vec3(pd.xz*tn,pd.y).xzy/hs)+(n1-.5)+(f-.5)*(1.4*df));
for(int i=0;i<2;i++){
vec3 sp=qw+daylight*(hs.y*(.35+.45*float(i)));
oc+=.55*smoothstep(0.,.5,tiers(sp/hs,tn,tl,tr).w-.35*(1.-gn(sp,h.xy*4.,lo+1.).r));
}
float sv=clamp(1.-oc,0.,1.),ht=smoothstep(-.35,.65,uh.y+.15*(n1.b-.5)),ao=(.2+.8*ht)*(.6+.4*cl);
float nd=dot(N,daylight),rm=1.-clamp(dot(N,-rd),0.,1.),bk=clamp(dot(rd,daylight)+.3,0.,1.),wx=max(0.,dot(N,normalize(daylight-rd)));
rm*=rm*sv*(.25+.75*ht);bk=(.2+.8*bk*bk)*sv*(.3+.7*ht);wx*=wx;wx*=wx;
vec3 bc=mix(vec3(.005,.02,.02),albedo*(.9+.4*ht*f.b)+amber*.03*ht*f.b,.2+.8*ao)*(.5+.75*(.5*cl+.5*lf));
return bc*(vec3(.14,.25,.35)*(.3+.7*max(0.,N.y))*(.4+.6*ao)+vec3(1.4,1.,.5)*max(0.,nd*.8+.2)*(.1+.9*sv)+mix(vec3(.3,.55,.08),amber,.25+.45*h.z)*(bk+.55*rm))+amber*(rm*.3+wx*sv*f.b*df*.18+bk*.16*sv);
}
`;

export function arcades(box,beam,stone,iron) {
  const tints=[0x225d39,0x2f7040,0x437c36,0x558333];
  for(const [x,z,dx,dz,count] of [
    [-41,-78,-3,0,7],[-38.45,-81,0,-3,11],[-25,-116,-3,0,4],
    [5,-119.35,3,0,7],[28.47,-103,0,-3,5],[54,-87,3,0,4],
  ]) {
    const a = x+dx*(count-1)/2, b = z+dz*(count-1)/2;
    const yaw = dx?0:Math.PI/2;
    box(a+(dx?0:.24*Math.sign(x)),1.44,b-(dx ? .24 : 0),3*count-.44,1.76,.39,iron,0,yaw,0,25);
    box(a,2.43,b,3*count,.24,1.72,stone,0,yaw);
    box(a,2.65,b,3*count-.2,.21,1.47,0x566848,0,yaw,0,dx?32:33);
    for(let i=0;i<count;i++) {
      const X = x+dx*i, Z = z+dz*i;
      box(X,1.44,Z,.32,1.76,1.07,stone,0,yaw);
      const seed=X*1.45+Z*.74, lean=.34*Math.sin(seed);
      const y=4.99+.68*Math.cos(seed)+.33*Math.sin(3*seed);
      const width=3.64+.53*Math.sin(seed*7), height=2.56+.44*Math.cos(seed*5);
      const bark=0x442f22, fork=[X+(dx?lean:lean*.5),y-.35*height,Z+(dx?0:lean*.7)];
      beam([X,2.74,Z],fork,.19,.18,bark);
      box(fork[0],y,fork[2],width,height,2.45,tints[(i+count)%4],0,yaw+.17*lean,0,24);
      if(i%3===0) {
        const side=lean>0?-1:1, u=X+(dx?side*.97:0), w=Z+(dx?.23:side*.97), v=y-.38;
        beam(fork,[u,v-.57,w],.12,.12,bark);
        box(u,v,w,2.08,1.62,1.67,0x2e633b,0,yaw+.23*side,0,24);
      }
    }
  }
}

export function terraces(box,beam) {
  for(const x of [30,38,46]) {
    for(const h of [6.86,12.72,18.58]) {
      const z=-88.23-.178*(h-2.7);
      box(x,h,z,3.71,.19,.78,0xa4936f,0,0,0,27);
      box(x,h+.24,z+.14,3.42,.28,.41,0x254a39,0,0,0,23);
      for(const s of [-1,1]) box(x+s*1.85,h+.15,z-.13,.17,.63,.69,0x8b6343);
    }
    for(const s of [-1,1]) {
      const u=x+s*2.81;
      box(u,12.79,-93.75,.31,20.23,1.03,0xcca679);
      box(u,4.58,-92.42,.26,3.9,2.26,0x7c5849);
    }
  }
  for(const x of [34,42]) {
    for(const y of [6.87,18.58]) {
      box(x,y,-93.04,3.08,.26,1.89,0xe1ad78);
      box(x,y+.67,-93.04,2.96,1.14,1.71,0x174052,0,0,0,28);
      box(x,y+1.32,-93.04,3.08,.2,1.89,0xe4cead);
      beam([x-1.34,y+.16,-92.13],[x+1.34,y+1.24,-92.13],.09,.09,0xa86c3e);
    }
    box(x,22.68,-94.38,2.78,1.34,2.19,0x264a59,0,0,0,28);
    for(const s of [-1,1]) beam([x+1.41*s,20.26,-93.38],[x,22.08,-93.38],.26,.23,0xe1b57c);
  }
}

export const gardenFinish=`
    } else if(kind==32. || kind==33.) {
      float offset=kind==32. ? .74 : -.68;
      float bed=abs(mod(v.x+.5*dims.x-offset+.1,3.)-1.5);
      shade=.15+.66*smoothstep(.32,1.57,bed+.53*(chips.r-.5));
      pigment*=.68+.42*shade;
      wear=0.;
    } else if(kind==25.) {
      float row=v.x+.5*dims.x-1.28;
      float bay=mod(row,3.)-1.5;
      float arch=length(vec2(bay,max(0.,v.y+.31)));
      float opening=band(arch,1.16,aa)*abs(n.z);
      float tenant=fract(floor(row/3.)*.618+origin.x*.14);
      float across=(ray.x*face.z-ray.z*face.x)*n.z;
      vec2 q=vec2(bay,v.y)-.42*vec2(across,ray.y)/max(.32,dot(face,ray));
      float counter=band(q.y+.41,.115,aa);
      float door=band(q.x,.32,aa);
      float lantern=band(length(vec2(abs(q.x)-.59,q.y-.16)),.156,aa);
      float transom=band(v.y-.36,.051,aa);
      float posts=band(abs(bay)-.36,.058,aa);
      float reveal=smoothstep(-.04,.23,1.09-max(abs(q.x),abs(q.y+.31)));
      vec3 light=mix(vec3(1.,.39,.116),vec3(.84,.74,.52),tenant);
      vec3 fabric=mix(vec3(.43,.071,.028),vec3(.012,.176,.149),step(.48,tenant));
      pigment=mix(vec3(.81,.564,.29),vec3(.019,.038,.053),opening);
      glow=light*(.11+.41*counter+.34*band(q.y,.24,aa))*(1.-.56*door)*reveal;
      glow+=light*lantern*.98+vec3(.05,.118,.15)*door;
      glow*=opening*(1.-.84*max(posts,transom));
      float awning=band(v.y-.574,.145,aa)*opening;
      glow=mix(glow,fabric*(.7+.42*band(bay,.61,aa)),awning);
      glow+=vec3(.326,.221,.107)*band(arch-1.192,.048,aa);
      shade=.34+.56*smoothstep(.08,.49,.88-v.y);
      wear=0.;
    } else if(kind==29.) {
      float strip=band(fract(v.z*.94)-.5,.081,aa*.92);
      float row=abs(local.x-.097);
      float pane=band(row,.146,.012)*band(v.z,3.92,aa);
      float seam=band(fract(v.z*3.4)-.5,.064,aa*3.4);
      float dirt=smoothstep(.27,.71,stain.y+.14*sin(4.2*v.z));
      pigment*=.68+.31*dirt+.24*seam;
      pigment=mix(pigment,vec3(.037,.084,.12),pane);
      glow=(1.-strip)*pane*vec3(.17,.227,.254)*(.62+.39*chips.g);
      glow+=vec3(.31,.208,.119)*max(strip,.78*band(row-.158,.02,aa/dims.x));
      polish=.248;
      wear*=.38;
    } else if(kind==31.) {
      float vent=band(v.x,.81,aa)*band(local.y+.14,.19,.04);
      pigment*=.74+.22*band(fract(v.x*1.6)-.5,.063,aa);
      pigment=mix(pigment,vec3(.044,.047,.049),vent);
      glow=amber*vent*band(fract(8.*local.y)-.5,.19,.13)*.32;
    } else if(kind==30.) {
      float door=band(v.x,.083,aa)+band(fract(v.y*3.)-.5,.061,aa*3.);
      float lit=band(abs(local.x)-.23,.183,aa/dims.x)*band(local.y-.19,.079,aa/dims.y);
      pigment*=.61+.35*door;
      glow=amber*lit*(.36+.25*chips.x)+amber*.045*door;
      wear=0.;
    } else if(kind==27.) {
      glow=amber*band(v.y+.057,.02,aa)*.59;
      wear=0.;
    } else if(kind==28.) {
      float framed=band(fract(v.x*2.71)-.5,.11,.065);
      float room=band(v.y,.36,.12)*(1.-.74*framed);
      glow=amber*(.42+.54*chips.r)*room;
      glow+=vec3(.023,.067,.112)*abs(face.z);
      wear=0.;
`;
