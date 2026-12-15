import { connectLeader } from './leader.js';
export { grain, ridgeRise, ice } from './alpine-optics.js';
export { planting, forest, spruce } from './forest.js';
export { tramway } from './alpine-tram.js';

export const summits = [
  [-89,-29,27,-8,18],[-78,-6,23,14,10],[-74,22,16,8,9],[73,16,18,-14,-7],[82,-35,29,-16,18],
  [-69,-84,35,13,19],[-46,-98,25,-9,14],[-34,-87,19,12,8],[-10,-91,31,-9,18],
  [2,-87,21,5,14],[14,-93,17,-8,17],[39,-92,34,16,15],[62,-82,26,-11,12],
  [-57,-51,18,-16,5],[-38,-58,28,14,14],[-31,-53,20,-3,12],[-21,-60,17,10,13],
  [-45,-54,23,-7,12],[-28,-55,24,9,-7],[-19,-60,19,-6,11],[-6,-94,28,12,8],
  [-16,-89,26,8,8],[-1,-86,24,-9,15],[31,-96,26,-13,9],[47,-86,27,10,3],
  [17,-61,24,-6,16],[28,-58,28,13,-3],[36,-55,21,11,10],[46,-61,20,-5,7],
  [-14,-52,11,-8,6],[4,-54,10,-10,8],[14,-63,18,-6,15],[23,-64,29,12,16],
  [32,-59,23,-7,17],[44,-50,13,7,9],[54,-56,21,13,10],[62,-42,17,-11,13],

  [-93,13,26,15,11],[-82,35,21,-15,12],[-68,49,17,15,-7],
  [-79,61,26,13,-19],[-57,55,15,-21,-11],[-61,85,29,25,-8],
  [-42,81,32,11,-23],[-45,73,21,-14,-9],[-37,64,19,9,-17],
  [-28,85,25,-13,-17],[-18,75,17,-9,-13],[-9,91,31,-14,-8],
  [1,89,27,15,-8],[15,82,21,-9,-9],[29,74,17,18,-14],
  [18,93,25,-18,-21],[34,81,30,-14,-17],[47,74,25,11,-12],
  [52,67,18,-18,-8],[62,79,32,-14,-20],[76,57,23,-17,-18],
  [70,38,17,13,17],[84,27,30,-16,11],[79,8,25,-18,-11],
  [93,-3,29,-14,19],[86,-19,33,-13,19],[-89,-47,29,24,9],
  [99,37,37,-16,-23],[99,17,22,-9,12],[106,2,29,-15,7],[100,-21,30,-11,-14],
  [95,-41,27,11,14],[-96,-26,33,16,-17],[-89,44,33,14,-17],[-86,-52,34,7,14],[91,-53,35,-15,-11],[-97,-11,29,12,18],[-102,14,23,-19,16],[-104,28,26,11,18],
  [-84,-52,29,16,-21],[68,61,28,-17,-18],[-84,37,26,-18,-9],
];

export const sunriseDirection = 'normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise))';

