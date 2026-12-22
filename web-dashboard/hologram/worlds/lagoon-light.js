const bedBounds=`uniform vec2 aacPaneSize;
attribute vec4 foldedBounds;
float opaqueBed(highp vec3 viewer) {
  if (horizon<=.3 || viewer.y<=25. || max(abs(viewer.x),abs(viewer.z))>=640. || foldedBounds.w>=-78.) return 0.;
  highp float crest=.15,vertical=viewer.y+2.12,h=viewer.y-crest;
  highp vec2 reach=max(abs(viewer.xz-foldedBounds.xy),abs(viewer.xz-foldedBounds.zw));
  highp float s=(viewer.y+crest)*length(vec3(reach,vertical))/vertical;
  highp vec2 pixel=2./(max(aacPaneSize,vec2(1.))*vec2(projectionMatrix[0][0],projectionMatrix[1][1]));
  highp float shift=length(pixel)*s;
  highp float crossing=viewer.z+h*(foldedBounds.w-viewer.z)/vertical;
  return float(shift<h && max(crossing,foldedBounds.w)+shift*s/(h-shift)<=-61.03125);
}
`;

const commonDecl=`
#define H highp
uniform float seconds,flare,flash,turn,sweep;
uniform vec3 circle;
uniform vec3 eye,molten,rise;
precision mediump sampler2D;
uniform sampler2D northsea,sunset,shore,caustic;
varying vec3 localPlace;
uniform sampler2D shoals;
`;

