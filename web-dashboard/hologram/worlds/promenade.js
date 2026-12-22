import { writeLayerDepth } from './layered-depth.js';
import { bump, clamp, ease, mix } from './figure-forms.js';
import { townsfolk } from './kyoto-people.js';
import { commuters } from './commuters.js';

export const lanes=[
  [[-1,-8,10,42,3.48,3.13,.061,.78],[-1,-8,19,42,3.71,3.27,.349,.98],
   [-1,-8,10,42,3.48,3.13,.714,.8],[-1,-8,19,42,3.71,3.27,.819,.94]],
  [[1,3.19,.955,19,1.01,1.22,.046,1.32],[1,3.19,.955,19,.98,1.22,.329,1.32],
   [1,3.19,.955,19,1.06,1.22,.696,1.32],[1,3.19,.955,19,1,1.22,.84,1.32],
   [3,21.88,1.98,19,1.06,1.43,.01,1.32],[3,21.88,1.98,19,1,1.43,.26,1.32],
   [3,21.88,1.98,19,1.02,1.43,.79,1.32]],
];

const planted=.6;

function place([cx,cz,r,length],city,distance) {
  const half=length*2+Math.PI*r;
  const u=(distance%(half*2)+half*2)%(half*2);
  const sense=u<half ? 1 : -1;
  const t=u%half;
  const turn=Math.max(0,t-2*length)/r;
  const across=sense*(Math.min(t,2*length)-length+r*Math.sin(turn));
  const transverse=-sense*r*Math.cos(turn);
  const dx=sense*Math.cos(turn), dz=sense*Math.sin(turn);
  return city ? [cx+across,cz+transverse,dx,dz] : [cx-transverse,cz+across,-dz,dx];
}

const bearing=(dx,dz,ox,oz)=>Math.atan2(dz*ox-dx*oz,dx*ox+dz*oz);

function footfall(plan,city,distance,rest,side,foot) {
  const size=plan[4], pace=plan[7]*size, lag=side<0 ? .5 : 0;
  const [x,z,dx,dz]=place(plan,city,distance);
  const beat=distance/pace+lag, landed=Math.floor(beat), f=beat-landed;
  const swing=clamp((f-planted)/(1-planted)), carried=ease(0,1,swing);
  const [here,next]=[landed,landed+1].map(n=>{
    const [px,pz,hx,hz]=place(plan,city,(n-lag+planted/2)*pace);
    const ox=px+side*rest*size*hz-x, oz=pz-side*rest*size*hx-z;
    return [(dz*ox-dx*oz)/size,(dx*ox+dz*oz)/size,bearing(dx,dz,hx,hz)];
  });
  const lift=.7*plan[7]*(swing*(1-swing))**2;
  const heel=.34*ease(planted-.2,planted,f)*(1-ease(planted,planted+.22,f));
  const toe=.13*(ease(planted+.16,.94,f)+1-ease(0,.07,f));
  foot.set(mix(here[0],next[0],carried),mix(here[1],next[1],carried),lift,heel-toe);
  return mix(here[2],next[2],carried);
}

export function stepRoute(plan,city,time,origin,gait,body) {
  const [,,r,length,size,speed,offset,stride]=plan;
  const half=length*2+Math.PI*r;
  const elapsed=time+offset*half*2/speed;
  const coast=elapsed*speed;
  const phase=coast*Math.PI/half;
  const distance=coast-half*.055*Math.sin(phase*2+.47);
  const [x,z,dx,dz]=place(plan,city,distance);
  const beat=distance/(stride*size);
  origin.set(x,z,dx,dz);
  gait.set(beat-Math.floor(beat),size,Math.sin(.92*elapsed),.4*Math.sin(phase*4)+.22*Math.sin(elapsed*.57));
  if(!body) return;
  const [,,ax,az]=place(plan,city,distance+1.1*size);
  const wander=Math.sin(elapsed*.39)+Math.sin(elapsed*.253+1.3);
  body.poise.set(
    footfall(plan,city,distance,body.rest,1,body.left),
    footfall(plan,city,distance,body.rest,-1,body.right),
    .85*bearing(dx,dz,ax,az)+.42*Math.sign(wander)*ease(.95,1.6,Math.abs(wander)),
    .05+.07*Math.sin(elapsed*.47)-.08*bump(Math.sin(elapsed*.195),.3));
}