export const snowRoof = `
  if(material==9) {
    vec2 rc=loc.xz-vec2(16.,19.83), cd=loc.xz-vec2(17.69,18.74), md=cd-vec2(.08,0.), wv=vec2(1.1,2.5);
    float rx=abs(rc.x), rf=smoothstep(2.75,3.1,loc.y)*smoothstep(235.,250.,finishData.y);
    float wp=dot(loc.xz,wv)+5.4*patina+1.4*grainSample.g, sw=sin(wp)+.38*sin(2.*wp);
    float cD=length(md*vec2(.92,1.06))-.42-.14*patina-.06*grainSample.r;
    float cC=rf*exp(-max(0.,cD)*6.), tR=rf*smoothstep(.02,.18,cD)*(1.-smoothstep(.22,.5,cD));
    float tC=max(rf*(1.-smoothstep(-.02,.14,cD)),step(5.6,loc.y)*(1.-smoothstep(.21,.34,length(cd))));
    vec2 sD=normalize(-sun.xz);
    float sA=max(0.,dot(cd,sD)), cS=rf*smoothstep(.04,.34,sA)*(1.-smoothstep(2.,2.5,sA))*(1.-smoothstep(.35+.07*sA,.48+.2*sA,abs(cd.x*sD.y-cd.y*sD.x)));
    float eo=rx-2.96+.18*sin(loc.z*2.6+3.8*patina), iD=rf*smoothstep(-.22,.12,eo)*(1.-smoothstep(.32,.68,eo))*(1.-smoothstep(2.7,3.5,abs(rc.y)));
    float lip=rf*smoothstep(-.16,.16,max(rx-3.38,abs(rc.y)-3.34)+.08*sin(loc.z*4.4+loc.x*4.)), ov=smoothstep(.08,.56,N.y);
    vec2 gr=(cos(wp)+.76*cos(2.*wp))*wv*(.17+.1*rf)+grainSample.rb*.38+md*(.74*tR/max(.1,length(md)))
      +rf*vec2(.44*sin(loc.z*1.5+3.*patina)*exp(-4.5*rc.x*rc.x),cos(loc.z*10.1+1.5*patina)*.09*(1.-smoothstep(2.7,3.1,rx)));
    vec3 Ns=normalize(N+vec3(-gr.x,0.,-gr.y)*smoothstep(.25,.7,N.y)*(.5+.5*rf));
    float ndl=dot(Ns,sun), sv=(1.-.78*cS)*(1.-.55*cC)*(.22+.78*ov), lt=smoothstep(-.06,1.25,ndl)*sv, wr=smoothstep(-.38,.44,ndl)*(1.-lt)*sv;
    vec3 sk=mix(vec3(.07,.14,.27),vec3(.23,.36,.6),ov*(.52+.48*max(Ns.y,0.)))*mix(1.,.45,lt);
    float iz=min(1.,iD*.7+tR*.8+rf*smoothstep(.2,.5,cd.x)*exp(-cd.x-7.*cd.y*cd.y));
    rgb=(sk+vec3(.96,.7,.43)*lt+vec3(.38,.17,.12)*wr*(.45+.55*ov))*(.44+.56*ao)*(1.-.42*cS-.44*cC)
      *(.9+.18*patina+.12*sw*(.35+.65*rf)+lip*(.14*ov-.24*(1.-ov)));
    rgb=mix(mix(rgb,rgb*vec3(.62,.78,.96)+vec3(.02,.05,.1)*ov,.56*iz),vec3(.06)+vec3(.05,.04,.03)*lt,.86*tC);
    vec3 H=normalize(sun+V);
    float k=hash(floor(loc.xz*42.+loc.y*16.));
    float gS=smoothstep(.987,1.,k)*(.35+.65*pow(max(0.,dot(normalize(Ns+1.2*vec3(fract(k*71.)-.5,.15,fract(k*137.)-.5)),H)),12.));
    rgb+=(vec3(1.1,.95,.8)*pow(max(0.,dot(Ns,H)),mix(22.,74.,iz))*(.06+.48*iz+.2*tC)*sv
      +(vec3(1.9,1.65,1.3)*(lt+.35*wr)+vec3(.65,.9,1.35)*(.38+.5*iz+.36*lip)*(1.-.6*cS))*gS*1.85)*ov;
    rgb/=1.+.34*max(0.,rgb.r-.82);
    vec3 dp=vec3(rc.x,loc.y-2.,rc.y-3.1), db=dp-vec3(0.,1.7,-.2);
    rgb+=vec3(1.,.38,.08)*(.56*exp(-.5*dot(dp,dp))*(1.-rf)+.34*exp(-.7*dot(db,db))*(1.-.5*ov));
  } else if(material==0) rgb+=vec3(.44,.13,.026);
  else if(material==7 && loc.y>4.) rgb*=mix(.65,1.,smoothstep(4.3,4.8,loc.y));
`;

