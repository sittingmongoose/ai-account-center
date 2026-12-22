import { capeShadow,moonward } from './cape-shadow.js';
export { ocean, seaDistance } from './atlantic-light.js';
export { convoy } from './cutters.js';

const coastVertex=`
      attribute vec3 paint, finish;
      varying vec3 loc, n, v, finishData;
      flat varying vec3 base;
      uniform float extensionHeight;
      void main() {
        vec3 p=position, axis=normal;
        loc=p;
        finishData=vec3(finish.xy,finish.z*(1./255.));
        base=mix(pow(paint,vec3(2.2)),paint,float(finish.x==5. && finish.y==1.));
        float story=(p.y-1.45)*(1./3.31);
        p.y+=extensionHeight*clamp(story,0.,1.);
        if(story>0. && story<1.) axis.y*=1./(1.+extensionHeight*(1./3.31));
        vec3 normLength=vec3(dot(modelMatrix[0].xyz,modelMatrix[0].xyz),dot(modelMatrix[1].xyz,modelMatrix[1].xyz),dot(modelMatrix[2].xyz,modelMatrix[2].xyz));
        vec3 inverseScale=inversesqrt(normLength);
        axis*=inverseScale;
        if(story<1.){
          vec3 up=vec3(modelMatrix[0].y,modelMatrix[1].y,modelMatrix[2].y)*inverseScale;
          vec3 bisector=(up+vec3(0.,1.,0.))/(1.+up.y);
          float lift=dot(vec2(modelMatrix[0].y,modelMatrix[2].y),p.xz);
          float level=1.-max(0.,story);
          p-=bisector*(level*lift)*inverseScale;
          vec3 gradient=vec3(up.x,0.,up.z)*level;
          if(story>0.) gradient.y=-lift*inverseScale.y/(3.31+extensionHeight);
          axis+=gradient*(dot(bisector,axis)/(1.-dot(bisector,gradient)));
        }
        vec4 world=modelMatrix*vec4(p,1.);
        v=((cameraPosition-world.xyz)*mat3(modelMatrix))*inverseScale;
        n=normalize(axis);
        gl_Position=projectionMatrix*(viewMatrix*world);
      }
    `;

