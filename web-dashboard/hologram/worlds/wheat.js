import * as THREE from 'three';
import { writeLayerDepth } from './layered-depth.js';
import { scenery } from './scenery.js';
import { farmGround, tractorPose, turnout } from './farm-ground.js';
import { shelterbelts } from './farm-horizon.js';
import { farmGrain, farmShade, fieldDepth, fieldLight, fieldNoise, fieldPerspective } from './farm-light.js';
import { harvest, harvestGap, harvestShade } from './farm-harvest.js';
import { seedBed, groundHeight, terrainGeometry, wagonRoad } from './farm-relief.js';
import { inflow, prairieWind } from './farm-wind.js';
import { chaff } from './farm-chaff.js';
import { inFunnelScour } from './squall-field.js';

const med = '#define M mediump\nM float m(float x){return x;}\nM vec3 m3(vec3 x){return x;}\n';

const strike={lead:'2.1',every:'17.9',flash:['14.','6.'],echo:['.4','11.','6.29']};

export function stormFlash(seconds) {
  const age=THREE.MathUtils.euclideanModulo(seconds+Number(strike.lead),Number(strike.every));
  const [fall,peak]=strike.flash.map(Number),[share,fade,second]=strike.echo.map(Number);
  return Math.exp(-fall*Math.abs(age-peak))+share*Math.exp(-fade*Math.abs(age-second));
}

const wind = prairieWind+fieldLight+harvestShade+`
  uniform float span,towerHeight,evenShade;
  float bridleway(vec2 p) {
    if (any(bvec3(p.y<=7.,p.y>=102.,abs(p.x-17.6+.391*(p.y-8.))>9.8))) return 0.;
    float bend=17.6+6.8*cos((p.y-9.)*.094)-.391*(p.y-8.)+1.14*sin(.238*p.y), rut=abs(p.x-bend);
    return (.54*(1.-smoothstep(.09,.52,abs(rut-.93)))+.46*(1.-smoothstep(.69,1.84,rut)))*smoothstep(7.,14.,p.y)*(1.-smoothstep(73.,102.,p.y));
  }
  float stormLight(float t){
    float flash=mod(t+${strike.lead},${strike.every});
    return exp(-${strike.flash[0]}*abs(flash-${strike.flash[1]}))+${strike.echo[0]}*exp(-${strike.echo[1]}*abs(flash-${strike.echo[2]}));
  }
  float shadow(vec2 p,float height){
    vec2 d=p-vec2(-3.,-2.), sun=vec2(.878,.479);
    float lim=max(0.,48.*towerHeight-2.258*height), soft=.085, pad=soft*lim;
    if (any(bvec4(d.y<-6.4,d.y>5.1+sun.y*lim+pad,d.x<-span-6.4,d.x>span+5.1+sun.x*lim+pad))
      || abs(d.y*sun.x-d.x*sun.y)>sun.y*span+max(6.4,5.1+pad)) return 1.;
    float along=clamp((d.y-.52*(d.x-clamp(d.x,-span,span)))*.78,0.,24.*towerHeight);
    float lane=(d.x-along*1.83+span)/10.4;
    vec2 q=d-vec2(clamp(10.4*floor(lane+.5)-span,-span,span),0.);
    float reach=clamp(dot(q,sun),0.,lim);
    float shade=(1.-.62*(1.-smoothstep(3.7,5.1+soft*reach,length(q-sun*reach))))*(1.-.68*(1.-smoothstep(4.4,6.4,length(q))));
    float handover=evenShade*smoothstep(.4,1.,2.*abs(fract(lane+.5)-.5))*smoothstep(3.,9.,along)*step(0.,lane)*step(lane,span/5.2);
    return mix(shade,.69,handover);
  }
`;

const groveRange = `
  bool groveCanShade(vec2 p) {
    return max(abs(p.x),abs(p.y))>=38.5;
  }
`;

const turn = (256/(2*Math.PI)).toFixed(6);