export const valleyFinish = (cabinX,cabinZ)=>`
  uniform sampler2D shadowField, iceShadow, granite, graniteRelief;
  uniform float iceRise;
  uniform vec2 iceScale;
  uniform vec4 tram;
  uniform vec4 air[4];
  mediump vec3 landingLight(vec3 snow,vec3 normalUp) {
    float scale=air[0].w;
    if(scale<.05)return vec3(0.);
    vec3 f=air[1].xyz, up=air[2].xyz;
    vec3 target=vec3(snow.x,snow.y*air[3].x+air[3].y,snow.z)-air[0].xyz-(3.108*f-.551*up)*scale;
    float d2=dot(target,target);
    if(d2>942.)return vec3(0.);
    vec3 axis=.512*f-.859*up;
    float along=dot(target,axis);
    if(along<=0.)return vec3(0.);
    float radius=along*.269+scale*.783;
    vec3 off=target-along*axis;
    float q=dot(off,off)/(radius*radius);
    float fall=max(0.,-dot(normalUp,axis))*scale*scale*(1.-smoothstep(436.,942.,d2));
    float watts=fall*(.43*exp(-1.28*q)+.21*exp(-4.4*q))/(.49+.0061*d2);
    return vec3(1.15,.864,.55)*watts;
  }
  float umbra(vec3 ray,vec3 axis,float lo,float hi,float radius,vec3 sun,float blur){
    vec3 d=axis-dot(axis,sun)*sun;
    float t=clamp(dot(ray,d)/max(.0001,dot(d,d)),lo,hi);
    return 1.-smoothstep(radius-blur,radius+blur,length(ray-d*t));
  }
  mediump float chopperShade(vec3 snow,vec3 sun) {
    vec3 p=vec3(snow.x,snow.y*air[3].x+air[3].y,snow.z)-air[0].xyz;
    float scale=air[0].w;
    float reach=-dot(p,sun);
    vec3 ray=p+sun*reach;
    if(reach<0. || scale<.05 || dot(ray,ray)>123.)return 0.;
    vec3 f=air[1].xyz, up=air[2].xyz;
    float blur=.129+.0115*reach;
    vec3 boom=f-.113*up;
    float hull=umbra(ray,f,-1.12*scale,1.91*scale,1.11*scale,sun,blur);
    float fuselage=umbra(ray,boom,-7.61*scale,-.78*scale,.302*scale,sun,blur);
    float dark=max(hull,.86*fuselage);
    vec3 fin=ray+7.42*scale*(boom-dot(boom,sun)*sun);
    dark=max(dark,.75*umbra(fin,up,-.84*scale,.78*scale,.377*scale,sun,blur));
    float tilt=dot(up,sun);
    if(abs(tilt)>.025) {
      vec3 disk=p+sun*((1.786*scale-dot(p,up))/tilt);
      vec2 flatBlade=vec2(dot(disk,f),dot(disk,cross(f,up)));
      float c=cos(air[1].w),s=sin(air[1].w);
      vec2 spoke=abs(mat2(c,-s,s,c)*flatBlade);
      float r=length(spoke);
      float width=.184*scale;
      float blade=1.-smoothstep(width-blur,width+blur,min(spoke.x,spoke.y));
      float exposure=mix(.89,.22,air[2].w);
      float span=5.33*scale;
      float sweep=blade*exposure+.075*air[2].w;
      dark=max(dark,sweep*(1.-smoothstep(span-blur,span+blur,r))*smoothstep(.025,.14,abs(tilt)));
    }
    return dark*smoothstep(0.,1.,scale)*(1.-smoothstep(55.,98.,reach));
  }
  mediump float cableShade(vec3 world) {
    vec3 q=tram.xyz-vec3(0.,2.8,0.)-world;
    vec2 ground=q.xz+vec2(1.,-.424)*q.y/.45;
    mediump float qy=q.y, slope=max(0.,qy);
    mediump vec2 fit=abs(ground)-vec2(2.+.066*slope,1.52);
    mediump float width=.64+.072*slope;
    return .73*(1.-smoothstep(-.28,width,max(fit.x,fit.y)))*smoothstep(-1.,1.,qy);
  }
  mediump float landingShadow(mediump vec2 terminal,mediump float elevation,mediump float side) {
    mediump vec2 pier=terminal-side*vec2(2.48,-.74);
    mediump float foot=1.-smoothstep(1.73,2.46,length(pier*vec2(1.23,1.)));
    mediump float len=max(0.,elevation/.45);
    mediump float s=clamp((pier.x-.424*pier.y)*.8476,0.,len);
    mediump float post=1.-smoothstep(1.04,1.79+.038*s,length(pier-vec2(s,-.424*s)));
    mediump vec2 q=abs(terminal-vec2(1.,-.424)*len)-vec2(3.03,1.9);
    mediump float roof=1.-smoothstep(-.37,.48+.029*len,max(q.x,q.y));
    return max(.97*foot,max(.68*post,.77*roof));
  }
  mediump vec2 glacierShade(vec3 q) {
    vec2 uv = (vec2(q.x,q.z+.424*q.x)+vec2(38.,34.))/vec2(104.,58.);
    mediump float border = max(abs(uv.x-.5),abs(uv.y-.5));
    if (border>=.5 || iceRise<=0.) return vec2(0.);
    mediump vec4 sampleIce = textureLod(iceShadow,uv,0.);
    mediump float rise = iceRise;
    mediump float cover = smoothstep(.59*sampleIce.b,.59*sampleIce.b+.38,rise);
    if (cover<=0.) return vec2(0.);
    float stretch = float(sampleIce.a)*.009;
    vec2 off = vec2(-.004,.006+stretch);
    mediump vec4 left = textureLod(iceShadow,uv+off,0.);
    mediump vec4 right = textureLod(iceShadow,uv-off,0.);
    mediump float qy = q.y;
    mediump vec3 levels = vec3(left.g,sampleIce.g,right.g)*32.-qy;
    mediump vec3 blocked = smoothstep(vec3(0.),vec3(1.04+sampleIce.a*.693),levels);
    mediump float contact = .29*(left.r+right.r)+.42*sampleIce.r;
    mediump float shadow = dot(blocked,vec3(.24,.52,.24));
    mediump float fade = 1.-smoothstep(.45,.5,border);
    return vec2(contact,shadow)*(cover*fade);
  }
  vec4 lodgeTracks(vec2 cb) {
    vec2 fw=vec2(0.), sd=vec2(0.);
    float al=0., ac=9., mk=0.;
    float w=cb.y-4.45, m0=-.91+.686*cos(.48*w), dx=cb.x+.91*w-1.43*sin(.48*w);
    if (w>-.8 && w<17.2 && abs(dx)<2.2) {
      float wc=w+dx*m0/(1.+m0*m0), mc=-.91+.686*cos(.48*wc);
      vec2 T=vec2(mc,1.)*inversesqrt(1.+mc*mc), N=vec2(T.y,-T.x);
      float a=dot(vec2(cb.x+.91*wc-1.43*sin(.48*wc),w-wc),N);
      if (abs(a)<.44 && wc>-.35 && wc<16.4) {
        al=1.41*wc-.96*sin(.48*wc); ac=-a; fw=-T; sd=-N;
        mk=smoothstep(-.1,.3,al)*(1.-smoothstep(13.8,19.8,al));
        al=-al;
      }
    }
    if (mk<=0.) {
      for (int k=0;k<2;k++) {
        vec2 r=cb-(k==0?vec2(-5.08,8.34):vec2(1.78,4.1)), f=k==0?vec2(.44,.9):vec2(-.985,.17), s=vec2(f.y,-f.x);
        float l=dot(r,f), a=dot(r,s);
        if (abs(a)<.42 && l>-.12 && l<1.38) {
          al=l+.22; ac=a; fw=f; sd=s;
          mk=smoothstep(-.1,.12,l)*(1.-smoothstep(1.12,1.36,l));
        }
      }
    }
    vec4 res=vec4(0.);
    if (mk>0.) {
      float u=al*1.26, ft=2.*mod(floor(u),2.)-1., sa=.12*ft;
      vec2 r=vec2(ac-.155*ft,(fract(u)-.5)*.79), q=vec2(.99*r.x+sa*r.y,-sa*r.x+.99*r.y);
      if (max(abs(q.x)-.22,abs(q.y)-.36)<0.) {
        vec2 hs=vec2(1.4,1.1), ts=vec2(1.1,.7), hv=(q+vec2(0.,.135))*hs, tv=(q-vec2(.008*ft,.085))*ts;
        float hl=length(hv)+1e-4, tl=length(tv)+1e-4, dH=hl-.094, dT=tl-.096;
        float hm=clamp(.5+(dT-dH)*11.,0.,1.), d=mix(dT,dH,hm)-.045*hm*(1.-hm);
        float tp=clamp((.012-d)*28.,0.,1.), rm=(d-.045)*20., md=exp(-rm*rm);
        vec2 gL=mix(tv/tl*ts,hv/hl*hs,hm)*(1.5*tp*(1.-tp)-.44*rm*md);
        res=vec4(((.99*sd+sa*fw)*gL.x+(.99*fw-sa*sd)*gL.y)*mk,tp*tp*(3.-2.*tp)*mk,md*mk);
      }
    }
    float u=cb.y-4.2, ds=cb.x-2.-.22*u-.72*sin(.29*u);
    if (u>-.2 && u<9.4 && abs(ds)<.5) {
      float g=abs(ds*.95)-.14, ag=abs(g), fd=smoothstep(-.1,.45,u)*(1.-smoothstep(5.8,9.2,u));
      float tp=clamp((.05-ag)*28.,0.,1.), bm=(ag-.08)*24., eb=exp(-bm*bm);
      res.xy+=vec2(.95,-.25)*((.42*tp*(1.-tp)-.16*bm*eb)*sign(ds*g)*fd*.5);
      res.zw=max(res.zw,vec2(.44*tp*tp*(3.-2.*tp),.14*eb)*fd);
    }
    return res;
  }
  mediump vec3 valley(mediump vec3 normalUp, mediump vec3 sun, mediump float rise) {
    vec2 shadowUV = (p.xz+vec2(80.,72.))/vec2(160.,120.);
    mediump float border = max(abs(shadowUV.x-.5),abs(shadowUV.y-.5));
    mediump vec3 occlusion = vec3(0.);
    if (border<.5) {
      mediump vec3 sf = textureLod(shadowField,shadowUV,0.).rgb;
      occlusion = sf*(1.-smoothstep(.48,.5,border));
    }
    vec3 outcrop = (p-vec3(0.,0.,iceScale.y))*iceScale.x;
    mediump vec2 ice = glacierShade(outcrop);
    mediump float mShade = shade, mAcc = accumulation, mBuild = buildup, py = p.y;
    mediump float contact = max(occlusion.x,.81*ice.x);
    mediump float canopy = mix(occlusion.y,occlusion.z,rise);
    mediump float shadeLevel = mShade*(1.-.94*max(canopy,ice.y));
    mediump float farSlope = smoothstep(3.8,10.,py);
    vec3 dpdx = dFdx(p), dpdy = dFdy(p);
    vec3 faceH = normalize(cross(dpdx,dpdy));
    mediump vec3 face = faceH.y<0. ? -faceH : faceH;
    vec2 grainUV = vec2(p.x+.36*p.z+.15*p.y,p.z-.71*p.y);
    mediump float basin = noiseAt(grainUV*.23);
    mediump float flute = noiseAt(grainUV*vec2(1.16,.52)+1.21*basin);
    mediump float wind = noiseAt(grainUV*vec2(.86,3.21)+flute);
    mediump float pack = mAcc*mBuild;
    mediump float comb = 0.;
    float sPh = 0.;
    if (farSlope<1.) {
      sPh = 4.9*grainUV.y-2.77*grainUV.x+5.*basin+1.83*flute;
      mediump float ms = sin(sPh);
      comb = ms*(.32+.68*wind)*(1.-farSlope);
    }
    mediump float cd = comb*(.38+.62*pack);
    mediump vec3 up = normalize(mix(normalUp,face,.19*farSlope+.27*pack)
      +vec3((flute-.5)*.118+.053*cd,0.,(wind-.5)*.118-.105*cd));
    mediump float bank = smoothstep(.14,.76,mAcc+.14*(wind-.5));
    mediump float height = smoothstep(4.,25.,py);
    mediump vec3 color = vec3(0.);
    mediump float bedrock = 0.;
    vec3 bed = p*.047;
    bed.y += .19*bed.x+.27*bed.z;
    vec4 planes = bed.xzyz+.014*vec4(basin,basin,flute,flute);
    vec4 dbedX = dFdx(planes), dbedY = dFdy(planes);
    if (farSlope>0.) {
      mediump vec3 weight = up*up;
      weight *= weight;
      weight *= step(.01*(weight.x+weight.y+weight.z),weight);
      weight /= max(.0001,weight.x+weight.y+weight.z);
      mediump float value = 0.;
      mediump vec3 split = vec3(0.);
      if (weight.x>0.) {
        mediump vec3 r = textureGrad(granite,planes.yz,dbedX.yz,dbedY.yz).rgb;
        mediump vec3 t = textureGrad(graniteRelief,planes.yz,dbedX.yz,dbedY.yz).xyz;
        mediump vec3 e = t*2.-1.;
        value += weight.x*dot(r,vec3(.23,.71,.06));
        split.yz += weight.x*e.yx*step(-.5,e.z);
      }
      if (weight.z>0.) {
        mediump vec3 r = textureGrad(granite,planes.xz,dbedX.xz,dbedY.xz).rgb;
        mediump vec3 t = textureGrad(graniteRelief,planes.xz,dbedX.xz,dbedY.xz).xyz;
        mediump vec3 o = t*2.-1.;
        value += weight.z*dot(r,vec3(.23,.71,.06));
        split.xy += weight.z*o.xy*step(-.5,o.z);
      }
      if (weight.y>0.) {
        mediump vec3 r = textureGrad(granite,planes.xw,dbedX.xw,dbedY.xw).rgb;
        value += weight.y*dot(r,vec3(.23,.71,.06));
      }
      mediump vec3 cliff = normalize(mix(up,face,.19)+1.14*split);
      mediump float shelf = mix(up.y,cliff.y,.59)+.69*(value-.61)+.29*(basin-.5)+.16*(wind-.5)
        +pack*.165+.06*bank-.053-.09*max(0.,-up.x);
      bedrock = farSlope*(1.-smoothstep(.52,.69,shelf+.039*height));
      if (bedrock>0.) {
        mediump float luminance = clamp(.78+3.72*(value-.58),.18,1.63);
        mediump float lit = max(dot(cliff,sun),0.)*shadeLevel;
        color = (vec3(.043,.062,.112)+vec3(.51,.286,.155)*lit)
          *(luminance*mix(vec3(.87,.94,1.),vec3(1.09,.925,.79),basin));
      }
    }
    vec2 cabin = p.xz-vec2(${cabinX},${cabinZ});
    vec2 cb = abs(cabin-vec2(-5.2,8.6));
    mediump float vf = 0., pit = 0., mnd = 0.;
    if (bedrock<1.) {
      if (max(cb.x-13.8,cb.y-13.8)<0.) {
        float vH = smoothstep(0.,2.4,min(13.8-cb.x,13.8-cb.y)), fr = 1.-.22*float(mBuild);
        vf = vH;
        vec4 lt = lodgeTracks(cabin);
        mediump vec2 mg = vec2(-2.77,4.9)*cos(sPh)*(.012*vH*(.35+.65*float(wind)))+lt.xy*(1.5*fr);
        up = normalize(up-vec3(mg.x,0.,mg.y));
        pit = lt.z*fr;
        mnd = lt.w*fr;
      }
      vec2 uv = p.xz+p.y*vec2(.24,.71);
      float crystalH = hash(floor(uv*46.));
      float sparkleH = smoothstep(.995,1.,crystalH);
      mediump float crystal = crystalH, sparkle = sparkleH;
      mediump float flakes = .42*flute+.38*wind+.2*crystal;
      mediump float light = dot(up,sun)+.095*(flakes-.5);
      mediump float warm = smoothstep(.12,1.02,light+.16*(basin-.5))*shadeLevel*(1.-.68*pit);
      mediump float bounce = bank*(.29+.71*mBuild)*(.62+.38*flakes);
      mediump vec3 sky = mix(vec3(.152,.279,.508),vec3(.109,.174,.34),height);
      mediump vec3 powder = sky*(.59+.41*up.y)*(.61+.39*shadeLevel);
      powder += mix(vec3(.78,.525,.36),vec3(1.09,.583,.308),height)*warm;
      powder += vec3(.055,.077,.103)*bounce*(1.-.65*warm);
      powder *= .8+.27*flakes+.11*basin+.047*comb;
      powder /= 1.+.54*max(0.,powder.r-.67);
      powder += vec3(1.21,1.18,1.15)*sparkle*warm*(1.-.85*farSlope);
      if (vf>0.) {
        mediump vec2 mD = cabin-vec2(0.,3.8), mT = cabin-vec2(-5.18,8.05);
        mediump float pool = exp(-.23*dot(mD,mD))*smoothstep(-1.,.27,mD.y), trm = exp(-.65*dot(mT,mT));
        mediump float win = exp(-.21*abs(mD.y)-.29*abs(abs(mD.x)-2.6))*(1.-smoothstep(4.,7.,abs(mD.x)))*smoothstep(-6.8,-4.6,mD.y)*(1.-smoothstep(6.2,12.2,mD.y));
        powder = mix(powder*(1.-.12*min(1.,pool+trm)),powder*vec3(.38,.52,.82)+vec3(.01,.02,.05),.55*pit)
          +mix(vec3(.02,.04,.07),vec3(.08,.07,.05),warm)*mnd+smoothstep(.984,1.,crystal)*vf*(vec3(1.2,1.1,1.)*(.7*warm+.3*mnd)+vec3(.3,.5,.85)*.25)
          +(vec3(1.08,.378,.084)*pool*max(.6,1.-.45*dot(up.xz,mD))+vec3(.372,.121,.023)*win+vec3(.874,.241,.018)*trm*max(.6,1.-.45*dot(up.xz,mT)))*(1.-.45*pit);
      }
      vec2 margin = abs(outcrop.xz+vec2(0.,5.))-vec2(29.,5.);
      if (max(margin.x,margin.y)<14.8) {
        mediump vec2 mOut = max(margin,vec2(0.));
        mediump float cut = length(mOut)-6.8;
        mediump float toe = 1.-smoothstep(-1.3,4.5,cut+5.*(basin-.5)+2.*(flute-.5));
        mediump float mPx = outcrop.x, mIceRise = iceRise;
        toe *= smoothstep(-.04,.24,mIceRise-.59*clamp((mPx+35.)/70.,0.,1.));
        if (toe>0.) {
          mediump float hollow = smoothstep(.21,.84,basin+.38*(flute-.5)+.24*(wind-.5));
          mediump vec3 glaze = mix(vec3(.046,.105,.176),vec3(.173,.289,.471),hollow);
          glaze += vec3(.08,.21,.29)*(warm+.56*smoothstep(.58,.92,flakes));
          vec2 crags = p.xz*vec2(.126,.345)+vec2(.134,-.083)*p.z+.056*flute+.018*wind;
          float ridgeH = min(abs(fract(crags.x)-.5),abs(fract(crags.y+.44*crags.x)-.5));
          mediump float ridge = ridgeH;
          mediump float split = (1.-smoothstep(.008,.047,ridge))*hollow;
          glaze *= 1.-.48*split;
          glaze += vec3(.111,.22,.27)*(1.-smoothstep(.003,.018,abs(ridge-.032)))*hollow*wind;
          powder = mix(powder,glaze,toe*(.29+.58*hollow));
        }
      }
      color = mix(powder,color,bedrock);
    }
    color *= 1.-farSlope*.18*(1.-mShade);
    float r2 = dot(p.xz,p.xz);
    if (r2>1156.) {
      float radius = sqrt(r2);
      mediump float mRad = radius, mNx = -p.x/radius;
      mediump float range = smoothstep(54.,112.,mRad);
      mediump float fog = smoothstep(34.,72.,mRad)*(1.-smoothstep(3.,21.,py+4.*basin));
      mediump float backlight = smoothstep(-.58,.84,mNx);
      mediump vec3 iceFog = mix(vec3(.298,.403,.622),vec3(.581,.473,.548),backlight);
      mediump float air = smoothstep(90.,133.,mRad);
      mediump vec3 mist = mix(iceFog,vec3(.368,.364,.523),air);
      mist += vec3(.139,.061,.025)*air*smoothstep(-5.,25.,py);
      color = mix(color,mist,min(.90,.22*fog+.37*range+.36*air));
    }
    mediump float shadow=0.;
    if (p.z>9. && p.z<55.2) {
      if (p.z<48.2) shadow=cableShade(p);
      if (p.z>8.) {
        vec2 lower=p.xz-vec2(7.65,30.6);
        vec2 upper=p.xz-vec2(-49.35,47.6);
        if (p.x>2. && p.x<36. && p.z<34.2) shadow=max(shadow,landingShadow(lower,8.87-py,1.));
        if (p.x>-56. && p.x<3. && p.z>27. && p.z<51.7) shadow=max(shadow,landingShadow(upper,18.07-py,-1.));
        float d2=min(dot(lower,lower),dot(upper,upper));
        if (d2<45.) {
          mediump float md2=d2;
          color+=vec3(.417,.132,.018)*exp(-.22*md2);
        }
      }
    }
    shadow=max(shadow,chopperShade(p,sun));
    return (color*(1.-.64*shadow)+landingLight(p,normalUp))*(1.-.63*contact);
  }
`;

