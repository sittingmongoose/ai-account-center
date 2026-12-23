import { keelRock } from './soundings.js';
import { firstSwell, followingSwell, wavePeriod, followingGain, cloudDrift } from './coast-clock.js';
import { shaderFloat } from './motion-phase.js';
import { islandShelf } from './skerry-chart.js';
import { capeShadow } from './cape-shadow.js';
import { coastProfile } from './outer-coast.js';
import { foam } from './cutters.js';

export const seaDistance=`
  uniform highp mat3 horizonRays;
  vec2 moonAim(float loc,float horizon) {
    return vec2(.027*sin(loc+.3)-(horizon>.2?.395:.542),.29-.024*cos(loc));
  }
  vec2 solarAim(float loc,float altitude) {
    return vec2(-.175*sin(loc),.039+.45*max(.0,altitude));
  }
`;

const illumination=`
  uniform float seconds,daylight,twilight,sweepAngle,hour,horizon;
  uniform float fieldMode,dialMode;
  uniform vec3 perspective,sun,lantern;
  ${seaDistance}
  flat varying vec4 eastSun;
  flat varying vec4 lightsAt;
  flat varying vec3 camSky;
  varying vec3 offing;
  varying vec4 projCrest;
  varying vec3 place;
  varying vec4 swellData;
  varying vec4 uvSC;
  varying vec4 uvRS;
  varying vec4 shoreData;
  varying vec4 horizonData;
`;