const commonBody=`
precision mediump float;
const H vec2 AZ=vec2(-.43,-.9);
H vec2 shelfUV(H vec2 p){return (p+vec2(70.,26.))*vec2(.0071428571,.0095238095);}
vec2 coral(H vec2 p,H float fold){
  vec4 m=texture2D(shoals,shelfUV(p));
  return fold>.3?m.ba:m.rg;
}
vec3 swell(H vec2 uv){return texture2D(northsea,uv).rgb-.502;}
float pen(float d,float k){
  float t=clamp(.5-d*k,0.,1.);
  return t*t*(3.-2.*t);
}
H float at2(H float y,H float x){
  H float ay=abs(y),ax=abs(x),mx=max(ay,ax),mn=min(ay,ax),mx2=mx*mx,mn2=mn*mn;
  H float r=mn*mx*(mx2+.4145697*mn2)/(mx2*(mx2+.7470861*mn2)+.054*mn2*mn2);
  r=mix(r,1.5707963-r,step(ax,ay));
  r=mix(r,3.1415927-r,step(x,0.));
  return mix(r,-r,float(y<0.));
}
float arcCov(H vec2 v,H float v2){
  if(sweep>=6.283185) return 1.;
  H float u=fract(((v2>1e-10?atan(v.x,-v.y):0.)+turn)*.15915495);
  return pen(float(u*6.283185-sweep),8.3333333);
}
H vec2 pier(H vec2 v){
  v=abs(v);
  return abs(vec2(max(v.x,v.y),min(v.x,v.y))*mat2(.92,.38,-.38,.92));
}
float foot(H vec2 v,float rad,float k){
  H vec2 f=pier(v);
  return pen(length(vec2(float(f.x-18.3),max(0.,float(f.y-1.2))))-rad,k);
}
vec3 opalLight(H vec2 v,H vec2 dx,H vec2 dy,H float b){
  H float v2=dot(v,v),u=fract(((v2>1e-10?at2(v.x,-v.y):0.)+turn)*.15915495);
  if(sweep<6.283185 && u>sweep*.15915495) return vec3(0.);
  H vec2 g=vec2(-v.y,v.x)/max(.0001,6.283185*v2);
  vec4 r=textureGrad(shore,vec2(u,.5),vec2(abs(dot(g,dx))+b,0.),vec2(dot(g,dy),0.));
  return r.rgb*r.a;
}
vec3 prism(H vec2 q){
  H vec2 off=(q-circle.zx)*(1./circle.y),dx=dFdx(off),dy=dFdy(off);
  H float d=abs(length(off)-18.);
  if(d>=19. || sweep<=0.) return vec3(0.);
  return opalLight(off,dx,dy,0.)*exp2(-.6203589*float(d));
}
vec3 dialShadow(H vec2 pos,out H vec3 hit){
  H float ic=1./circle.y,h=rise.x,sn=rise.y,cs=rise.z;
  H float sf=1.+.12*h,isf=1./sf,cw=5.+sf,idy=1./(.67*(cs-sn));
  H vec2 sl=vec2(-.32,-.67*(cs+sn));
  H float sl2=dot(sl,sl),sll=sqrt(sl2);
  float raised=smoothstep(0.,1.4,float(h));
  H vec2 q=(pos-circle.zx)*ic;
  hit=vec3(0.);
  H float al=dot(q,AZ),r2=dot(q,q),l2=r2-al*al;
  if(any(bvec4(sweep<=0.&&h<=0.,l2>676.,al>26.,al<-36.-h*1.15))) return vec3(0.);
  float ct=0.,ms=0.,gl=0.;
  if(sweep>0. && abs(r2-289.-cw*cw)<34.*cw){
    float c=pen(float(abs(sqrt(r2)-17.)-5.),float(.5*isf))*float(isf);
    ct=c>0.?c*arcCov(q,r2):0.;
  }
  H float y0=localPlace.y*ic,py=(y0-h)*cs+q.y*sn,pz=(h-y0)*sn+q.y*cs;
  H float a=max(0.,(-.65-py)*idy),b=(4.15-py)*idy;
  H vec2 u=vec2(q.x,pz)+a*sl;
  H float u2=dot(u,u);
  if(raised>0.){
    if(ct<raised && abs(r2-377.5)<230.5) ct=max(ct,raised*foot(q,4.6,.3125));
    H float rb=.35+.03*a,rw=4.2+rb;
    if(abs(u2-289.-rw*rw)<34.*rw) ms=pen(float(abs(sqrt(u2)-17.)-4.2),float(.5/rb));
    if(ms<1.){
      H vec2 q2=q+max(0.,.8-1.1*y0)*AZ;
      if(abs(dot(q2,q2)-357.5)<160.5) ms=max(ms,foot(q2,3.8,1.));
    }
    if(ms<1. && l2<548.){
      bool inR=l2<308.;
      H float r0=inR?sqrt(308.-l2):0.;
      if(r0>al){
        float fs=inR?clamp(float(r0*.06),.35,1.):.35;
        for(int i=0;i<2;i++){
          H float tc=-al+(i==0?-r0:r0),yh=y0+tc*.9,Hy=q.y-tc*.9,cl=h-Hy*sn;
          if(all(bvec3(tc>0.,yh>=-1.,yh<=cl))){
            H vec2 f=pier(vec2(q.x-tc*.43,Hy));
            float bl=float(.35+.03*tc),ib=.5/bl,dx=float(f.x-17.5),dyf=float(f.y)*fs;
            if(max(abs(dx),dyf)<3.15+bl){
              float w=1.35+1.8*pen(float(min(yh,cl-yh)-1.7),.29411765);
              ms=max(ms,pen(length(vec2(dx,dyf))-w,ib));
            }
            if(inR && ms<.9){
              H float ar=sqrt(sqrt(clamp(f.y*.17-.16,0.,1.)));
              ms=max(ms,.9*pen(float(abs(yh-.9-.9*ar*cl)-1.1),ib));
            }
          }
          if(!inR || ms>=1.) break;
        }
      }
    }
    ms*=raised;
  }
  if(sweep>0. && b>0. && (DIAL_T==1 || ms<.92)){
    H float L=b-a,bl=.35+.015*(a+b),oL=21.4+bl,rc=oL+L*sll;
    if(u2<rc*rc){
      H vec2 d=L*sl;
      H float ud=dot(u,d),d2=L*L*sl2,s=clamp(-ud/max(.01,d2),0.,1.),p2=max(0.,u2+s*(2.*ud+s*d2));
      H float m2=max(u2,max(0.,u2+2.*ud+d2)),iL=max(0.,12.6-bl);
      if(all(bvec2(p2<oL*oL,m2>iL*iL))){
        float ib=float(.5/bl),g=pen(float(sqrt(p2)-21.4),ib)*pen(float(12.6-sqrt(m2)),ib);
        H vec2 m=u+.5*d;
        hit=vec3(m,bl);
        gl=g>0.?g*arcCov(m,dot(m,m)):0.;
      }
    }
  }
  return vec3(ct,max(ms,gl*.92),DIAL_T==1?gl*(1.-.7*max(ms,ct)):0.);
}
`;

const shelf=extra=>`
uniform float horizon;
attribute vec3 foldedPlace;
varying vec3 localPlace;
${extra}vec3 shoal() {
  return horizon>.3?foldedPlace:position;
}
`;