export function pinSummit(T,kit,label,anchor,w,h) {
  const corners=Array.from({length:4},()=>new T.Vector3());
  const endpoints=[anchor,label.position];
  const line=new T.Line(new T.BufferGeometry().setFromPoints(endpoints),new T.LineBasicMaterial({
    color:0xffe4a4,transparent:true,depthTest:false,depthWrite:false,
  }));
  line.name='Summit leader';
  line.visible=false;
  line.userData.light=true;
  line.raycast=()=>{};
  line.renderOrder=38;
  kit.overlays.add(line);
  return ()=>{
    const {phase}=kit;
    const {passes,config}=phase;
    line.visible=false;
    if (!label.visible || !phase.folded || !config?.tabletop || !passes?.length) return;
    const view=passes[0].camera.position;
    const m=kit.root.matrixWorld;
    const half=config.widthMm*.466;
    const theta=(config.angle-90)*Math.PI/180;
    const s=Math.sin(theta),c=Math.cos(theta);
    const depth=view.y*s+view.z*c;
    const height=view.y*c-view.z*s;
    const floor=phase.floorExtent*phase.scale.value-1.5;
    const top=passes[0].farMm-phase.reservedTop-1;
    const gap=passes[0].nearMm+.6;
    let low=-Infinity,high=Infinity;
    for(let i=0;i<4;i++) {
      const p=corners[i].set(i&1?w/2:-w/2,i&2?h/2:-h/2,0).applyQuaternion(label.quaternion).add(label.position).applyMatrix4(m);
      const a=(s*p.y+c*p.z)/depth;
      const v=p.y*c-p.z*s;
      const move=t=>(t-v+a*(height-t))/(depth+height*(height-t)/depth);
      high=Math.min(high,move(top));
      low=Math.max(low,(p.z-floor+(floor-view.z)*p.y/view.y)/(view.y+(view.z-floor)*view.z/view.y));
      if (config.stripMm) low=Math.max(low,move(gap));
    }
    const lift=Math.max(low,Math.min(high,0));
    const dy=lift*view.z,dz=-lift*view.y;
    let left=-Infinity,right=Infinity;
    for(const p of corners) {
      const f=Math.min((p.y+dy)/view.y,(s*(p.y+dy)+c*(p.z+dz))/depth);
      const offset=view.x*f-p.x;
      left=Math.max(left,offset-half*(1-f));
      right=Math.min(right,offset+half*(1-f));
    }
    const dx=Math.max(left,Math.min(right,0));
    if(!dx&&!lift && Math.abs(label.position.x-anchor.x)<w*.45) return;
    const e=m.elements,k=1/(e[0]*e[0]+e[8]*e[8]);
    label.position.x+=k*(e[0]*dx+e[2]*dz);
    label.position.z+=k*(e[8]*dx+e[10]*dz);
    label.position.y+=dy/e[5];
    if (label.material.opacity>0) {
      connectLeader(line.geometry,endpoints);
      line.material.opacity=.95*label.material.opacity;
      line.visible=true;
    }
  };
}