const vertex=web=>`
  #ifdef AAC_METAL
  out gl_PerVertex { vec4 gl_Position; float gl_ClipDistance[1]; };
  #endif
  uniform mat4 projector;
  ${illumination}
  ${islandShelf}
  ${keelRock}
  vec2 basePos;
  vec3 swellNormal;
  vec3 current;
  void swell(vec2 d,float w,float height,float speed,float pinch,inout vec3 p) {
    float fade=1.-smoothstep(1.19,2.82,dot(abs(d),uv)*w);
    if(fade<=0.)return;
    height*=fade;
    float f=dot(d,basePos+current.xy/(.58+w))*w+seconds*speed;
    float u=sin(f),v=cos(f);
    float hp=height*pinch,hw=height*w;
    p.y+=height*u;
    p.xz+=d*(hp*v);
    swellNormal.xz-=d*(hw*v);
    swellNormal.y-=hp*w*u;
  }
  vec3 aimVec(vec2 a){
    float e=a.y-horizon,c=cos(e);
    return vec3(sin(a.x)*c,sin(e),-cos(a.x)*c);
  }
  void main(){
    vec3 p=position;
    vec2 tide=sin(mat2(.101,-.044,.061,.126)*p.xz+vec2(.145,-.238)*seconds);
    vec2 eddy=sin(mat2(.172,.211,-.147,.088)*p.xz+vec2(.49,.36)*seconds+tide.yx);
    vec2 gulf=sin(mat2(.041,-.076,.061,.023)*p.xz+vec2(-.096,.133)*seconds+.48*eddy);
    basePos=p.xz+2.85*gulf+1.66*tide.yx;
    current.xy=2.42*tide+1.03*eddy+1.21*gulf;
    current.z=.5+.24*tide.x+.14*eddy.y+.12*gulf.y;
    float energy=.28+.71*current.z;
    swellNormal=vec3(0.,1.,0.);
    swell(vec2(.21,-.978),.392,.515*energy,1.94,.88,p);
    swell(vec2(-.374,-.927),.607,.278*energy,2.385,.72,p);
    swell(vec2(.712,-.702),1.061,.142*energy,3.21,.62,p);
    float crest=1.-swellNormal.y;
    swell(vec2(-.823,.568),.785,.263-.094*current.z,2.74,.65,p);
    swell(vec2(.692,.722),1.69,.099,4.02,.55,p);
    swell(vec2(.97,-.243),2.76,.062,5.12,.46,p);
    float calm=smoothstep(30.,135.,length(position.xz));
    float shelter=1.-smoothstep(0.,12.,max(abs(p.x)-36.,abs(p.z-13.)-13.));
    swellNormal=mix(swellNormal,vec3(0.,1.,0.),max(calm*.79,shelter*.52));
    p.y*=(1.-calm*.88)*(1.-.64*shelter);
    place=p;
    swellData=vec4(swellNormal,current.z);
    mat2 wind=mat2(.765,-.644,.644,.765);
    mat2 fetch=mat2(.213,.977,-.977,.213);
    mat2 crosswind=mat2(.97,-.243,.243,.97);
    mat2 ripRot=mat2(-.125,.9921875,-.9921875,-.125);
    uvSC=vec4(
      wind*(fetch*(p.xz+1.25*current.xy)*vec2(.0217,.0143)+seconds*vec2(.063,.008)),
      crosswind*(p.xz+.6875*current.xy)*.046875+seconds*vec2(.0859375,-.0625)
    );
    uvRS=vec4(
      ripRot*(p.xz+.375*current.xy)*.078125,
      fetch*(p.xz+.125*current.xy)*.28125+seconds*vec2(.21875,-.0625)
    );
    float bay=(dialMode*5.2*smoothstep(-23.,-14.,p.x)+fieldMode*2.8)*(1.-smoothstep(1.,10.,p.x))*smoothstep(-6.,0.,p.z);
    float coast=length(vec2(.58*(p.x+10.),p.z+10.+bay))-14.85;
    coast-=smoothstep(-10.,0.,p.z)*(1.+.98*smoothstep(0.,11.,p.x));
    coast=min(coast,length(vec2(p.x+29.,p.z+4.+fieldMode*bay))-8.7);
    vec4 world=modelMatrix*vec4(p,1.);
    vec2 soundings=p.xz;
    if(horizon>.2&&world.z<-28.){
      float b=-28.-world.z;
      soundings-=modelMatrix[0].zx*b*b/(max(.01,17.-b)*dot(modelMatrix[0].xz,modelMatrix[0].xz));
    }
    float cut=min(skerryLip(p.xz),outerSurf(soundings));
    float edge=min(abs(coast),abs(cut));
    coast=min(coast,cut);
    if(dialMode>0.)edge=min(edge,abs(length((p.xz-vec2(-1.,12.4))*vec2(.295,1.))-2.35));
    float wallDist=9.;
    if(fieldMode==0.){
      wallDist=dialMode>0.?abs(length((p.xz-vec2(0.,12.8))*vec2(.4,1.))-10.4):max(abs(p.z-15.6),abs(p.x)-34.);
    }
    float dOut=length((p.xz-vec2(15.55,-6.27))*vec2(.65,1.));
    shoreData=vec4(smoothstep(-1.,3.1,coast),min(edge,90.),min(wallDist,9.),min(dOut,16.));
    vec4 pr=projector*world;
    projCrest=vec4(pr.xy*.5+pr.w*.5,pr.w,crest);
    gl_Position=projectionMatrix*(viewMatrix*world);
    float key=hour*6.2831853;
    vec2 sr=solarAim(key,sun.y),mn=moonAim(key,horizon);
    vec2 east=normalize(modelMatrix[0].xz),beam=vec2(cos(sweepAngle),sin(sweepAngle));
    vec2 along=vec2(east.y,east.x);
    float pLen=length(p.xz);
    if(horizon>.2){
      vec3 waterRay=horizonRays*(world.xyz-cameraPosition);
      vec3 shelf=horizonRays*(vec3(world.x,modelMatrix[3].y,-28.)-cameraPosition);
      offing=vec3(waterRay.x,waterRay.y/shelf.y,17./length(modelMatrix[0].xyz));
      eastSun=vec4(east,sr);
      lightsAt=vec4(mn,beam);
      camSky=vec3(0.);
      float ny=-waterRay.y;
      float vx=-waterRay.z;
      horizonData=vec4(ny,vx,-dot(along,p.xz)-9.,pLen);
      #ifdef AAC_METAL
      gl_ClipDistance[0]=ny-1e-5;${web?`
      #else
      vec3 localUp=vec3(horizonRays[0].y,horizonRays[1].y,horizonRays[2].y)*mat3(modelMatrix);
      vec3 cellSpan=2.*vec3(uv.x,0.,uv.y);
      const vec3 waveSpan=vec3(2.,3.,2.);
      if(ny< -dot(abs(localUp),cellSpan+waveSpan))gl_Position.z=gl_Position.w-ny;`:''}
      #endif
    } else {
      offing=vec3(0.);
      vec3 sA=aimVec(sr);
      eastSun=vec4(east,sr.x,sA.y);
      lightsAt=vec4(sA.xz,beam);
      camSky=aimVec(mn);
      horizonData=vec4(1.,pLen,0.,pLen);
      #ifdef AAC_METAL
      gl_ClipDistance[0]=1.;
      #endif
    }
  }
`;