const vertex=(cast,count,street)=>`
  ${street?.perspective??""}${street?.illumination?.vertex??""}
  attribute vec4 rig;
  attribute vec3 dye,trim;
  attribute float make,shade;
  varying vec3 surface,fabric,accent,lamplit,sight;
  varying vec4 stitch,prints;
  flat varying float role;
  uniform float clock;
  ${street?"uniform vec3 viewer;":""}
  uniform vec4 trail[${count}],gait[${count}],feet[${count*2}],poise[${count}],hinge[${count}],ember[${count}];
  const float hip=${cast.hip.toFixed(3)},rest=${cast.rest.toFixed(3)},throat=${cast.throat.toFixed(3)};
  vec2 turned(vec2 p,float a){
    float c=cos(a),s=sin(a);
    return vec2(c*p.x+s*p.y,c*p.y-s*p.x);
  }
  void main(){
    int i=int(rig.x+.5);
    float region=rig.y,follow=rig.z,slack=rig.w;
    vec4 path=trail[i],stepper=gait[i],look=poise[i],grip=hinge[i],lamp=ember[i];
    vec4 leftFoot=feet[i*2],rightFoot=feet[i*2+1];
    float beat=stepper.x*6.283185;
    float shift=.017*cos(beat-1.885),bob=.0075*cos(2.*beat-3.77);
    float swing=cos(beat-.35),late=cos(beat-1.5);
    vec3 p=position,n=normal;
    role=make;
    stitch=vec4(uv,p.y,shade);
    prints=vec4(leftFoot.xy,rightFoot.xy);
    accent=trim*trim;
    fabric=dye*dye;
    vec3 near=lamp.xyz-p;
    float ownLight=lamp.w*(.25+.75*max(0.,dot(n,normalize(near))))/(.05+dot(near,near));
    float upper=smoothstep(.12,hip,p.y);
    if(region<7.){
      float rigid=step(3.5,region);
      vec3 body=p;
      float sway=.055*swing;
      float twist=sway*max(rigid,smoothstep(hip,1.3,p.y))-.05*swing*smoothstep(.3,hip,p.y)*(1.-smoothstep(hip,1.2,p.y))*(1.-rigid);
      if(region==4.){
        vec3 q=p-vec3(0.,throat,-.01);
        float turn=(look.z-.8*sway)*follow,nod=look.w*follow;
        q.yz=vec2(cos(nod)*q.y-sin(nod)*q.z,cos(nod)*q.z+sin(nod)*q.y);
        n.yz=vec2(cos(nod)*n.y-sin(nod)*n.z,cos(nod)*n.z+sin(nod)*n.y);
        q.xz=turned(q.xz,turn);
        n.xz=turned(n.xz,turn);
        body=q+vec3(0.,throat,-.01);
      }
      if(region==5.){
        float side=grip.w,reach=follow*${cast.reach.toFixed(3)}*side*-swing;
        vec3 q=p-vec3(side*.11,1.29,0.);
        q.yz=vec2(cos(reach)*q.y+sin(reach)*q.z,cos(reach)*q.z-sin(reach)*q.y);
        n.yz=vec2(cos(reach)*n.y+sin(reach)*n.z,cos(reach)*n.z-sin(reach)*n.y);
        body=q+vec3(side*.11,1.29,0.);
        body.z+=.045*slack*side*-late;
        body.x+=.012*slack*(late+.8*stepper.z);
      }
      if(region==6.){
        vec3 q=p-grip.xyz;
        vec2 tilt=vec2(.012*stepper.z-.35*shift,.014*sin(.84*clock+.063*path.y)+.006*cos(2.*beat-1.6));
        float turn=.07*stepper.w-sway;
        q.xz=turned(q.xz,turn);
        q+=vec3(tilt.x*q.y,-dot(tilt,q.xz),tilt.y*q.y);
        q.y-=.6*bob;
        body=mix(p,q+grip.xyz,follow);
        vec3 m=n;
        m.xz=turned(m.xz,turn)+tilt*m.y;
        n=mix(n,m,follow);
        body.z+=.03*slack*(1.-smoothstep(1.,1.25,p.y))*late;
        body.x+=.012*slack*(1.-smoothstep(1.,1.25,p.y))*(late+.8*stepper.z);
      }
      if(region==0.){
        body.x+=slack*(.035*cos(beat-2.6)+.012*stepper.z);
        body.z-=slack*(.018+.02*cos(2.*beat-1.1));
      }
      body.xz=turned(body.xz,twist);
      n.xz=turned(n.xz,twist);
      body+=vec3(shift*upper,bob*upper,.02*smoothstep(hip,1.6,p.y));
      if(region==1.){
        float fall=clamp((hip-p.y)/(hip-.1),0.,1.1);
        vec2 around=normalize(p.xz+vec2(.0001,0.));
        vec2 apart=leftFoot.xy-rightFoot.xy;
        float ahead=smoothstep(-.8,.8,dot(around,apart)/max(length(apart),.12));
        vec2 pull=mix(rightFoot.xy+vec2(rest,0.),leftFoot.xy-vec2(rest,0.),ahead);
        float drag=length(pull);
        body.xz+=pull*(fall*mix(fall,1.,.45));
        body.y+=fall*fall*(.55*mix(rightFoot.z,leftFoot.z,ahead)+.12*drag*drag);
        body.xz-=around*(.012*fall*sin(3.14159*fall)*drag*4.);
        n.y-=.55*fall*dot(around,pull);
      }
      if(region==2.||region==3.){
        vec4 foot=region==2. ? leftFoot : rightFoot;
        float side=region==2. ? 1. : -1.,yaw=region==2. ? look.x : look.y;
        vec3 q=p-vec3(side*rest,0.,foot.w>0. ? .11 : -.1);
        float c=cos(foot.w),s=sin(foot.w);
        q.yz=vec2(c*q.y-s*q.z,c*q.z+s*q.y);
        q.z+=foot.w>0. ? .11 : -.1;
        q.y=max(q.y,.2*p.y);
        q.xz=turned(q.xz,yaw)+foot.xy;
        q.y+=foot.z;
        body=mix(body,q,follow);
        n.xz=turned(n.xz,yaw*follow);
      }
      p=body;
    } else {
      stitch.xy=p.xz;
    }
    mat2 along=mat2(path.w,-path.z,path.z,path.w);
    p*=stepper.y;
    p.xz=path.xy+along*p.xz;
    n=normalize(n);
    n.xz=along*n.xz;
    lamplit=vec3(1.)+vec3(1.,.42,.12)*ownLight;
    ${street?"lamplit=streetLight(p,n)+vec3(1.,.42,.12)*ownLight;\n    vec4 site=street(p);\n    sight=viewer-site.xyz/site.w;":"sight=vec3(0.,.5,.86);"}
    if(region==7.) lamplit=vec3(stepper.x,lamp.w,length(leftFoot.zw)+length(rightFoot.zw));
    surface=n;
    gl_Position=projectionMatrix*modelViewMatrix*${street?"street(p)":"vec4(p,1.)"};
    ${street?.depth??""}
  }
`;