const coastFragment=`
      precision mediump sampler2D;
      uniform sampler2D grain, sky, polar, stoneColor, stoneRelief;
      uniform float daylight, twilight;
      uniform vec3 coastSun;
      varying vec3 loc, n, v, finishData;
      flat varying vec3 base;
      precision mediump float;
      highp float turn(highp float y, highp float x) {
        highp float a=abs(x), b=abs(y), t=min(a,b)/max(max(a,b),1e-6), t2=t*t;
        highp float u=t*(.15903+t2*(-.0511177+t2*(.0232806-t2*.0062059)));
        u=mix(u,.25-u,step(a,b));
        u=mix(u,.5-u,step(x,0.));
        return .5+mix(u,-u,step(y,0.));
      }
      void main() {
        highp vec3 lx=dFdx(loc), ly=dFdy(loc);
        int material=int(finishData.x+.5);
        highp vec3 vh=normalize(v);
        vec3 V=vh, nh=n, N=normalize(nh);
        if(dot(N,V)<0.) N=-N;
        highp vec2 sc=material==6 ? vec2(.7098,8.554) : vec2(1.82);
        highp vec2 tex=vec2(loc.x+.527*loc.z,loc.y-.44*loc.z)*sc;
        highp vec2 tx=vec2(lx.x+.527*lx.z,lx.y-.44*lx.z)*sc;
        highp vec2 ty=vec2(ly.x+.527*ly.z,ly.y-.44*ly.z)*sc;
        vec3 grainSample=textureGrad(grain,tex,tx,ty).rgb-.5;
        float ao=finishData.z, polish;
        vec3 color;
        if(material==7 && finishData.y>2.5) {
          polish=.082;
          N=normalize(N+grainSample*.2479);
          highp float inv=.15915494/max(dot(loc.xz,loc.xz),1e-6);
          highp vec2 uv=vec2(turn(loc.x,loc.z),loc.y*.23+.15);
          highp vec2 mx=vec2((loc.z*lx.x-loc.x*lx.z)*inv,lx.y*.23);
          highp vec2 my=vec2((loc.z*ly.x-loc.x*ly.z)*inv,ly.y*.23);
          vec3 whitewash=textureGrad(stoneColor,uv,mx,my).rgb;
          vec2 relief=textureGrad(stoneRelief,uv,mx,my).rg*2.-1.;
          vec3 tangent=normalize(vec3(n.z,0.,-n.x)+vec3(.00001));
          N=normalize(N+.67*(tangent*relief.x+cross(N,tangent)*relief.y));
          float stone=dot(whitewash,vec3(.25,.67,.08));
          float r=max(0.,.748-stone), rust=r*r*1.4;
          float y=loc.y, soot=smoothstep(4.14,4.77,y), salts=1.-smoothstep(.17,.92,y);
          color=vec3(.948,.898,.836)*((.28+.91*clamp((stone-.31)*1.96,0.,1.))*(.98-.39*soot-.28*salts));
          color*=vec3(1.)-rust*vec3(.41,1.,1.34);
          ao=max(.35,ao);
        } else {
          float patina=textureGrad(grain,tex*(3./14.),tx*(3./14.),ty*(3./14.)).g-.5;
          polish=material==1?.32:.046;
          polish=material==10?.57:polish;
          polish=material==4?.95:polish;
          float wear=material==1?.28:.11;
          wear=material==6?.75:wear;
          wear=material==7?.67:wear;
          N=normalize(N+grainSample*(wear*.37));
          vec3 b=base;
          color=b*clamp(1.+wear*(grainSample.r*1.35+patina*.86),.49,1.35);
        }
        vec3 R=reflect(-V,N);
        highp vec3 rx=dFdx(vec3(R)), ry=dFdy(vec3(R));
        float warm=1.-.9*daylight;
        vec3 rgb;
        if(material==5) {
          rgb=color*((5.4+1.17*warm)*(.016+.984*warm*warm));
        } else {
          float f=1.-max(0.,dot(N,V)); f*=f;
          float fresnel=f*f;
          vec3 sun=normalize(mix(vec3(-.62,.7,.33),coastSun,daylight));
          vec3 direct=mix(vec3(.32,.51,.83),vec3(1.61,1.49,1.35),daylight)+twilight*vec3(1.41,.42,.04);
          vec3 indirect=mix(vec3(.044,.076,.118),vec3(.557,.687,.822),daylight);
          float ground=.66+.34*smoothstep(0.,.39,float(loc.y));
          float lambert=max(0.,dot(sun,N));
          vec3 h=sun+V;
          float ndh=max(.0001,dot(N,h)*inversesqrt(max(dot(h,h),.0001)));
          float light=pow(ndh,14.+104.*polish);
          vec3 diff=color*(direct*lambert+indirect*((.64+.4*N.y)*ao));
          vec3 spec=direct*(light*(.11+polish*.72));
          if(polish>.1) {
            highp vec3 rh=R;
            highp float inv=.15915494/max(dot(rh.xz,rh.xz),1e-4);
            highp vec2 uv=vec2(turn(rh.x,-rh.z),clamp(rh.y+.26,0.,1.));
            highp vec2 sx=vec2((rh.x*rx.z-rh.z*rx.x)*inv,rx.y);
            highp vec2 sy=vec2((rh.x*ry.z-rh.z*ry.x)*inv,ry.y);
            vec3 reflection=vec3(0.);
            if(daylight<1.) reflection=textureGrad(polar,uv,sx,sy).rgb*1.83;
            if(daylight>0.) reflection=mix(reflection,textureGrad(sky,uv,sx,sy).rgb,float(daylight));
            spec+=reflection*mix(vec3(1.),color,.41)*(polish*(.29+fresnel*.95));
            if(material==4) {
              spec+=vec3(.44,.58,.71)*((.18+.41*fresnel)*pow(max(.0001,N.y),1.4));
              diff*=.44;
            }
          }
          rgb=(diff+spec)*((.18+.82*ao)*ground);
          highp vec3 d1=loc-vec3(-.64,.33,.81), d2=loc-vec3(-2.55,.41,.96);
          float balcony=exp2(-5.482241*abs(float(loc.y-5.37)));
          float doorstep=exp2(-3.029660*sqrt(float(dot(d1,d1))));
          float porch=exp2(-2.091908*sqrt(float(dot(d2,d2))));
          float wx=1.-.91*abs(float(loc.x-.44)), spill=0.;
          if(wx>0.) {
            highp vec3 h1=loc-vec3(.36,3.962,.548), l1=loc-vec3(.424,1.94,.646);
            spill=(.115/(float(dot(h1,h1))+.032)+.098/(float(dot(l1,l1))+.026))*wx;
          }
          float right=clamp(.32+N.x*.8+N.z*.18,0.,1.);
          float k=max(0.,dot(R,vec3(.805064,.506892,-.308111)));
          k*=k; k*=k; k*=k; k*=k;
          rgb+=vec3(1.,.472,.137)*warm*(color*(1.19*balcony+2.1*doorstep+1.05*porch+.8*spill)+(.14*balcony+.055*polish)*right+.94*polish*(k*k));
          rgb+=vec3(.084,.17,.24)*(fresnel*(.17+polish)*(.44+.56*ao));
          if(material==1 || material==10) {
            float w=dot(N,vec3(.570274,.80625,.157317))*.5+.5, w2=w*w;
            rgb+=vec3(.62,.275,.061)*(warm*polish*(.046+w2*w2*w2*w*.64));
          }
        }
        gl_FragColor=vec4(rgb,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
      precision highp float;
      precision highp sampler2D;
    `;