const fragment=`
  ${capeShadow}
  precision mediump sampler2D;
  uniform sampler2D planar,polar,trade,northsea;
  ${illumination}
  uniform vec2 litStone;
  ${coastProfile}
  ${foam}
  uniform highp mat4 clockFrame;
  uniform highp float lift;
  highp float dialShadow(highp vec3 q) {
    const float liftStart=.5,grazing=.025;
    const vec2 radii=vec2(26.,10.4);
    if(lift<=liftStart||abs(q.x)>85.||q.z>94.||q.z< -25.)return 0.;
    highp vec3 light=mix(vec3(-.35,.79,-.49),sun,smoothstep(.02,.29,sun.y));
    highp vec3 dir=light*mat3(clockFrame);
    if(abs(dir.y)<=grazing)return 0.;
    highp vec3 local=(q-clockFrame[3].xyz)*mat3(clockFrame);
    highp float t=(.89-local.y)*sign(dir.y)/abs(dir.y);
    if(t<=0.||t>=96.)return 0.;
    highp vec2 ray=(local.xz+dir.xz*t-vec2(0.,12.8))/radii;
    highp float r=length(ray);
    highp float offset=abs(r-1.);
    if(offset>.5)return 0.;
    highp float band=offset*max(.01,r)/max(.0001,length(ray/radii));
    highp float pen=.27+.03*t;
    return smoothstep(liftStart,3.,lift)*smoothstep(grazing,.135,abs(dir.y))*(1.-smoothstep(70.,96.,t))*(1.-smoothstep(1.15-pen,1.15+pen,band));
  }

  precision mediump float;
  vec3 spectrum(highp vec2 q){
    return texture2D(northsea,q).rgb-.502;
  }
  ${cloudDrift}
  vec3 seaSky(sampler2D sky,highp vec3 uv,highp vec3 dx,highp vec3 dy,float mixAt){
    if(mixAt<=0.)return overhead(sky,uv.xz,dx.xz,dy.xz);
    if(mixAt>=1.)return overhead(sky,uv.yz,dx.yz,dy.yz);
    return mix(overhead(sky,uv.xz,dx.xz,dy.xz),overhead(sky,uv.yz,dx.yz,dy.yz),mixAt);
  }
  float roller(highp vec2 sea,float octave){
    highp vec2 at=vec2(sea.x*.014*exp2(.22*octave)+.37*octave,sea.y*.0104*exp2(-octave)+seconds*.056*exp2(-.25*octave));
    return textureLod(northsea,at,2.).b-.502;
  }
  vec2 offshore(highp vec2 p,highp vec2 east){
    highp float near=clamp(offing.y,.006,5.);
    highp vec2 sea=vec2(dot(vec2(east.x,-east.y),p)+190.*capeTurn,offing.z*(1./near-1.));
    float octave=max(-2.5,log2(offing.z)-7.4-2.*log2(near)),low=floor(octave),part=octave-low;
    float rows=mix(roller(sea,low),roller(sea,low+1.),part)*inversesqrt(part*part+(1.-part)*(1.-part));
    return vec2(rows,roller(sea*vec2(.43,1.)+vec2(37.,0.),octave+2.3));
  }
  float glitter(highp vec2 d,vec2 spark){
    if(abs(d.x)>.625)return 0.;
    vec2 dh=vec2(d),lh=clamp(dh+spark,-1.,1.);
    vec2 h=dh*vec2(9.368755,3.206997),s=lh*vec2(22.82133,4.624321),f=lh*vec2(74.46959,16.81571);
    vec3 e=min(vec3(dot(h,h),dot(s,s),dot(f,f)),20.);
    return dot(vec3(.033,.231,2.26),exp2(-e));
  }
  float glare(highp vec2 direction,highp float up,highp vec3 aim){
    highp float d=dot(direction,aim.xz)+up*aim.y;
    if(d<=.5)return 0.;
    highp float d2=d*d,d5=d2*d2*d,d10=d5*d5,s=.03*d10*d10;
    if(d>.92){highp float ld=log2(d);s+=.39*exp2(285.*ld)+2.72*exp2(1540.*ld);}
    return s;
  }
  float runout(highp float delay){
    vec2 age=mod(delay+vec2(${shaderFloat(firstSwell)},${shaderFloat(followingSwell)}),${wavePeriod});
    return dot(vec2(1.,${shaderFloat(followingGain)}),smoothstep(0.,.52,age)*(1.-smoothstep(.59,2.93,age)));
  }
  void main(){
    vec3 swell=spectrum(uvSC.xy);
    vec3 chop=spectrum(uvSC.zw);
    highp vec2 p=place.xz,east=eastSun.xy,along=vec2(east.y,east.x);
    highp float negElevH=.5,depth=0.;
    float proximity,reach=1.;
    if(horizon>.2){
      highp float ny=max(0.,horizonData.x),t=ny/max(max(horizonData.y,ny),1e-12),t2=t*t;
      negElevH=t*(.999866+t2*(-.3302995+t2*(.180141+t2*(-.085133+t2*.0208351))));
      depth=max(0.,horizonData.z);
      proximity=smoothstep(0.,.074,float(negElevH));
      reach=smoothstep(0.,.149,float(negElevH));
    } else {
      proximity=1.-smoothstep(44.,208.,float(horizonData.w));
    }
    highp vec3 v=normalize(perspective-place);
    highp vec2 uv=projCrest.xy/projCrest.z,uvE=min(uv,1.-uv);
    float mask=float(projCrest.z>0.)*smoothstep(.002,.048,float(min(uvE.x,uvE.y)));
    highp vec2 rp=uvRS.xy*(1.+.00018310547*depth*depth)+seconds*vec2(.09375,-.0234375);
    vec3 ripple=spectrum(rp+swell.rg*.09375+chop.rg*.046875);
    vec3 small=spectrum(uvRS.zw+chop.rg*.046875+swell.rg*.03125);
    highp vec3 waterRay=vec3(offing.x,-horizonData.xy);
    highp float azimuth=horizon>.2?5.26*asin(clamp(waterRay.x*inversesqrt(dot(waterRay,waterRay)),-1.,1.)):0.;
    vec2 g=swell.rg*mat2(.25,.1875,-.25,.28125)
          +chop.rg*mat2(.3125,-.078125,.078125,.3125)*(.6875+.3125*reach)
          +ripple.rg*mat2(-.03125,.25,-.25,-.03125)*(.375+.625*reach)
          +small.rg*mat2(.03125,.140625,-.140625,.03125)*(.1875+.8125*reach);
    float sN=.0625+.75*reach*reach,sG=.4375+.5625*reach;
    highp vec3 N=normalize(vec3(swellData.x*float(sN)-float(g.x*sG),1.-float(sN)+swellData.y*float(sN),swellData.z*float(sN)-float(g.y*sG)));
    highp float ndv=dot(N,v);
    highp vec3 R=2.*ndv*N-v;
    highp mat2 compass=mat2(east,vec2(-east.y,east.x));
    highp vec2 tilt=compass*N.xz,direction=compass*R.xz;
    vec2 dH=direction;
    float ax=abs(dH.y),ay=abs(dH.x),ta=min(ax,ay)/max(max(ax,ay),1e-4),ta2=ta*ta;
    float arc=ta*(.99987+ta2*(-.32825+ta2*(.1564-ta2*.04262)));
    arc=mix(arc,1.5707963-arc,step(ax,ay));
    arc=mix(arc,3.1415927-arc,step(-dH.y,0.));
    float sgn=mix(1.,-1.,float(dH.x<0.)),signedArc=arc*sgn;
    highp vec2 sx=.72*(arc<1.57?vec2(signedArc):vec2(-arc,arc))-.03;
    highp vec2 se=max(vec2(0.),abs(sx)-.32);
    highp vec3 skyUV=vec3(.5+clamp(sx,-.32,.32)+sign(sx)*(.178*se)/(.178+se),clamp(R.y*1.89,.029,.96));
    highp vec3 skyX=dFdx(skyUV),skyY=dFdy(skyUV);
    #ifndef AAC_METAL
    if(horizon>.2&&horizonData.x<=0.)discard;
    #endif
    float w=.5+.5*sgn*(1.-smoothstep(2.56,3.1415927,arc));
    vec3 clouds=vec3(0.),aurora=vec3(0.);
    if(daylight+twilight>0.)clouds=seaSky(trade,skyUV,skyX,skyY,w);
    if(daylight<1.)aurora=seaSky(polar,skyUV,skyX,skyY,w);
    vec4 image=vec4(0.);
    if(mask>0.){
      highp vec2 blur=vec2(.00054,.0018+.003*abs(chop.b));
      highp vec2 muv=uv+tilt*vec2(.078125,.109375)+vec2(.015625,.0078125)*ripple.rg*(.375+.625*reach);
      vec4 m0=texture2D(planar,muv),m1=texture2D(planar,muv+blur),m2=texture2D(planar,muv-blur);
      image=m0*.57+m1*.27+m2*.16;
    }
    if(horizon<=.2)azimuth=signedArc;
    float solar=0.,lunar=0.;
    vec2 swells=reach<1. ? offshore(p,east) : vec2(0.);
    if(horizon>.2){
      highp vec2 plate=vec2(azimuth,5.26*negElevH);
      vec2 spark=vec2(tilt)*vec2(.25,.875)+vec2(small.x,ripple.y)*(.03125+.046875*reach)+swells.x*vec2(.21,.34)*(1.-reach);
      if(daylight>0.)solar=glitter(plate-eastSun.zw,spark);
      if(daylight<1.)lunar=glitter(plate-lightsAt.xy,spark);
    } else {
      if(daylight>0.)solar=glare(direction,R.y,vec3(lightsAt.x,eastSun.w,lightsAt.y));
      if(daylight<1.)lunar=glare(direction,R.y,camSky);
    }
    vec3 rH=vec3(R),nH=vec3(N);
    vec3 dL=vec3((lantern-place)*.0625),dP=vec3((vec3(-24.,5.,-3.)-place)*.0625);
    float ml=max(0.,dot(rH,dL)),dL2=dot(dL,dL),lamplight=0.,path=0.;
    if(ml*ml>.36*dL2){
      float l=ml*inversesqrt(dL2),l3=l*l*l,l6=l3*l3,l12=l6*l6;
      lamplight=l12*l12*l3;
    }
    float mp=max(0.,dot(rH,dP)),dP2=dot(dP,dP),mp2=mp*mp;
    if(mp2>.72*dP2){
      float q=mp2/dP2,q2=q*q,q5=q2*q2*q,q11=q5*q5*q,q23=q11*q11*q;
      path=q23*q23*q;
    }
    vec4 sd=shoreData;
    float beach=exp2(-.1630245*sd.y),occlusion=sd.x;
    float impact=0.;
    if(sd.w<12.)impact=runout(seconds-.17*float(sd.w)+.34*swell.b)*(1.-smoothstep(1.,12.,sd.w));
    float grazing=1.-clamp(float(ndv),0.,1.),sq=grazing*grazing;
    float fresnel=.021+.979*grazing*sq*sq;
    float face=dot(nH.xz,vec2(-.213,.977));
    float py=place.y,heave=.5625*float(projCrest.w)+.4375*swell.b+.375*chop.b+.125*ripple.b;
    float curl=heave+.15625*face,vein=.6875*chop.b+.5*ripple.b+.375*small.b;
    float cz=swellData.w,day=daylight,dusk=twilight;
    vec3 deep=mix(vec3(.0021,.015,.042),vec3(.005,.0625,.125),day);
    vec3 shallow=mix(vec3(.004,.084,.114),vec3(.008,.3125,.34375),day);
    float roll=clamp(.375+.28125*py+.8125*heave+.5*face,0.,1.25);
    vec3 water=mix(deep,shallow,min(1.,beach*.78+impact+(.15625+.28125*cz)*roll*roll))*(.4375+roll*1.0625);
    vec3 air=mix(vec3(.014,.048,.101)+aurora*.64,vec3(.086,.193,.27)+clouds*.59,day);
    float fiery=0.;
    if(twilight>0.){
      fiery=dusk*exp2(-abs(float(azimuth-eastSun.z))*8.5119);
      air=mix(air,vec3(.091,.117,.248)+clouds.r*vec3(.39,.21,.27),dusk*.74);
      air+=vec3(.89,.297,.076)*fiery*(.34+.69*clouds.r);
    }
    float clearSky=1.-image.a*mask;
    water=mix(water,air*clearSky+image.rgb*mask,min(.94,.105+.84*fresnel));
    water+=mix(vec3(.003,.082,.102),vec3(.014,.25,.21875),day)*smoothstep(.03125,.3125,curl)*clamp(.4375+face+.34*vein,0.,1.)*proximity;
    vec3 gold=mix(vec3(1.1,1.,.86),vec3(1.8,.624,.239),dusk),blue=vec3(.61,.85,1.);
    vec3 shine=mix(blue*lunar,gold*solar,day);
    water+=shine*(.54+.69*day)*clearSky;
    vec2 dp=vec2((p-lantern.xz)*.0625);
    float mb=max(0.,dot(vec2(lightsAt.zw),dp)),dp2=dot(dp,dp),ray=0.;
    if(mb*mb>.72*dp2){
      float c=mb*inversesqrt(dp2),c3=c*c*c,c6=c3*c3,c12=c6*c6,c24=c12*c12,c48=c24*c24;
      ray=c48*c48*c*exp2(-.051937*float(horizonData.w));
    }
    water+=vec3(1.,.413,.101)*((.28*ray+.79*lamplight+1.36*path)*(.24+max(0.,nH.x*3.8)))*(1.-day*.78);
    if(fieldMode==0.){
      highp vec2 fd=p-litStone;
      highp float f2=dot(fd,fd);
      if(f2<900.)water+=vec3(1.54,.48,.04)*exp2(-sqrt(float(f2))*.649213)*(.26+abs(.58*nH.z+swell.b));
    }
    water*=.5+.5*occlusion;
    if(proximity>0.){
      float rockDist=min(sd.y+2.25*swell.b+1.25*vein-.75*py,max(0.,sd.z-.75)*1.5+1.75*swell.b+1.25*vein);
      float shore=1.-smoothstep(.375,5.25,rockDist);
      float wash=.8125*shore+.625*impact;
      float spill=smoothstep(.1875,.40625,curl+.3125*vein+.15625*ripple.b)*min(1.,.125+1.375*cz);
      float amount=max(spill,smoothstep(.25,1.0625,wash+.4375*heave+.5625*vein));
      if(amount>0.){
        float hole=min(abs(.8125*chop.b+.34375*small.b),abs(.8125*ripple.b-.34375*small.b+.03125));
        float froth=clamp(1.1875*amount-2.5*hole,0.,1.);
        vec3 mist=mix(mix(vec3(.21875,.34375,.5),vec3(.75,.9375,1.03125),day),mix(vec3(.46875,.59375,.71875),vec3(1.0625,1.125,1.15625),day),froth)*(.75+.375*max(0.,face)+.25*roll+.375*ripple.b);
        mist+=vec3(.63,.311,.106)*(dusk*.15625+.25*fiery+(1.-day)*(ray+.125*wash*(.375+.625*occlusion)));
        water=mix(water,mist,froth*proximity);
      }
    }
    float eclipse=towerShadow(place);
    if(dialMode>0.)water*=1.-(.36+.21*day)*dialShadow(place)*(.91+.09*clearSky);
    water*=1.-vec3(.77,.69,.53)*eclipse*(.76+.24*clearSky);
    if(horizon<=.2&&horizonData.w>95.){
      vec3 haze=mix(vec3(.005,.013,.024),vec3(.186,.339,.463),day);
      water=mix(water,mix(haze,vec3(.15,.136,.238),dusk*.73),smoothstep(95.,781.,float(horizonData.w)));
    }
    if(horizonData.w>180.)water+=vec3(.004,.011,.019)*smoothstep(180.,1260.,float(horizonData.w));
    if(reach<1.){
      float negElev=negElevH;
      float calmH=smoothstep(.001953125,.053,negElev);
      float swellWave=.4375*swell.b+.625*chop.b+.90625*ripple.b+.3125*small.r+.25*face+.25*(cz-.5)+4.2*swells.x+1.1*swells.y;
      float chopBand=clamp(.5+swellWave*(.3125+.8125*calmH),.0625,1.0625);
      vec3 mist=seaMist(),airlight=mist*mix(vec3(.142,.29,.38),vec3(.116,.244,.355),day);
      if(twilight>0.)airlight=mix(airlight,vec3(.102,.094,.217),dusk*.81)+vec3(.245,.077,.026)*fiery;
      vec3 skyTint=mix(airlight,air*.625+airlight*.375,.375);
      float glintRaw=smoothstep(.203125,.5625,.3125*swell.g+.375*chop.b+.9375*ripple.b+.53125*small.b+.25*face);
      float pathCue=clamp(max(solar,lunar)*2.,0.,1.);
      vec3 farSea=skyTint*(.5+.84375*chopBand)+shine*(.1875+.5625*chopBand)+mix(blue,gold,day)*(glintRaw*(.0390625+.0546875*pathCue)*calmH);
      farSea+=vec3(.004,.013,.019)*(.375+.625*chopBand)*(.5+1.25*cz)*calmH;
      float whitecap=smoothstep(.13,.28,swells.x)*smoothstep(.0,.12,swells.y)*smoothstep(-.03,.2,small.b+.6*ripple.b)*calmH;
      farSea=mix(farSea,mix(vec3(.11,.19,.29),vec3(.72,.9,1.),day)+vec3(.31,.15,.05)*fiery,.62*whitecap);
      water=mix(water,farSea,(1.-reach)*(.6875+.28125*(1.-calmH)));
      water=mix(mist*(.9375+.09375*chopBand)+shine*.25,water,clearOf(5.26*negElev));
      if(negElevH<.019){
        highp float a=azimuth+capeTurn+.005*ripple.g+.003*chop.r;
        highp float ridge=bluff(a);
        float lee=1.-smoothstep(0.,.019,negElev);
        water*=1.-.4*(1.-smoothstep(-.016,.012,2.63*negElev-float(ridge)))*(.75+.4375*chopBand);
        if(ridge>.002){
          highp float lights=village(a,.0025+.008*ripple.b,.0)*smoothstep(.002,.014,ridge);
          water+=vec3(1.34,.58,.223)*float(lights)*(1.-.92*day)*lee*lee*(.04+.28*smoothstep(.1875,.625,chopBand+.3125*ripple.b));
        }
      }
    }
    water=backwash(water,p);
    gl_FragColor=vec4(water,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export const ocean={
  vertexShader:vertex(false),
  fragmentShader:fragment,
  onBeforeCompile(shader){
    shader.vertexShader=vertex(true);
  },
};