const fragment=`
  varying vec3 surface,fabric,accent,lamplit,sight;
  varying vec4 stitch,prints;
  flat varying float role;
  float stroke(float x,float wide,float aa){
    return 1.-smoothstep(wide,wide+aa,abs(x));
  }
  float chance(vec2 cell){
    return fract(sin(dot(cell,vec2(12.9898,78.233)))*43758.5453);
  }
  float blossom(vec2 d,float aa){
    float r=length(d);
    vec2 u=d/max(.0001,r);
    float c=u.x*u.x,five=u.x*(16.*c*c-20.*c+5.);
    float rim=.74+.26*five;
    float leaf=1.-smoothstep(rim-aa,rim+aa,r);
    return leaf*(1.-.75*stroke(r-.2,.045,aa));
  }
  float scattered(vec2 q,float size,float aa){
    vec2 cell=floor(q);
    float a=chance(cell)*6.283,s=sin(a),c=cos(a);
    vec2 d=fract(q)-.5-.3*(vec2(chance(cell+3.7),chance(cell+9.1))-.5);
    float grow=size*(.62+.55*chance(cell+5.3));
    return blossom(mat2(c,-s,s,c)*d/grow,aa/grow);
  }
  float woven(float weave,vec2 q,vec2 spread){
    float px=max(spread.x,spread.y);
    if(weave==1.){
      vec2 g=q/.019;
      g.x+=.5*mod(floor(g.y),2.);
      float aa=px/.019;
      return mix(1.-smoothstep(.15,.21+aa,length(fract(g)-.5)),.1,smoothstep(.35,.9,aa));
    }
    if(weave==2.){
      float g=q.x/.024,aa=px/.024;
      float fine=stroke(fract(g)-.5,.07,.05+aa)+.45*stroke(fract(g+.27)-.5,.02,.04+aa);
      return mix(min(1.,fine),.2,smoothstep(.35,.9,aa));
    }
    if(weave==3.){
      vec2 g=q/vec2(.07,.035);
      float aa=px/.05,ring=0.;
      for(int k=0;k<3;k++){
        float row=floor(g.y)-float(k)+1.;
        vec2 d=vec2(fract(g.x+.5*mod(row,2.))-.5,(g.y-row)*.5);
        float r=length(d);
        if(r<.5&&d.y>=0.) ring=max(stroke(r-.44,.035,.03+aa),max(stroke(r-.29,.025,.03+aa),stroke(r-.14,.025,.03+aa)));
      }
      return mix(ring,.3,smoothstep(.2,.6,aa));
    }
    if(weave==4.){
      vec2 g=q/.095;
      float aa=.03+px/.095;
      float flower=max(scattered(g,.42,aa),.6*scattered(g*1.7+4.3,.26,aa*1.7));
      return mix(flower,.24,smoothstep(.3,.8,aa));
    }
    if(weave==5.){
      vec2 g=mat2(.7071,.7071,-.7071,.7071)*q/.036;
      float aa=px/.036;
      vec2 d=fract(g)-.5;
      float lattice=max(stroke(abs(d.x)-.5,.05,.04+aa),stroke(abs(d.y)-.5,.05,.04+aa));
      return mix(max(lattice,blossom(d/.36,.06+aa)),.42,smoothstep(.3,.8,aa));
    }
    if(weave==6.){
      vec2 g=fract(q/.034)-.5;
      float aa=px/.034;
      return mix(.5+.5*clamp(g.x*g.y*18./(.4+6.*aa),-1.,1.),.5,smoothstep(.3,.8,aa));
    }
    if(weave==7.){
      vec2 back=q-vec2(0.,1.22),front=vec2(abs(q.x)-.402,q.y-1.13);
      vec2 d=dot(back,back)<dot(front,front) ? back/.03 : front/.021;
      float r=length(d),aa=.05+length(spread*d)/(.026*max(.001,r));
      return max(stroke(r-.9,.08,aa),blossom(d/.72,aa))*min(1.,.045/max(.001,px));
    }
    if(weave==8.){
      vec2 g=q/vec2(.11,.1),h=g*1.9+4.3;
      float aa=.03+px/.1;
      float growth=1.1-1.1*smoothstep(.12,.62,(floor(g.y)+.5)*.1),buds=.8-.8*smoothstep(.12,.62,(floor(h.y)-3.8)*.0526);
      float bank=q.y-.13-.035*sin(q.x*19.)-.02*sin(q.x*43.+1.);
      float shore=max(stroke(bank,.003,.003+px),max(.7*stroke(bank+.022,.002,.003+px),.5*stroke(bank+.044,.002,.003+px)));
      float flower=max(scattered(g,.46,aa)*step(chance(floor(g)+1.9),growth),.7*scattered(h,.3,aa*1.9)*step(chance(floor(h)+2.3),buds));
      return mix(max(flower,shore),.24*clamp(growth,0.,1.),smoothstep(.3,.8,aa));
    }
    return 0.;
  }
  void main(){
    float weave=floor(role/16.),kind=role-16.*weave;
    vec3 color=fabric;
    float opacity=1.;
    if(kind==0.){
      vec2 q=stitch.xy;
      float torso=1.-smoothstep(.1,.95,length(q*vec2(1.35,1.05)));
      vec2 l=(q-prints.xy)*vec2(14.,6.6),r=(q-prints.zw)*vec2(14.,6.6);
      float tread=exp(-dot(l,l))+exp(-dot(r,r));
      opacity=1.-(1.-.55*torso)*(1.-.6*min(1.,tread));
      color=vec3(.002,.002,.004);
      float ripple=0.;
      vec2 grain=fwidth(q);
      for(int k=0;k<2;k++){
        float age=fract(lamplit.x+.5*float(k))*1.55;
        vec2 d=q-(k==0 ? prints.xy : prints.zw);
        float r=length(d),ring=r-.07-.3*age,aa=.012+length(grain*d)/max(.001,r);
        ripple+=(stroke(ring,.002,aa)+.55*stroke(ring+.055,.002,aa))*(1.-smoothstep(.25,1.,age))*min(1.,.014/aa);
      }
      color+=vec3(.34,.33,.32)*ripple;
      opacity=max(opacity,.3*min(1.,ripple));
      float pool=lamplit.y*exp(-4.2*dot(q-vec2(-.2,.38),q-vec2(-.2,.38)));
      color+=vec3(1.,.45,.13)*pool*3.4;
      opacity=max(opacity,.3*min(1.,pool*12.));
      opacity*=1.-smoothstep(.9,1.25,length(q*vec2(1.,.8)));
      if(opacity<.012) discard;
    } else {
      vec3 n=normalize(surface),eye=normalize(sight);
      if(dot(n,eye)<0.) n=-n;
      vec2 q=stitch.xy;
      float height=stitch.z,hollow=stitch.w;
      vec2 spread=fwidth(q);
      float px=max(spread.x,spread.y);
      vec3 key=normalize(vec3(-.61,.64,.44));
      float lit=dot(n,key),rim=1.-abs(dot(n,eye));
      float gloss=max(0.,dot(n,normalize(key+eye)));
      float shine=.05,polish=14.,soft=.12;
      vec3 base=fabric,emission=vec3(0.);
      if(kind==1.){
        float x=abs(q.x),y=q.y;
        vec2 iris=vec2((x-.4)*.0745,(y-.527)*.224)*(weave==1. ? 1. : .86);
        float aa=.0004+.0745*px;
        float lid=.0062-22.*iris.x*iris.x,low=-.0032+13.*iris.x*iris.x;
        float open=smoothstep(low-aa,low+aa,iris.y)*(1.-smoothstep(lid-aa,lid+aa,iris.y));
        float lash=(1.-smoothstep(.0011,.0017+aa,abs(iris.y-lid)))*(1.-smoothstep(.0145,.0175,abs(iris.x-.001)));
        float crease=(1.-smoothstep(.0006,.0016+aa,abs(iris.y-lid-.0042)))*(1.-smoothstep(.01,.016,abs(iris.x)));
        float pupil=1.-smoothstep(.0048,.0056+aa,length(iris-vec2(-.0003,.0012)));
        float arch=(y-.628)*.224+7.*(iris.x-.004)*(iris.x-.004);
        float thick=weave==1. ? .0032 : .0014;
        float brow=(1.-smoothstep(thick,thick+.0016+aa,abs(arch)))*(1.-smoothstep(.0145,.019,abs(iris.x-.002)));
        vec2 mouth=vec2(q.x*.0745,(y-.197)*.224);
        float corner=weave==2. ? .0135 : .0195;
        float bow=.0062*(1.-pow(min(1.,abs(mouth.x)/corner),2.2));
        float lips=(1.-smoothstep(bow-aa,bow+aa+.0004,abs(mouth.y)))*(1.-smoothstep(corner*.9,corner*1.02,abs(mouth.x)));
        float part=(1.-smoothstep(.0005,.0012+aa,abs(mouth.y+.0004-3.*mouth.x*mouth.x)))*(1.-smoothstep(corner*.85,corner*1.08,abs(mouth.x)));
        vec2 cheek=vec2((x-.52)*.0745,(y-.37)*.224);
        float flush=exp(-dot(cheek,cheek)*3400.)*(weave==1. ? .22 : weave==2. ? .4 : .5);
        base=mix(base,base*vec3(1.22,.62,.55),flush);
        base=mix(base,accent,lips*(weave==2. ? .96 : weave==3. ? .72 : .4));
        base=mix(base,base*.22,part*.8);
        base=mix(base,base*.62,crease*.5);
        base=mix(base,mix(vec3(.62,.58,.55),vec3(.022,.012,.01),pupil),open*(1.-smoothstep(.0125,.0155,abs(iris.x))));
        base=mix(base,vec3(.02,.012,.012),max(lash*.92,brow*(weave==2. ? .78 : .84)));
        if(weave==2.) base=mix(base,vec3(.55,.03,.03),.55*(1.-smoothstep(.0022,.004+aa,length(iris-vec2(.0165,.0035)))));
        soft=.3;
        shine=weave==2. ? .035 : .05;
        polish=9.;
        emission=base*vec3(.09,.035,.022);
      } else if(kind==8.){
        if(weave==1.) base*=1.-.42*stroke(fract(q.y)-.5,.0,.13)*smoothstep(-.5,.1,cos(q.x));
        soft=.28;
        emission=base*vec3(.09,.035,.022);
      } else if(kind==2.){
        float strand=.5+(.2*sin(q.x*61.+3.*sin(q.y*5.))+.17*sin(q.x*37.+1.3)+.13*sin(q.x*97.+q.y*4.))*(1.-smoothstep(.01,.05,px));
        base*=.8+.4*strand;
        shine=.17*(.6+.4*strand);
        polish=22.;
        soft=0.;
      } else if(kind==3.){
        float amount=woven(weave,q,spread);
        base=mix(base,accent,amount*(weave==1. ? .6 : .86));
        float damp=1.-smoothstep(.09,.4,height);
        base*=1.-.34*damp;
        base*=.955+.045*sin(q.x*900.)*sin(q.y*900.)*(1.-smoothstep(.0006,.0016,px));
        shine=.045+.17*damp+(weave==5. ? .1 : 0.);
        polish=mix(9.,34.,damp);
        soft=.16;
      } else if(kind==4.){
        shine=.34;
        polish=38.;
      } else if(kind==5.){
        float under=step(1.5,q.y),r=q.y-2.*under;
        float t=abs(fract(q.x)-.5)*2.;
        float ribbed=1.-smoothstep(.035,.075+fwidth(q.x)*1.4,(1.-t)*r);
        float a=q.x*.314159;
        vec2 disc=r*vec2(sin(a),cos(a));
        float aa=.004+fwidth(r);
        float fibre=.96+.04*sin(q.x*83.)*(1.-smoothstep(.01,.03,fwidth(q.x)));
        float mark=0.,dark=0.;
        if(weave==1.){
          mark=stroke(r-.635,.105,aa);
          dark=max(stroke(r-.51,.009,aa),stroke(r-.76,.009,aa));
        }
        if(weave==2.){
          mark=max(stroke(r-.9,.055,aa),stroke(r-.3,.012,aa));
          dark=stroke(r-.81,.007,aa);
        }
        if(weave==3.){
          float seat=fract(q.x*.5+.25)-.5;
          mark=max(blossom(vec2(seat*r*3.9,(r-.64)*6.2),.05+aa*4.),blossom(vec2((fract(q.x*.5+.75)-.5)*r*6.,(r-.38)*9.),.05+aa*6.)*.8);
          mark=max(mark,max(stroke(r-.9,.012,aa),stroke(r-.94,.006,aa)));
        }
        if(weave==4.){
          float moon=length(disc-vec2(.1,.12));
          mark=stroke(moon-.52,.02+.13*smoothstep(-.6,.7,disc.x+disc.y),aa);
          dark=stroke(r-.93,.01,aa);
        }
        base=mix(base,accent,mark*.93);
        base=mix(base,base*.28,dark);
        base*=fibre*(.82+.24*t);
        base*=1.-.72*ribbed;
        emission=base*vec3(.54,.29,.2)*(.3+.6*r)*(1.-.8*ribbed)*mix(1.,1.5,under);
        base*=mix(1.,.55,under);
        shine=.13*(1.-under);
        polish=26.;
        soft=.3;
      } else if(kind==6.){
        shine=.9;
        polish=20.;
        emission=base*.1;
      } else if(kind==7.){
        float hoop=.5+.5*cos(q.y*62.);
        float crest=blossom(vec2((fract(q.x*.5)-.5)*5.2,(q.y-.5)*3.6),.08);
        emission=base*(1.15+1.1*(1.-rim))*(.74+.26*hoop)*(1.-.75*crest)+accent*crest*.4;
        base*=.1;
        shine=0.;
      } else {
        float t=abs(fract(q.x)-.5)*2.;
        float seam=1.-smoothstep(.02,.06+fwidth(q.x)*1.4,(1.-t)*q.y);
        base*=(1.-.4*seam)*(.86+.14*t);
        emission=base*vec3(.2,.17,.2);
        shine=.3;
        polish=30.;
      }
      vec3 fill=vec3(.34,.46,.73)*(.8+.2*n.y)+vec3(1.15,.71,.34)*max(0.,(lit+soft)/(1.+soft));
      color=base*fill*hollow*lamplit+emission*(.5+.5*hollow);
      float glint=pow(gloss,polish),edge=rim*rim*rim;
      color+=(vec3(.55,.62,.78)*glint+vec3(.17,.23,.34)*edge)*shine*(.3+.7*hollow)*lamplit;
      if(kind==6.) color+=fabric*glint*1.6*lamplit;
      if(kind==3.) color+=base*edge*.55*hollow*lamplit;
    }
    gl_FragColor=vec4(color,opacity);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function promenade(THREE,kit,city,street) {
  const plans=lanes[city?1:0], cast=city?commuters:townsfolk;
  const vectors=count=>Array.from({length:count},()=>new THREE.Vector4());
  const trail=vectors(plans.length), gait=vectors(plans.length), feet=vectors(plans.length*2), poise=vectors(plans.length);
  const settled=list=>({value:plans.map((_,i)=>new THREE.Vector4(...list[i%list.length]))});
  const uniforms={trail:{value:trail},gait:{value:gait},feet:{value:feet},poise:{value:poise},hinge:settled(cast.hinges),ember:settled(cast.embers),clock:kit.phase.time};
  if(street) Object.assign(uniforms,{vista:street.vista,viewer:street.uniforms.viewer},street.illumination.uniforms);
  const material=new THREE.ShaderMaterial({
    side:THREE.DoubleSide,forceSinglePass:true,transparent:true,depthWrite:true,
    onBeforeCompile:writeLayerDepth,
    uniforms,vertexShader:vertex(cast,plans.length,street),fragmentShader:fragment,
  });
  const figures=new THREE.Mesh(THREE.scenery(city?'skyline/commuters':'kyoto/people',()=>cast.build(THREE,plans.length)),material);
  figures.frustumCulled=false;
  figures.name=city?'Last train commuters':'Evening promenade';
  figures.raycast=()=>{};
  figures.userData.light=figures.userData.crosses=figures.userData.roams=true;
  figures.layers.enable(2);
  figures.renderOrder=-2;
  kit.root.add(figures);
  const bodies=plans.map((_,i)=>({rest:cast.rest,left:feet[i*2],right:feet[i*2+1],poise:poise[i]}));
  const advance=time=>{
    for(let i=0;i<plans.length;i++) stepRoute(plans[i],city,time,trail[i],gait[i],bodies[i]);
  };
  advance(0);
  kit.tick(advance);
  return figures;
}