const terrain = med+inflow+`
  varying vec3 field, grade;
  float hash(vec2 p){vec3 q=fract(p.xyx*.1031);q+=dot(q,q.yzx+33.33);return fract((q.x+q.y)*q.z);}
  ${fieldNoise}
  ${farmGround}
  float combed(vec2 stream,vec2 dx,vec2 dy,vec2 weave){
    weave/=256.;
    return textureGrad(grainMap,stream*weave,dx*weave,dy*weave).r;
  }
  void main(){
    vec2 p=field.xz, dpx=dFdx(p), dpy=dFdy(p), fp=abs(dpx)+abs(dpy);
    const mat2 rot=mat2(.8,.6,-.6,.8);
    vec2 earth=rot*p;
    float dust=noise(earth*2.7+field.y*vec2(2.46,-.84)), fold=noise(earth*.092);
    vec2 bent=p+vec2(2.3,-1.8)*(fold-.5);
    float broad=noise(bent*.112), dist=length(p);
    vec3 gust=windAt(p,seconds);
    float bnd=dot(bent,vec2(.031,.021))+.052*field.y+.27*fold, fb=fwidth(bnd);
    float distant=smoothstep(51.,83.,dist);
    float fieldTurn=abs(fract(.5*bnd+.25)-.5)-.25;
    float pitch=(dot(p,vec2(1.,.168))+.81*sin(.156*p.y)+.62*fold+.16*broad+10.*distant*fieldTurn)*6.71, fpw=fwidth(pitch);
    vec2 stream=streamline(p), streamX=streamStep(p,dpx), streamY=streamStep(p,dpy);
    vec2 bowed=stream+vec2(.62*gust.z,0.);
    float streak=mix(.5,combed(stream,streamX,streamY,vec2(.31,2.*${turn})),smoothstep(8.,34.,stream.x));
    float wave=combed(gustLane(stream,seconds),gustWeave*streamX,gustWeave*streamY,vec2(1.));
    M float md=dust, mf=fold, mb=broad, ms=streak, mbl=combed(bowed,streamX,streamY,vec2(1.9,7.*${turn})), mst=combed(bowed,streamX,streamY,vec2(2.6,12.*${turn})), mg=gust.z+.7*(m(wave)-.45);
    M float fiber=.61*mbl+.39*mst;
    vec3 facet=normalize(cross(dFdx(field),dFdy(field)));
    M vec3 slope=normalize(mix(normalize(m3(grade)),m3(facet),.41));
    M float sun=clamp(dot(slope,vec3(-.818,.404,-.41))+.54,.28,1.31);
    M float sw=bridleway(p+vec2(.23*(dust-.5)+.42*(streak-.5),0.));
    M vec3 soil=vec3(0.);
    M float cover=1.;
    bool bare=false;
    if (abs(p.y)<16. || abs(p.x-24.-.38*p.y)<10.5) {
      float lane=24.+.38*p.y+4.*sin(p.y*.077);
      if(p.y>=0. && p.y<22.){
        float curve=max(0.,.8-abs(lane-28.8+.065*p.y));
        lane=max(lane,28.8-.065*p.y)+curve*curve/3.2+3.24*smoothstep(6.75,11.85,p.y)*(1.-smoothstep(12.,22.,p.y));
      }
      float axis=p.x-lane;
      if (any(bvec2(abs(axis)<3.63,abs(p.y)<16.))) {
        float endCap=length(vec2(p.x-(p.y<0.?28.8:24.),p.y));
        float road=min(min(abs(axis),endCap),length(vec2(max(max(-3.-p.x,p.x-24.),0.),p.y-1.4)));
        vec2 local=tractorSpace(p);
        float verge=length(vec2(max(abs(local.x)-${turnout.halfLength},0.),local.y))-${turnout.radius};
        float yard=min(length(vec2(max(0.,abs(p.x+3.)-span),p.y+2.))-5.65,length(max(abs(p-vec2(33.6,-10.))-vec2(6.94,4.),vec2(0.)))-.53);
        float outside=max(7.*(.873-abs(slope.y)),min(yard,min(road-2.48,verge)));
        if (outside<1.14) {
          M float rut=1.-smoothstep(.101,.463,abs(road-1.29)+dust*.124), gravel=hash(floor(p*11.));
          float lod=log2(max(.001,max(fp.x,fp.y)*7.23)), clods=textureLod(grainMap,(p*7.23+.5)/256.,lod).r;
          M float mc=clods, sand=textureLod(grainMap,(vec2(axis*5.7,p.y*.743)+.5)/256.,lod-.5).r, track=tread(local,clods);
          M float compact=1.-smoothstep(.052,.195,m(abs(fract((p.y-.64*abs(road-1.29))*3.+dust*.41)-.5)));
          soil=mix(vec3(.197,.078,.031),vec3(.58,.312,.124),.37*mb+.39*md+.24*sand)*(.48+.39*mc+.27*gravel+.29*md)*(1.-max(track,rut*(.32+.174*compact+.17*sand)))
            +vec3(.281,.202,.126)*smoothstep(.67,.91,.71*gravel+.29*mc)*(1.-track)+vec3(.27,.204,.115)*rut*smoothstep(.61,.79,mb*.6+md*.4);
          cover=smoothstep(-.55,.65,m(outside+streak-.45));
          bare=true;
        }
      }
    }
    M vec3 rgb=soil;
    if (cover>0.) {
      M float rows=fpw<3.1 ? m(sin(pitch))*(1.-smoothstep(.72,3.1,m(fpw)))*mix(1.,.67-.55*mb,m(smoothstep(51.,150.,dist))) : 0.;
      M float tip=smoothstep(.49,.87,mix(fiber,.5,.12*m(distant))+.18*ms);
      M vec3 crop=mix(vec3(.266,.102,.018),vec3(.813,.404,.071),.69*mb+.31*mf)*(.22+.19*mf+.26*ms+.073*rows+.28*fiber+mg*(.19+.32*ms))
        +vec3(.425,.262,.084)*(tip*max(0.,.24+.49*mg+.21*rows));
      if (sw>0.) crop=mix(crop,vec3(.169,.083,.032)*(.62+mst+.41*md)+vec3(.189,.11,.027)*tip,sw);
      if (dist>38.) {
        M float ds=smoothstep(38.,130.,m(dist)), bank=abs(fract(bnd)-.5), verge=1.-smoothstep(.016,.094,bank);
        crop=mix(crop,crop*vec3(.43,.78,.68),ds*smoothstep(.39,.64,m(textureGrad(grainMap,(earth*.031+.5)/256.,rot*dpx*(.031/256.),rot*dpy*(.031/256.)).r)+.24*verge));
        crop=mix(crop*(1.-.38*verge*ds),vec3(.109,.122,.039)*(.52+ms+fiber),(1.-smoothstep(.009,.045+m(fb),bank+.014*mbl))*ds);
      }
      crop*=.93+.16*m(sin(.043*p.y+.082*p.x+.71*broad));
      rgb=bare ? mix(soil,crop,cover) : crop;
    }
    M float bank=1.-smoothstep(.58,.94,m(abs(slope.y))+.21*(md-.5));
    M vec3 turf=mix(vec3(.152,.067,.021),vec3(.463,.322,.091),mf)*(.13+.99*fiber+.55*md+.47*mst);
    rgb=mix(rgb,turf,bank*(.54+.46*ms));
    if (all(bvec3(p.x>19.,p.x<50.,abs(p.y)<20.))) rgb*=m(contact(p));
    M float shade=m(shadow(p,field.y)*strawShadow(p));
    M float sweep=smoothstep(.52,1.18,mg)*smoothstep(.41,.72,.68*ms+.32*mst);
    rgb=mix(rgb,vec3(.74,.441,.156),(.092+.24*sw)*sweep);
    rgb*=mix(vec3(.54,.69,.94),vec3(1.07,1.,.87),shade)*(.14+.86*shade)*m(sunbreak(p,seconds))*sun;
    rgb+=vec3(.075,.118,.19)*m(stormLight(seconds))*(.32+.68*slope.y);
    if (groveCanShade(p)) rgb*=mix(vec3(1.),vec3(.119,.19,.318),m(textureLod(groveShade,shadeUV(p+.26*gust.xy*gust.z),0.).r)*(1.16-.27*fiber));
    if (dist>51.) rgb=m3(haze(rgb,p));
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function landscape(uniforms) {
  return new THREE.Mesh(scenery('prairie',terrainGeometry),new THREE.ShaderMaterial({
    uniforms,
    vertexShader: fieldPerspective+`varying vec3 field, grade; void main(){ field=position; grade=normal; gl_Position=projectionMatrix*modelViewMatrix*(vec4(position,1.)+distanceShift(position.xz)); }`,
    fragmentShader: wind+fieldDepth+groveRange+terrain,
  }));
}

function seeds() {
  let seed = 3751;
  const random = () => (seed = Math.imul(seed,1664525)+1013904223 >>> 0)/4294967296, roots = [];
  const c = Math.cos(tractorPose.yaw), s = Math.sin(tractorPose.yaw);
  function inTurnout(x,z,grade) {
    const dx = x-tractorPose.x, dz = z-tractorPose.z;
    const edge=Math.hypot(Math.max(Math.abs(c*dx-s*dz)-turnout.halfLength,0),s*dx+c*dz);
    return edge<turnout.radius+(grade<.64 ? 1.45 : .42);
  }
  function sow(left,back,width,depth,cols,rows,margin=0) {
    for (let j=0; j<rows; j++) {
      const stagger = random();
      for (let i=0; i<cols; i++) {
        const x = left+(i+stagger+.89*(random()-.5))*width/cols, z = back+(j+random())*depth/rows, grain = random();
        const meadow = Math.sin(.31*x+.72*z)+.43*Math.sin(.83*x-.47*z);
        if (margin && z>back+depth-margin*grain+meadow+2.2*Math.sin(.21*x)) continue;
        if (margin && Math.min(x-left,left+width-x)<9*grain+meadow) continue;
        if (back===-16 && z< -8-7*grain+meadow) continue;
        if (x>25 && x<41 && z< -2.13+.91*meadow && z> -8 && grain>.09) continue;
        if ((Math.abs(x-33.6)<7.55 && Math.abs(z+10)<4.82) || Math.abs(x-wagonRoad(z))<2.74 || Math.hypot(x-28.8,z)<2.74 || inFunnelScour(x,z)) continue;
        const {y,dx,dz,tuck}=seedBed(x,z);
        const grade=Math.hypot(dx,dz);
        if (grade>1.24 || inTurnout(x,z,grade) || (grade<.64 && Math.hypot(Math.max(-3-x,x-24,0),z-1.4)<2.74)) continue;
        roots.push([x,y-.072,z,grain,dx,dz,harvestGap(x,z),tuck]);
      }
    }
  }
  sow(-48,1,98,27,115,32,6);
  sow(17,-16,34,24,45,32,6);
  sow(-68,-42,136,106,43,24,15);
  sow(-35,17,70,65,64,58,17);
  sow(22,-5,4,15,6,13);
  roots.sort((a,b) => Math.abs(b[2])-Math.abs(a[2]));
  return new Uint8Array(new Float32Array(roots.flat()).buffer);
}

function wheatRows(uniforms) {
  const field = new Float32Array(new Uint8Array(scenery('wheat',seeds)).buffer);
  const roots = [], furrows = [];
  for (let i=0; i<field.length; i+=8) {
    const x = field[i], z = field[i+2];
    if (Math.hypot(Math.max(0,Math.abs(x+3)-uniforms.span.value),z+2)<5.95) continue;
    roots.push(x,field[i+1],z,field[i+3]);
    furrows.push(field[i+4],field[i+5],field[i+6],field[i+7]);
  }
  const geometry = new THREE.InstancedBufferGeometry();
  geometry.instanceCount = roots.length/4;
  const vertices = [];
  for (const h of [0,.57,1]) vertices.push(-1,h,0,1,h,0);
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('rootSeed',new THREE.InstancedBufferAttribute(new Float32Array(roots),4));
  geometry.setAttribute('furrow',new THREE.InstancedBufferAttribute(new Float32Array(furrows),4));
  geometry.setIndex([0,1,2,2,1,3,2,3,4,4,3,5]);
  const material = new THREE.ShaderMaterial({
    uniforms, side: THREE.DoubleSide, transparent:true, forceSinglePass:true,
    onBeforeCompile: writeLayerDepth,
    vertexShader: wind+inflow+fieldNoise+fieldDepth+groveRange+fieldPerspective+`
      attribute vec4 rootSeed,furrow;
      varying vec2 spike;
      flat varying float s;
      flat varying vec3 canopy;
      flat varying float light;
      void main(){
        vec2 plot=rootSeed.xz;
        float h=position.y;
        vec4 shift=distanceShift(plot);
        vec4 center=projectionMatrix*(modelViewMatrix*(vec4(rootSeed.xyz+vec3(0.,1.2,0.),1.)+shift));
        vec4 clipPlane=projectionMatrix[2];
        float radius=4.9*length(modelViewMatrix[0].xyz);
        vec2 pad=abs(vec2(projectionMatrix[0].x,projectionMatrix[1].y))+abs(clipPlane.xy)+abs(clipPlane.w);
        if (any(greaterThan(abs(center.xy)-radius*pad,vec2(center.w))) || center.w+center.z < -radius*abs(clipPlane.w+clipPlane.z)) {
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        s=rootSeed.w;
        float foreground=smoothstep(12.,39.,plot.y);
        float drift=sin(.32*plot.x+.71*plot.y)+.64*sin(.91*plot.x-.36*plot.y);
        float edge=length(plot*vec2(1.12+.52*foreground,1.))+.83*drift;
        float density=1.-smoothstep(56.,83.,edge+4.4*s);
        float swale=bridleway(plot+vec2(.16*drift,0.));
        float shade=0.;
        if (groveCanShade(plot)) shade=textureLod(groveShade,shadeUV(plot),0.).r;
        float height=1.42+.46*s+.17*drift+.29*foreground;
        height*=mix(.09,1.,density)*(1.-.94*swale)*(1.-.69*shade);
        float grade=length(furrow.xy);
        height*=mix(.025,1.,furrow.z)*(1.-.55*smoothstep(.64,1.42,grade));
        if(height<.074) {
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        float verge=smoothstep(23.,28.,plot.x)*(1.-smoothstep(40.,43.,plot.x));
        height*=1.-.37*verge*(1.-smoothstep(1.,5.2,abs(plot.y+4.)));
        float yard=length(vec2(max(0.,abs(plot.x+3.)-span),plot.y+2.));
        height*=.21+.79*smoothstep(5.97,9.24,yard+.45*s);
        float stubble=max(.23,.218*(plot.y-2.3)+.64-rootSeed.y)*(.68+.29*s);
        float mown=smoothstep(1.,4.,plot.y)*(1.-smoothstep(22.+.2*plot.y,29.+.33*plot.y,abs(plot.x+3.)));
        height=mix(height,min(height,stubble),mown*(1.-smoothstep(.48,.88,grade)));
        float reaped=1.-smoothstep(.41,.68,height+.093*drift-.12*s);
        vec3 breeze=windAt(plot,seconds);
        float wave=textureLod(grainMap,gustLane(streamline(plot),seconds)/256.,0.).r;
        float gusting=breeze.z+.7*(wave-.45);
        float flutter=sin(s*36.1+seconds*(4.7+3.1*s)+plot.x*.94+1.47*gusting);
        float roll=sin(.78*plot.x+.54*plot.y+.51*drift+4.7*gusting);
        float sway=clamp(.42+.5*gusting+.046*roll+.026*flutter,.34,1.);
        vec2 side=vec2(-breeze.y,breeze.x);
        float twist=.052*sin(s*43.)+.041*flutter*gusting;
        vec2 lower=breeze.xy*(.46*sway)+side*(.39*twist);
        vec2 upper=breeze.xy*(.94*sway)+side*twist;
        float h0=min(h,.57), h1=max(h-.57,0.);
        vec2 lean=lower*h0+upper*h1;
        float vertical=h0*sqrt(1.-dot(lower,lower))+h1*sqrt(1.-dot(upper,upper));
        vec3 v=rootSeed.xyz+height*vec3(lean.x,vertical,lean.y);
        vec2 right=vec2(modelViewMatrix[0].x,modelViewMatrix[2].x);
        right/=max(.001,length(right));
        float width=(.557+.257*fract(s*77.)+.167*foreground)*(.45+.55*density);
        width*=(1.-.5*swale)*(1.-.24*reaped);
        vec2 axis=right+vec2(-right.y,right.x)*(.44*sin(s*79.)+.138*flutter*h);
        vec2 offset=axis*position.x*width*(.64+.48*h);
        v.xz+=offset;
        v.y+=dot(offset,furrow.xy)*(1.-.77*h)-furrow.w*(1.-smoothstep(0.,.57,h));
        v.y+=position.x*h*min(.118,.073*height)*sin(s*47.+.4*flutter);
        float densityAcross=6.+floor(fract(s*31.94)*4.);
        spike=vec2((position.x*.5+.5)*densityAcross,h*(1.-.58*reaped));
        float sun=shadow(plot,rootSeed.y+height*.75)*strawShadow(plot)*sunbreak(plot,seconds)*(1.-.78*shade);
        float rake=inversesqrt(1.+dot(furrow.xy,furrow.xy))*(.404+dot(furrow.xy,vec2(.818,.41)));
        sun*=clamp(.61+rake,.44,1.29);
        vec2 earth=mat2(.8,.6,-.6,.8)*plot;
        float fold=textureLod(grainMap,(earth*.092+.5)/256.,0.).r;
        vec2 bent=plot+vec2(2.3,-1.8)*(fold-.5);
        float broad=textureLod(grainMap,(bent*.112+.5)/256.,0.).r;
        canopy=mix(vec3(.24,.092,.014),vec3(.74,.378,.067),broad)*sun*(.71+.31*broad+.44*gusting);
        canopy*=mix(vec3(.64,.91,.72),vec3(1.),smoothstep(.04,.42,fold+.2*s));
        canopy+=vec3(.071,.119,.19)*stormLight(seconds);
        canopy=haze(canopy,plot);
        light=(.68+.15*s+.25*gusting+.027*flutter+.053*roll)*sun;
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(v,1.)+shift);
      }
    `,
    fragmentShader: med+`
      varying vec2 spike;
      flat varying float s, light;
      flat varying vec3 canopy;
      float edge(float v,float r) { return smoothstep(-r,r,v); }
      void main(){
        float h=spike.y, across=spike.x, pixel=fwidth(across), strand=floor(across);
        float dy=fwidth(h), aa=min(.78,pixel);
        float k=fract((strand+9.32*s)*(strand*1.439+7.29*s)), head=(h-.553-.137*k-.049*s)*4.68;
        float radius=clamp(.465*length(vec2(pixel,dy*1.35)),.002,.445);
        float height=max(.002,2.34*dy);
        if (head>=1.17+height) discard;
        float u=fract(across)-.5+(.18-k*.36)*cos(h*3.9+s*7.), x=abs(u);
        if (x>.441+radius) discard;
        float width=.056+.091*aa, husk=0., scale=0., part=0.;
        float whisker=0., blade=0.;
        if (h>=.535) {
          part=step(0.,u);
          float rank=head*6.-x*2.61+part*.52;
          scale=abs(fract(rank)-.5);
          husk=sqrt(max(0.,4.*head*(1.-head)));
          width+=husk*(.133+.091*(1.-smoothstep(.17,.49,scale)));
          float stripe=.049+.012*aa, filterSpan=clamp(radius*3.75+height*6.,.005,.5);
          float comb=clamp((stripe-abs(fract(rank-x*1.14)-.5)+filterSpan)/(.0001+2.*filterSpan),0.,min(1.,stripe/filterSpan));
          whisker=comb*smoothstep(.12,.24,rank)*(1.-smoothstep(5.62,5.89,rank))*edge(.372-x,radius);
          float tip=.138*max(0.,1.17-head);
          whisker=max(whisker,min(edge(tip-abs(u-(k-.5)*.39*(head-.81)),radius),tip/radius)*smoothstep(.81,.855,head));
        }
        float stem=min(edge(width-x,radius),width/radius)*(1.-smoothstep(1.-height,1.+height,head));
        if (h>.14 && h<.82) {
          float sgn=k>.5 ? 1. : -1., r=h-.14-.12*(1.-k), f=h-.34-.151*k;
          float w0=max(0.,.149*(1.-r*3.2)), w1=max(0.,.128*(1.-f*3.));
          blade=min(edge(w0-abs(u+sgn*r*(2.72-4.32*r)),radius),w0/radius)*smoothstep(0.,.028,r);
          blade=max(blade,min(edge(w1-abs(u-sgn*f*(2.43-4.*f)),radius),w1/radius)*smoothstep(0.,.039,f));
        }
        bool flag=blade>max(stem,whisker), awn=whisker>stem;
        float coverage=max(stem,max(blade,whisker));
        float group=smoothstep(.62,1.35,pixel);
        coverage=mix(coverage,(.277+.154*smoothstep(.12,.36,h)+.209*smoothstep(.52,.72,h))*(1.-smoothstep(.73,.986,h)),group);
        coverage*=1.+.29*(1.-coverage);
        if (coverage<=.001) discard;
        M float mh=h, mb=light, mhusk=husk, unresolved=smoothstep(.194,.912,m(pixel)), blend=h<.535 ? 0. : smoothstep(-.08,.09,m(head));
        M vec3 rgb=vec3(0.);
        if (blend<1.) { rgb=mix(vec3(.149,.055,.007),vec3(1.08,.543,.097),mh); if (flag) rgb*=vec3(.78,.904,.53); }
        if (blend>0.) {
          M vec3 seed=awn && x>width ? vec3(1.58,.854,.221) :
            mix(vec3(.53,.191,.021),vec3(1.49,.746,.153),.31+.29*m(k)+.163*m(part)-.33*m(scale)+.24*mhusk)*mix(vec3(1.),vec3(1.09,.62,.36),smoothstep(.793,.976,m(s)+.17*m(k)));
          rgb=blend<1. ? mix(rgb,seed,blend) : seed;
          if (unresolved<1.) rgb+=vec3(.71,.422,.146)*(smoothstep(.032,.167,m(-u))*smoothstep(.21,.68,m(head))*(1.-unresolved));
        }
        rgb*=(.39+.61*smoothstep(.09,.81,mh))*mb;
        M vec3 mass=m3(canopy)*(.38+.74*mh)+vec3(.21,.126,.041)*(mb*smoothstep(.35,.86,mh)*(.71+.39*mhusk));
        gl_FragColor=vec4(mix(mass,rgb,mix(.955,.28,unresolved)*mix(.52,1.,1.-smoothstep(-.08,.42,m(x-width)))),coverage);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.renderOrder = -25;
  mesh.frustumCulled = false;
  return mesh;
}

export function wheat(kit, span, grainMap = farmGrain(kit)) {
  const shade = farmShade(kit,groundHeight);
  const ridgePlane = new THREE.Vector3(), recession = new THREE.Vector4(0,0,0,0);
  const uniforms = {
    towerHeight:kit.phase.towerHeight??{value:1}, seconds: { value: 0 }, span: { value: span }, grainMap, groveShade: { value: shade.map },
    ridgePlane: { value: ridgePlane }, recession: { value: recession }, evenShade: { value: 0 },
  };
  kit.prepareView?.(() => {
    const yaw = kit.root.rotation.y;
    const x = Math.sin(yaw), z = -Math.cos(yaw);
    const scale = kit.root.matrixWorld.getMaxScaleOnAxis();
    ridgePlane.set(x,z,-36-12*Math.abs(x));
    uniforms.evenShade.value = Number(!!kit.phase.folded);
    recession.set(-52*x,0,-52*z,1).multiplyScalar(kit.phase.folded ? .008*Math.min(1,scale/.78) : 0);
  });
  const {straw,dust} = chaff(uniforms,wind);
  for (const [name,mesh] of [
    ['Prairie and wagon road',landscape(uniforms)],
    ['Winter wheat',wheatRows(uniforms)],
    ['Prairie shelterbelts',shelterbelts(uniforms,groundHeight,shade.cast)],
    ['Harvest and twin ruts',harvest(uniforms,wind)],
    ['Chaff on the inflow',straw],
    ['Dust along the furrows',dust],
  ]) {
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    kit.root.add(mesh);
  }
  kit.tick(seconds => { uniforms.seconds.value = kit.phase.enabled ? seconds : 0; });
}