const sand=`
#define DIAL_T 1
uniform float horizon;
flat varying vec3 weights;
flat varying float buriedFloor;
varying vec4 uvAB;
varying vec2 uvL;
${commonDecl}
uniform sampler2D stones,sediment;
${commonBody}
void main() {
  if(buriedFloor>.5) {
    gl_FragColor=vec4(0.,0.,0.,1.);
    return;
  }
  H vec2 p=localPlace.xz;
  H float ic=1./circle.y,r=length((p-circle.zx)*ic);
  vec3 sA=swell(uvAB.xy);
  float ly=float(localPlace.y);
  float pool=smoothstep(6.,14.2,float(min(r,32.))),coast=smoothstep(-2.08,.19,ly),exp_=smoothstep(-.31,.22,ly);
  vec3 sB=swell(uvAB.zw+sA.rg*.015);
  vec2 drift=(sA.rg*.69+sB.gr*.21)*(1.-coast);
  H vec2 bed=p+drift,lens=uvL+(drift*.057+sB.rg*.014);
  H vec2 lensX=dFdx(lens)*exp2(-.42),lensY=dFdy(lens)*exp2(-.42);
  vec3 bank=swell(bed*.0063);
  float grain=texture2D(sediment,bed*.157).r,inc=0.;
  if(exp_<1. || abs(r-18.)<19.6){
    vec3 sp=textureGrad(caustic,lens,lensX,lensY).rgb;
    inc=smoothstep(.174,.557,dot(sp*sp,vec3(weights)));
  }
  float st=texture2D(stones,bed*.041+bank.xy*.13).r;
  vec2 rg=coral(bed+bank.rg*.77,horizon);
  float co=clamp((st-.224)*6.3,-.48,.56),sg=clamp((grain-.501)*29.,-.29,.35);
  float rim=smoothstep(.12,.62,rg.g+co*.37+bank.g*.47);
  float reef=max(rim,smoothstep(.061,.34,bank.b+co*.49+.44*bank.g));
  float pyC=float(clamp(p.y,-32.,32.)),ch=smoothstep(-14.,18.,pyC+bank.b*9.);
  float sh=smoothstep(20.,37.,float(min(r,64.))+bank.b*11.+.21*float(min(abs(p.x),128.)))*smoothstep(-8.,25.,pyC);
  vec3 deep=mix(vec3(.003,.041,.082),vec3(.004,.104,.132),ch),bl=vec3(0.);
  if(pool>0.){
    vec3 tide=mix(vec3(.006,.145,.156),vec3(.012,.32,.275),ch);
    vec3 sn=mix(mix(vec3(.126,.219,.179),vec3(.57,.322,.141),coast),vec3(.98,.562,.263),exp_);
    bl=mix(tide,sn,min(1.,.54*sh+coast));
    H float rp=5.2*bed.y+.77*bed.x+6.*bank.r+2.4*bank.b+sin(.55*bed.x);
    bl*=1.+co*.86+sg*.72+.089*float(sin(rp));
    bl+=vec3(.42,.23,.086)*smoothstep(.22,.36,co+.47*sg)*coast;
    vec3 oc=mix(vec3(.003,.024,.036),vec3(.165,.168,.072),smoothstep(-.26,.36,co+.52*bank.r));
    oc+=vec3(.34,.16,.037)*rim*smoothstep(.25,.6,co+sg*.32);
    bl=mix(bl,oc,reef*max(.93-.57*coast,rim*.92))*(1.-rg.r*.79);
  }
  vec3 base=mix(deep*.59,bl,pool);
  H vec3 throughDial;
  vec3 sd=dialShadow(bed,throughDial);
  base*=mix(vec3(1.),vec3(.15,.28,.43),sd.y)*(1.-.78*sd.x);
  H vec3 v=eye-localPlace;
  float cl=smoothstep(.11,.53,float(v.y*inversesqrt(dot(v,v))));
  if(inc>0. && exp_<1.){
    float lt=inc*(.22+.78*cl)*(1.-exp_)*(.98-.68*reef);
    vec3 tt=mix(vec3(.034,.59,.68),vec3(1.6,1.07,.39),sh);
    float fg=pool>0.?pow(inc,1.54):0.;
    base+=lt*(base*1.83+tt*(.11+pool*(.54+fg*.89)))*(1.-.9*sd.y)*(1.-.84*sd.x)*(1.-.77*rg.r);
  }
  H vec2 qx=dFdx(p)*ic,qy=dFdy(p)*ic;
  if(sd.z>.01 && exp_<1.) base+=opalLight(throughDial.xy,qx,qy,throughDial.z*.006)*sd.z*pool*(1.-exp_)*(.02+.23*inc*inc);
  base+=prism(bed)*(.104+.57*inc);
  base=mix(vec3(.002,.024,.061),base,.31+.69*cl);
  gl_FragColor=vec4(base*(.95+.69*float(flash)),1.);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

const ripples=`
uniform mat4 projector;
uniform float seconds;
varying vec3 projected;
varying vec3 sight;
${shelf('')}
varying float depth;
varying vec2 slope;
varying vec4 uvBC;
flat varying vec4 drift;
flat varying float openSky;
void main() {
  vec3 p=shoal();
  float fh=p.y;
  vec2 a=vec2(.493,-.87),b=vec2(.132,.991);
  float f=dot(a,p.xz)*.79+seconds*1.61,g=dot(b,p.xz)*1.14-seconds*1.97;
  float nw=1.-smoothstep(36.,55.,length(position.xz));
  p.y=nw*(.036*sin(f)+.027*sin(g)+.086*smoothstep(-.87,.02,fh)*sin(g*.46));
  depth=p.y-fh;
  slope=-nw*(.02844*a*cos(f)+.03078*b*cos(g));
  localPlace=p;
  openSky=float(horizon>.3 && p.z< -66.);
  vec2 fl=vec2(-.012,.018)*seconds;
  uvBC=vec4(mat2(.029016,.010912,-.027808,.073944)*p.xz-fract(fl.yx*1.13),p.zx*vec2(.176,.084)+fract(fl.yx*1.86));
  drift=vec4(.5+.024*sin(seconds*.0204),horizon>.3?2.4:.63,fract(fl));
  vec4 w=modelMatrix*vec4(p,1.),pr=projector*w;
  projected=vec3(pr.xy*.5+pr.w*.5,pr.w);
  sight=w.xyz-cameraPosition;
  gl_Position=projectionMatrix*viewMatrix*w;
}
`;

const transmission=(atmosphere,sea)=>`
#define DIAL_T 0
${atmosphere}
varying vec3 sight;
${commonDecl}
varying vec3 projected;
varying vec2 slope;
varying float depth;
varying vec4 uvBC;
flat varying vec4 drift;
flat varying float openSky;
uniform sampler2D planar;
uniform float springs;
${commonBody}
H vec3 fastB(H vec2 ray,H float o,H float sc){
  H float arc=at2(max(.000001,abs(ray.x)),-ray.y),s=sign(ray.x);
  if(arc<1.57) return vec3(vec2(photoLongitude(o+sc*s*arc)),step(0.,ray.x));
  H float d=sc*arc;
  return vec3(photoLongitude(o-d),photoLongitude(o+d),.5+.5*s*(1.-smoothstep(2.56,3.14159265,arc)));
}
vec4 seaLight() {
  H vec2 p=localPlace.xz;
  bool fd=horizon>.3;
  H float horizonLine=fd?smoothstep(37.,61.,-p.y):smoothstep(61.,243.,-p.y);
  vec3 at=vec3(0.);
${sea?`#ifdef AAC_METAL
  if(subgroupAny(horizonLine>0. || openSky>.5))
#endif
`:''}  {
    H vec3 outside=atmosphereUV(normalize(skyRay(sight)),seconds);
    H vec2 oX=dFdx(outside.xy),oY=dFdy(outside.xy);
    if(horizonLine>0.) at=atmosphereAt(outside,flash,sunset,oX,oY);
  }
  if(openSky>.5) return vec4(at,1.);
  vec3 a=swell(p*vec2(.013,.027)+drift.zw);
  H float ic=1./circle.y;
  H vec2 q=p-circle.zx;
  H float r=length(q)*ic;
  float lag=smoothstep(6.,14.6,float(min(r,32.)));
  vec3 b=swell(uvBC.xy+.017*a.rg),c=swell(uvBC.zw+.019*b.rg);
  float rh=0.;
  {
    H vec2 reefUV=shelfUV(p+b.gr*1.2),reefX=dFdx(reefUV),reefY=dFdy(reefUV);
    if(p.y>24.){
      vec4 rf=textureGrad(shoals,reefUV,reefX,reefY);
      rh=fd?rf.a:rf.g;
    }
  }
  H vec2 g=(slope+(.212*a.rg+.145*b.rg+.074*c.rg))*float(.57+.43*lag);
  vec3 rim=prism(p+g*1.48);
  H vec3 v=normalize(eye-localPlace),n=normalize(vec3(g.x,1.,g.y)),ray=reflect(-v,n);
  ray=normalize(skyEcho(ray));
  H vec3 bearings=fastB(ray.xz,drift.x,drift.y);
  H float h=.045+max(0.,ray.y)*1.61;
  H vec3 gx=dFdx(vec3(bearings.xy,h)),gy=dFdy(vec3(bearings.xy,h));
  vec3 water=vec3(0.);
  float vis=1.;
  if(horizonLine<1.){
    float inc=1.-clamp(float(dot(n,v)),0.,1.),sq=inc*inc,F=.022+.978*inc*sq*sq;
    H vec2 uv=projected.xy/max(.001,projected.z)+g*vec2(.117,.314)+b.gr*.013,ue=.5-abs(uv-.5);
    float mask=projected.z>0.?smoothstep(.003,.038,float(min(ue.x,ue.y))):0.;
    vec4 reflection=mask>0.?texture2D(planar,uv):vec4(0.);
    float clear=1.-mask*reflection.a;
    vec3 sky=vec3(0.);
    if(clear>0.){
      H float uR=step(1.,bearings.z);
      sky=textureGrad(sunset,vec2(mix(bearings.x,bearings.y,uR),h),mix(gx.xz,gx.yz,uR),mix(gy.xz,gy.yz,uR)).rgb;
      if(all(bvec2(bearings.z>0.,bearings.z<1.))) sky=mix(sky,textureGrad(sunset,vec2(bearings.y,h),gx.yz,gy.yz).rgb,float(bearings.z));
    }
    vec3 ref=sky*clear+mask*reflection.rgb;
    H vec3 throughDial;
    vec3 sd=dialShadow(p+g*.65,throughDial);
    float df=1.-smoothstep(-32.,8.,float(clamp(p.y,-40.,16.))),wv=a.b+.59*b.g+.23*c.b,gY=float(g.y),fc=smoothstep(.019,.135,gY+.11*wv);
    water=mix(vec3(.003,.167,.185),vec3(.004,.052,.107),df)*max(.31,.73+.68*wv+fc*.54)*mix(vec3(1.),vec3(.15,.28,.43),sd.y)*(1.-.78*sd.x);
    water=mix(water,ref*vec3(.56,.74,.96),clamp(.09+F*.63+df*.26+fc*.29,.08,.84));
    H vec2 hot=p-molten.xz,fl=(p-vec2(24.,-20.))*vec2(.68,1.);
    H float h2=dot(hot,hot),f2=dot(fl,fl);
    float sh=1.-smoothstep(.12,1.53,float(clamp(depth,-1.,4.)));
    float sp=(f2<400.?exp2(-.880044*abs(float(sqrt(f2))-2.9)):0.)+(h2<784.?.89*exp2(-.5337972*float(sqrt(h2))):0.);
    bool nr=springs>0. && abs(r-18.5)<8.5,nf=any(bvec4(sh>0.,sp>0.,p.y>24.,nr));
    H float ms=(eye.x-molten.x)/max(1.,eye.z-molten.z),dc=11.;
    if(hot.y>-.61){H float bg=b.g;dc=abs(hot.x-ms*hot.y+g.x*24.+bg*3.3)*.235+.014*abs(hot.y);}
    float cr=0.,mp=0.,fm=0.;
    if(dc<11. || nf){H float cp=p.y*3.1-seconds*2.85+.31*p.x+1.47*a.b+3.2*b.g;cr=float(sin(cp));}
    if(dc<11.){
      float tr=exp2(-1.442695*float(dc))*smoothstep(-.61,1.7,float(clamp(hot.y,-1.,2.)));
      float sk=smoothstep(.036,.158,gY+wv*.17+cr*.078),bo=h2<64.?1.-smoothstep(1.,8.,float(sqrt(h2))):0.;
      mp=tr*(.06+1.54*sk+bo)*(.11+.89*df);
      water+=vec3(5.23,.876,.074)*mp*(.68+.48*float(flare))+vec3(3.21,1.63,.38)*sk*smoothstep(.46,.88,tr);
    }
    float gl=smoothstep(.115,.186,abs(gY)+.17*c.z)*smoothstep(.09,.38,wv)*(1.-.9*sd.y)*(1.-.84*sd.x);
    water+=vec3(3.2,1.91,.65)*gl*(.63+sh)+rim*(.28+.98*fc);
    if(nf){
      float ed=0.,ws=0.,im=0.,fz=sh>0.||p.y>24.?clamp((c.b+b.r)*3.6+.41*cr+.41,0.,1.):0.;
      if(sh>0.){
        float lp=float(depth)+.32*wv+.17*c.r;
        ed=1.-smoothstep(.045,.23,abs(lp-.14));
        ws=1.-smoothstep(.018,.088,abs(lp-.54-.11*cr));
      }
      if(p.y>24.){
        float rn=1.-smoothstep(.045,.22,abs(rh-.42+.12*wv));
        if(rn>0.) im=rn*smoothstep(24.,34.,float(min(p.y,40.)))*(.28+.67*fz)*(.73+.24*float(sin(3.*seconds+p.y)));
      }
      float lc=smoothstep(.09,.37,b.r+c.b+.21*cr+.28*ed);
      fm=clamp((ed*(.29+.62*fz)+lc+.51*ws)*sh+sp*(.17+.92*lc)+im,0.,1.);
      if(nr){
        H vec2 dl=abs(q)*ic;
        H float pl=length(vec2(max(dl.x,dl.y),min(dl.x,dl.y))-vec2(16.214,6.716)),ch=pl+.41*wv+b.r-3.65;
        float sg=float(springs),ac=float(abs(ch)),ct=1.-smoothstep(.08,.57,ac),rp=0.;
        if(ac<3.1 && ct<1.){H float ph=5.*ch-3.1*seconds+cr;rp=smoothstep(.35,.94,float(sin(ph)))*(1.-smoothstep(.7,3.1,ac));}
        fm=max(fm,sg*(.35+.59*lc)*max(ct,.5*rp));
        water*=1.-.68*sg*(1.-smoothstep(3.3,6.9,float(min(pl,10.))));
      }
      water=mix(water,(vec3(.98,.91,.74)+.49*lc)*mix(vec3(1.),vec3(.15,.28,.43),sd.y*.65),fm);
    }
    water=water*mix(vec3(.028,.123,.214),vec3(1.),lag)+float(flash)*vec3(.22,.37,.57)*(.22+.78*lag);
    vis=clamp(.105+.83*F+.54*df+.17*fc+.48*gl+fm+.64*mp,.1,.98);
  }
  if(horizonLine>0.){
    float hl=float(horizonLine);
    water=horizonLine>=1.?at:mix(water,at,hl);
    vis=mix(vis,1.,hl);
  }
  return vec4(water,vis);
}
void main() {
  gl_FragColor=seaLight();
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

const shallowsFor=bed=>({vertexShader:`
${shelf(bed?bedBounds:'')}
uniform vec3 eye;
uniform float seconds;
flat varying vec3 weights;
flat varying float buriedFloor;
varying vec4 uvAB;
varying vec2 uvL;
void main(){
  localPlace=shoal();
${bed?`  buriedFloor=opaqueBed(eye);
`:`  float span=max(abs(eye.x),abs(eye.z));
  float crest=.15, floorDepth=2.12;
  float opaqueBand=62., frontEdge=74.;
  float reach=(eye.y-crest)*(frontEdge-opaqueBand);
  buriedFloor=float(horizon>.3 && localPlace.z< -78. && eye.y>25. && span<640.
    && reach>(span+opaqueBand)*(floorDepth+crest));
`}  vec2 p=localPlace.xz;
  uvAB=vec4(p*.015+fract(seconds*vec2(.01,-.009)),p.yx*.051+fract(seconds*vec2(-.013,.017)));
  uvL=p*.032+fract(seconds*vec2(.006,-.003));
  vec3 shift=vec3(0.,-2.094395,2.094395)+1.13*seconds;
  vec3 w=.5+.5*cos(shift);
  w*=w*w;
  weights=w/dot(w,vec3(1.));
  gl_Position=projectionMatrix*modelViewMatrix*vec4(localPlace,1.);
}
`,fragmentShader:sand});
export const shallows=shallowsFor(false);
export const buriedShallows=shallowsFor(true);
export const surface=(atmosphere,sea)=>({vertexShader:ripples,fragmentShader:transmission(atmosphere,sea)});