export const beacon={vertexShader:coastVertex,fragmentShader:coastFragment};

const vertexShader = `
  uniform float breeze;
  attribute vec3 finish, grainAxis;
  varying vec3 p, surface, eye, slope, veinWeight;
  void main(){
    surface=finish;
    p=position;
    slope=normal;
    vec3 squared=grainAxis*grainAxis;
    vec3 fourth=squared*squared;
    veinWeight=fourth/max(.001,dot(fourth,vec3(1.)));
    if(finish.x==2.) {
      float bend=finish.y*finish.y*(.036+.022*sin(2.8*breeze+position.x*.68+position.z*.94));
      p.x+=bend;
    }
    vec4 view=modelViewMatrix*vec4(p,1.);
    mat3 frame=mat3(modelViewMatrix);
    vec3 scale2=vec3(dot(frame[0],frame[0]),dot(frame[1],frame[1]),dot(frame[2],frame[2]));
    eye=(-view.xyz*frame)/scale2;
    gl_Position=projectionMatrix*view;
  }
`;

const fragmentShader = `
  ${capeShadow}
  uniform highp sampler3D strata;
  uniform sampler2D heights, grain, granite, graniteRelief;
  uniform float daylight, twilight, sweepAngle;
  uniform vec3 sun, lanterns[2], lookout, lantern;
  varying vec3 p, surface, eye, slope, veinWeight;
  float elevation(vec2 q) {
    return textureLod(heights,(q+vec2(32.,23.))/vec2(48.,28.),0.).r*31.875;
  }
  float shadow(vec3 q,vec3 ray,float distanceToSample) {
    vec3 s=q+ray*distanceToSample;
    return smoothstep(.06,.26+.13*distanceToSample,elevation(s.xz)-s.y);
  }
  float joint(float distanceToCut,float width) {
    float aa=max(.0001,fwidth(distanceToCut));
    return (1.-smoothstep(width*.34,width+aa*.58,abs(distanceToCut)))*width/(width+.44*aa);
  }
  float pool(vec3 source,vec3 q,vec3 n,vec3 reflection,float polish) {
    vec3 l=source-q;
    float d=dot(l,l);
    vec3 dir=l*inversesqrt(.001+d);
    float face=max(0.,dot(n,dir));
    float alignment=dot(reflection,dir),spec=0.;
    if(alignment>0.)spec=pow(alignment,24.);
    vec3 mid=q+l*.44;
    float mask=smoothstep(.12,.68,elevation(mid.xz)-mid.y);
    return (.16+face+polish*spec*3.4)*(1.-.81*mask)/(1.+d+.037*d*d);
  }
  vec3 headlandColor(){
    vec3 view=normalize(eye);
    vec3 dx=dFdx(p), dy=dFdy(p);
    vec3 face=normalize(cross(dx,dy));
    float up=max(0.,face.y);
    float kind=surface.x;
    float tint=clamp(surface.z,0.,1.);
    float occlusionLight=clamp(surface.y,0.,1.34);
    vec3 bed=vec3(p.x-.32*p.y,p.y+.22*p.x+.17*p.z,p.z+.13*p.y);
    vec3 field=texture(strata,bed*vec3(.026,.013,.023)).rgb;
    vec3 cracks=texture(strata,bed*vec3(.074,.038,.061)+field*.014).rgb;
    vec3 sand=texture(strata,bed*vec3(.23,.12,.22)+cracks*.025).rgb;
    vec2 uv=vec2(bed.x+.57*p.z,bed.y-.51*p.z);
    vec3 grit=texture2D(grain,uv*.31+cracks.rg*.021,-.6).rgb;
    vec3 chips=texture2D(grain,uv*vec2(.061,.036)+field.gb*.019,-.45).rgb;
    float shear=bed.x+.36*bed.z+.57*field.r+.21*cracks.r+.095*sand.g+.067*chips.r;
    float split=fract(shear*.82+.73*tint)-.5;
    float stratum=fract(.57*bed.y+.28*field.b+.12*cracks.g+.056*sand.r)-.5;
    float vertical=joint(split,.053)*smoothstep(.18,.58,field.g);
    float crosscut=joint(stratum,.032)*smoothstep(.17,.62,cracks.b);
    float fissure=max(vertical,crosscut);
    float patina=smoothstep(.21,.79,field.g+.38*cracks.b+.26*sand.g+.16*grit.r-.41);
    float rough=clamp(.94+.73*(cracks.g-.5)+.69*(sand.b-.5)+.67*(chips.g-.5)+.39*(grit.b-.5),.33,1.76);
    float moss=smoothstep(.66,.99,patina+.5*up-.39+.17*tint)*smoothstep(2.7,6.2,p.y);
    vec3 heath=mix(vec3(.028,.042,.012),vec3(.174,.155,.032),patina);
    vec3 rock=mix(vec3(.058,.076,.096),vec3(.216,.188,.164),field.b*.49+.31*tint+.2*chips.r);
    float spray=2.*field.g+.78*cracks.g+.51*sand.g;
    float wash=1.-smoothstep(.1,5.2,p.y-spray+.74);
    float seep=smoothstep(.55,.86,field.r*.39+.44*cracks.g+.29*chips.b);
    float wet=max(wash,.69*seep);
    float ridge=joint(split-.087,.037)*smoothstep(.22,.62,field.g);
    vec3 albedo=mix(rock*(1.-.51*wet)*(1.+.56*ridge),heath,moss)*rough;
    float gloss=(.15+.55*wet+.19*ridge)*(1.-moss*.9);
    if(kind>.5 && kind<1.5) {
      albedo=mix(heath,vec3(.19,.133,.078),smoothstep(.57,.85,cracks.g))*rough;
      gloss=.014;
    } else if(kind>=1.5 && kind<2.5) {
      albedo=mix(vec3(.066,.112,.017),vec3(.58,.435,.119),tint*.46+.37*occlusionLight);
      gloss=.022;
    } else if(kind>=2.5 && kind<3.5) {
      albedo=mix(vec3(.191,.164,.132),vec3(.41,.33,.242),tint)*rough;
      gloss=.19;
    } else if(kind>=3.5 && kind<4.5) {
      vec2 block=vec2((p.x+p.z)*.96,p.y*2.1);
      block.x+=.5*mod(floor(block.y),2.);
      vec2 edge=abs(fract(block+.052*cracks.xy)-.5);
      float mortar=smoothstep(.413,.49,max(edge.x,edge.y));
      albedo=rock*rough*(1.45-mortar);
    } else if(kind>6.5) {
      albedo=mix(vec3(.012,.024,.007),vec3(.172,.197,.039),tint*tint)*rough;
      gloss=.046;
    } else if(kind>=4.5) {
      albedo=mix(vec3(.037,.039,.042),vec3(.26,.102,.019),patina*.69);
      gloss=.54;
    }
    float groove=1.-smoothstep(.01,.091,min(abs(split),abs(stratum)*1.53));
    float relief=.126*cracks.r+.053*sand.g+.031*chips.r+.012*grit.g-.108*groove;
    vec3 across=cross(dy,face), along=cross(face,dx);
    vec3 gradient=(across*dFdx(relief)+along*dFdy(relief))/max(.000001,dot(dx,across));
    vec3 bevel=slope*sign(dot(slope,face));
    vec3 n=normalize(face+.43*bevel-clamp(gradient,vec3(-.73),vec3(.73))*(kind<.5 ? .8 : .19)
      +.33*(chips-.5)+.24*(grit-.5));
    if (kind<.5) {
      vec2 fissures=vec2(p.x-.43*p.z,.89*p.y+.44*p.z+.16*p.x)*.083+.012*cracks.rg;
      vec3 rockColor=texture2D(granite,fissures,-.42).rgb;
      vec3 vein=bed*.089+.009*cracks+.003*sand;
      vec2 side=texture2D(graniteRelief,vein.zy,-.36).rg*2.-1.;
      vec2 cap=texture2D(graniteRelief,vein.xz,-.36).rg*2.-1.;
      vec2 front=texture2D(graniteRelief,vein.xy,-.36).rg*2.-1.;
      vec3 fracture=veinWeight.x*vec3(0.,side.yx)+veinWeight.y*vec3(cap.x,0.,cap.y)+veinWeight.z*vec3(front,0.);
      n=normalize(n+fracture*1.16);
      float line=dot(rockColor,vec3(.21,.74,.05));
      float tarnish=clamp(.83+(line-.606)*4.31,.11,1.58);
      float quartz=smoothstep(.67,.78,line)*smoothstep(.31,.67,cracks.b);
      albedo*=tarnish*mix(vec3(.73,.81,.97),vec3(.97,.89,.62),moss);
      albedo+=vec3(.14,.15,.16)*quartz*(1.-moss);
      gloss*=.49+(.34+.58*wet)*smoothstep(.16,.88,tarnish);
    }
    if(kind>5.5 && kind<6.5) return mix(vec3(17.,7.5,1.78),vec3(.71,.49,.22),daylight);
    vec3 q=p+face*.21;
    float occlusion=0.;
    for(int i=0;i<4;i++) {
      vec2 dir=vec2(i<2 ? 1. : -1.,i==0||i==2 ? 1. : -1.);
      occlusion+=smoothstep(.02,1.11,elevation(q.xz+.46*dir)-q.y);
    }
    float ao=occlusionLight*(1.-occlusion*.164)*(.63+.37*smoothstep(-.1,1.2,p.y));
    if(kind<.5) ao*=(1.-.93*fissure)*(1.-.073*occlusion)*(.76+.24*smoothstep(.16,.82,surface.y));
    vec3 moon=normalize(${moonward});
    vec3 ray=mix(moon,sun,daylight);
    ray=normalize(vec3(ray.x,max(ray.y,.12),ray.z));
    float eclipse=towerShadow(p*vec3(1.27,1.36,1.27)+vec3(1.35,0.,2.43));
    vec3 reflection=reflect(-view,n);
    float direct=max(0.,dot(n,ray)),spec=0.;
    if(direct>0.){
      float cover=max(shadow(q,ray,.48),shadow(q,ray,1.26));
      if(cover<1.){
        cover=max(cover,max(shadow(q,ray,2.82),shadow(q,ray,5.5)));
        cover=max(cover,shadow(q,ray,10.));
      }
      direct*=1.-.92*max(cover,eclipse);
      spec=pow(max(0.,dot(reflection,ray)),mix(16.,76.,wet));
    }
    vec3 ambient=mix(vec3(.041,.097,.18),vec3(.46,.61,.79),daylight)*(.68+.53*up);
    vec3 key=mix(vec3(.314,.517,.84),vec3(2.04,1.79,1.48),daylight)+twilight*vec3(1.12,.32,.035);
    float rim=pow(1.-clamp(dot(view,n),0.,1.),3.);
    float skyline=smoothstep(-.24,.68,reflection.y);
    vec3 color=albedo*(ambient*(1.-.22*eclipse)+key*direct);
    color+=gloss*(spec*key*direct*1.93+ambient*skyline*(.16+rim*1.47));
    vec3 amber=vec3(1.,.406,.071)*(1.-daylight*.93);
    float lamps=pool(lanterns[0],q,n,reflection,gloss)+pool(lanterns[1],q,n,reflection,gloss);
    float porch=pool(lookout,q,n,reflection,gloss)*1.24
      +pool(vec3(-20.207,9.49,-3.317),q,n,reflection,gloss)
      +pool(vec3(-.518,9.49,-5.432),q,n,reflection,gloss)
      +pool(vec3(-10.891,9.66,-7.081),q,n,reflection,gloss)
      +pool(vec3(-16.6,9.,-4.5),q,n,reflection,gloss)*.65;
    vec3 toLens=lantern-(p*vec3(1.27,1.36,1.27)+vec3(1.35,0.,2.43));
    vec2 axis=-toLens.xz;
    float sweep=dot(axis,vec2(cos(sweepAngle),sin(sweepAngle)))/max(.01,length(axis));
    float flash=smoothstep(.91,1.,sweep)*smoothstep(2.,8.,p.y);
    float glint=pow(max(0.,dot(reflection,normalize(vec3(-.34,.76,-.52)))),19.);
    color+=amber*gloss*glint*(.31+1.9*flash);
    color+=amber*(albedo+gloss*.043)*(lamps*16.+porch*15.+flash*.44);
    if (kind<.5) {
      float sheet=wet*gloss*smoothstep(.16,.77,sand.b+.17*chips.r);
      float horizon=1.-smoothstep(.03,.39,abs(reflection.y-.12));
      color+=sheet*vec3(.14,.29,.39)*(.1+.92*rim)*(.71*horizon+.5*skyline);
      vec3 beacon=normalize(toLens);
      float edgeLight=max(0.,dot(beacon,n))*(.34+rim);
      float exposed=smoothstep(.88,1.12,surface.y)*smoothstep(1.8,6.3,p.y);
      float gilding=exposed*(.12+edgeLight)*(.014+1.94*up*up*up+.74*ridge);
      float spark=pow(max(0.,dot(reflection,beacon)),32.);
      color+=amber*(gilding*(.32+flash*.64)+spark*gloss*(.46+2.4*flash));
    } else if(kind>4.5 && kind<5.5) {
      color+=amber*(.005+.14*up+.062*rim)*smoothstep(4.,8.,p.y);
    }
    return color*ao;
  }
  void main(){
    gl_FragColor=vec4(headlandColor(),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export const headland={vertexShader,fragmentShader};
