import * as THREE from 'three';
import { scenery } from './scenery.js';
import { artwork } from './artwork.js';
import { farmGrove } from './farm-grove.js';
import { farmMesh } from './farm-mesh.js';
import { prairieWind } from './farm-wind.js';
import { gustCycle, fenceHit, roofHit, railHit, sheetTear } from './farm-clock.js';

const vertexShader = prairieWind+`
  attribute vec4 motion, surface;
  uniform vec3 bank;
  attribute vec3 tint;
  attribute float finish;
  flat varying vec3 albedo;
  varying vec4 finishDetail;
  varying vec3 point, rest, viewRay;
  flat varying float materialId;
  mat2 rotateBy(float a) { float c = cos(a), s = sin(a); return mat2(c,s,-s,c); }
  float win(float x,float a,float b,float c,float d){return smoothstep(a,b,x)*(1.-smoothstep(c,d,x));}
  float slam(float u,float t0,float t1,float t){float p=smoothstep(t0-1.2,t0,u),d=max(0.,u-t1);return p*(1.-p)*(.9+.3*sin(24.*t))+win(u,t0-.15,t0+.45,t1-.75,t1)*(1.+.1*sin(13.*t))+.26*step(t1,u)*abs(sin(d*8.7))*exp(-3.4*d);}
  vec3 arc(vec3 p0,vec3 p1,float a,float h,float sd){
    bool hp=h>0.;if(hp&&a<=1.2){float k=a/1.2;return mix(p0,p1,k)+vec3(0.,h*4.*k*(1.-k),0.);}
    float d=hp?a-1.2:a,l=smoothstep(0.,3.,d),r=7.+sin(sd)*2.+d,g=1.2+sd*.2+d*1.4;
    return mix(hp?p1:p0,vec3(24.+r*cos(g),6.5+d*4.8,-32.+r*sin(g)),l)+vec3(-3.2*(1.-l)*d,d*2.+2.*win(d,0.,.8,1.6,3.4),-1.9*(1.-l)*d);
  }
  void main() {
    vec3 p = position;
    float t = seconds, lv = step(.0001,t), u = lv*mod(t,${gustCycle}.);
    if (motion.w < 0.) {
      float h = max(0.,p.y);
      bool tree = motion.w>-.04;
      vec2 root = tree ? motion.xz : p.xz;
      vec3 wind = windAt(root,t-(tree ? .24 : .042));
      vec2 offset = wind.xy*(-motion.w*h*h*(.133+1.17*wind.z));
      if (tree) {
        float tip = smoothstep(.34,3.1,length(p.xz-root))*smoothstep(2.,5.,h), phase = dot(p.xz-root,vec2(1.4,.91))-.71*h;
        float spring = sin(t*4.73+phase)+.44*sin(t*7.93+phase*1.53);
        vec3 branch = windAt(p.xz,t-.077);
        offset += tip*(branch.xy*(.56*branch.z+.168*spring)+vec2(-wind.y,wind.x)*.162*sin(t*3.5+phase));
        p.y += tip*(.123*spring-.242*branch.z);
        if (finish==3. && surface.z>0.) {
          float flutter = 10.6*t+surface.z*36.+phase, flexion = surface.y*(.06+.129*branch.z);
          p.y += flexion*(sin(flutter)+surface.x*.47*cos(1.42*flutter));
          offset += branch.xy*flexion*(1.+.59*sin(.79*flutter));
        }
      } else if (motion.w<-.1) offset += wind.xy*h*.26*wind.z;
      else {offset*=1.45;float ht=u-${fenceHit},dx=p.x-31.8;if(ht>0.&&ht<2.2)offset+=vec2(-.22,-.58)*h*lv*exp(-.11*dx*dx-2.4*ht)*sin(22.*ht)*min(1.,ht*25.);}
      p.xz += offset;
      p.y -= .43*dot(offset,offset)/max(.3,h);
    } else if (motion.w > 0.) {
      vec3 local = p-motion.xyz;
      float mw = motion.w;
      if (motion.y < 0.) {
        float life = fract(t*.086+mw), age = 12.*life;
        vec3 squall = windAt(motion.xz+vec2(-1.,-2.)*motion.y,t);
        float radius = 5.+squall.z*1.8+(-motion.y)*(1.-life*.52)+life*life*14., angle = mw*71.+life*9.;
        vec3 center = vec3(24.+4.*sin(life*4.),.5+life*life*48.+.63*life*sin(3.*angle),-32.);
        center.xz += radius*vec2(cos(angle),sin(angle))+squall.xy*squall.z*2.;
        local *= win(life,0.,.08,.69,1.);
        local.xy = rotateBy(age*4.7)*local.xy;
        local.yz = rotateBy(age*(6.+sin(mw)*3.))*local.yz;
        p = center+local;
      } else if (mw<47.) {
        float age=max(0.,t-mw),radius,angle;
        vec3 center, storm=windAt(motion.xz,t);
        float flap = (.034+.233*storm.z)*smoothstep(mw-2.,mw,t)*(.59+.41*sin(13.*t+mw))*(1.-smoothstep(0.,.39,age));
        float dx=motion.x-31.,side=sign(dx);
        vec2 hinge=vec2(-side*.285,(abs(dx)>2.28?1.32:.39)*.285-.0185);
        float wv=lv*win(u,2.,3.4,5.,7.)*(.16+.23*fract(mw*6.)+.18*sin(17.*t+mw*9.));
        local.xy = rotateBy(side*(flap+wv*(1.-smoothstep(0.,.4,age))))*(local.xy-hinge)+hinge;
        float lift = smoothstep(.0,2.6,age), sm = sin(mw);
        radius = 9.+sm*2.; angle = 1.35+age*1.18;
        center = mix(motion.xyz,vec3(24.+radius*cos(angle),13.,-32.+radius*sin(angle)),lift);
        center.xz += storm.xy*(1.-lift)*age*(2.+4.*storm.z);
        center.y += age*(2.3+.78*sm)+.52*sin(age*5.);
        local *= 1.-smoothstep(6.,10.,age);
        local.xy = rotateBy(age*4.7)*local.xy;
        local.yz = rotateBy(age*(6.+sin(mw)*3.))*local.yz;
        p = center+local;
      } else if (mw<50.) {
        if(mw<49.){float s=clamp(local.z/3.3,0.,1.),a=lv*1.62*slam(u,3.25,${roofHit},t);local.xy=rotateBy(-.08*a*s)*local.xy;local.zy=rotateBy(a*(.64+.46*s))*local.zy;}
        else{float a=lv*.82*slam(u,3.35,${railHit},t);local.xy=rotateBy(a)*local.xy;local.xz=rotateBy(-.45*a)*local.xz;}
        p=motion.xyz+local;
      } else if (mw < 99.) {
        float id=mw-50.,a=u-${sheetTear}-id*.25,sh=step(id,.5),sz=sh*clamp((local.z+1.75)/3.5,0.,1.);
        if(a<0.){float pr=lv*smoothstep(-1.1,0.,a)*(.42+.1*sin(24.*t+id)*(1.-smoothstep(-.2,0.,a)));local.zy=rotateBy(pr*sz)*local.zy;local.xy=rotateBy(pr*(1.-sh))*local.xy;p=motion.xyz+local;}
        else if(u<10.7){float b1=step(1.5,id);local.zy=rotateBy(.42*(1.-smoothstep(0.,.6,a))*sz)*local.zy;local.xy=rotateBy(.42*(1.-sh)+(b1>.5&&a>1.2?9.6-4.*a:4.*a))*local.xy;local.yz=rotateBy(a*4.5)*local.yz;p=arc(motion.xyz,vec3(34.5,.75,-5.2),a,1.5*b1,2.1+id*3.)+local*(1.-smoothstep(9.6,10.7,u));}
        else{p=motion.xyz+local*smoothstep(12.2,12.45,u);p.y-=mix(.12*id,.055,sh)*(1.-smoothstep(12.5,13.7,u));}
      } else {
        vec4 b=baleAt(t);float id=mw-100.,dt=u-${fenceHit};
        if(u<=${fenceHit}||u>=10.9){local.xy=rotateBy(b.z)*local.xy;p=vec3(b.x,.88+.06*abs(sin(b.z*2.))*win(u,3.45,3.6,5.,${fenceHit}),b.y)+local*(u<6.?1.:smoothstep(10.9,11.4,u));}
        else{local.xy=rotateBy(10.4+dt*(3.+id))*local.xy;local.yz=rotateBy(dt*(2.5-id))*local.yz;p=arc(vec3(31.8,.88,-5.),vec3(26.2+id,.92,-7.8+id*.6),dt,id<1.5?1.2+.4*id:0.,1.5+id*2.)+local*(1.-smoothstep(9.6,10.7,u));}
      }
    }
    if (motion.w>0.) p+=bank*p.y*smoothstep(7.,14.,p.y);
    finishDetail = finish<.5&&surface.w>.5 ? vec4(position-motion.xyz,1.) : surface;
    point = p; rest = position; materialId = finish; albedo = tint;
    vec4 mv = modelViewMatrix*vec4(p,1.);
    viewRay = finish < 2.5 ? -mv.xyz * mat3(modelViewMatrix) : vec3(0.);
    gl_Position = projectionMatrix*mv;
  }
`;

const fragmentShader = `
  #define M mediump
  M float m(float x){return x;}
  flat varying vec3 albedo;
  varying vec4 finishDetail;
  varying vec3 point, rest, viewRay;
  flat varying float materialId;
  float hash(vec2 p) { vec3 v = fract(p.xyx*.1031); v += dot(v,v.yzx+33.33); return fract((v.x+v.y)*v.z); }
  float weather(vec2 p) {
    vec2 cell = floor(p), f = fract(p); f *= f*(3.-2.*f);
    return mix(mix(hash(cell),hash(cell+vec2(1,0)),f.x),mix(hash(cell+vec2(0,1)),hash(cell+1.),f.x),f.y);
  }
  void main() {
    vec3 dx = dFdx(point), dy = dFdy(point), dRest = fwidth(rest);
    M vec3 c, a = albedo;
    M float py = point.y;
    const M vec3 S = vec3(-.787766,.512522,-.341681);
    if (materialId < 3.5) {
      bool leaf = materialId >= 2.5 && finishDetail.z>0.;
      M vec4 lf = vec4(0.); M float la = 0.;
      if (leaf) {
        float u = finishDetail.x, v = finishDetail.y, au = abs(u), side = step(0.,u), count = 3.+floor(finishDetail.z*2.);
        float arc = v*(count+.62)-au*.73+.19*side, aa = min(.31,fwidth(arc)*.42);
        bool off = au>.036+.217*max(0.,1.-abs(v-.863)*7.31);
        if (off && (arc<0. || arc>=count)) discard;
        float along = au/(.93-.35*v+.115*sin(finishDetail.z*12.+floor(arc)*4.));
        if (off && along>1.) discard;
        float midrib = abs(fract(arc)-.5);
        if (off && midrib>.412*sqrt(max(0.,4.*along*(1.-along)))+aa*.29) discard;
        lf = vec4(v,side,midrib,aa); la = along;
      }
      vec3 n = normalize(cross(dx,dy));
      M vec3 N = n;
      M float nds = dot(N,S);
      M vec3 L = vec3(.41,.485,.603)*(.98+.47*N.y)+vec3(2.63,1.63,.74)*max(0.,nds)+vec3(.147,.077,.026)*(1.-N.y);
      c = a*L;
      if (materialId < 2.5) {
        M vec3 E = normalize(viewRay);
        M float f1 = 1.-clamp(dot(N,E),0.,1.), fr = f1*f1*f1, dt = 1.-smoothstep(.016,.138,m(length(dRest)));
        if (materialId < .5) {
          if (finishDetail.w>.5) {M float r=length(finishDetail.xy);c=mix(c*(.82+.18*sin(r*34.)),c*.16,smoothstep(.76,.85,r)*(1.-smoothstep(.02,.05,abs(abs(finishDetail.z)-.36))));}
          else {
            vec2 b = vec2(dot(rest,cross(finishDetail.xyz,n)),dot(rest,finishDetail.xyz));
            float w = weather(b*vec2(7.3,1.618)), k = weather(b*vec2(13.8,3.21)), g = b.x*98.+5.4*w+1.8*k;
            M float mw = w, mk = k, fb = sin(g)+.59*sin(2.47*g+k);
            c = mix(c,vec3(.39,.207,.079)*L,.43*smoothstep(.626,.886,mw+dt*(.077*fb+.17*mk)))*(.71+.37*mw+.21*mk+.146*dt*fb)+vec3(.113,.077,.035)*fr;
          }
        } else if (materialId < 1.5) {
          vec2 uv = vec2(rest.x+.739*rest.z,rest.y+.46*rest.z);
          M float st = m(weather(uv*6.2))+.177*dt*m(hash(floor(uv*47.))), ru = smoothstep(.613,.946,st);
          M float gl = max(0.,dot(N,normalize(E+S))), g2 = gl*gl;
          if (finishDetail.w>.5 && finishDetail.w<1.5) c = mix(c,vec3(.256,.124,.047)*L,(1.-smoothstep(.09,.74,py))*smoothstep(.259,.755,st)*.79)+vec3(.064,.059,.046)*(fr+.45*g2*g2*gl);
          else {
            M float g4 = g2*g2, g8 = g4*g4;
            c = mix(c,vec3(.317,.084,.021)*L,ru*.58)+vec3(2.15,1.38,.69)*(g8*g8*g8*g2*gl)*(1.-ru);
            if (finishDetail.w>1.5) {
              vec2 tile = rest.x<34.5 ? vec2((rest.z+12.895)/.58,abs(rest.x-31.)/.57) : vec2((rest.x-34.644)/.541,abs(rest.z+10.71)/.437), sm = fract(tile);
              M float sx = sm.x, sy = sm.y, rib = min(sx,1.-sx);
              c = c*(.68+.39*m(weather(tile*vec2(6.,1.4)))+.21*sy-.31*(1.-smoothstep(.012,.12,rib)))+vec3(.28,.217,.147)*dt*(1.-smoothstep(.029,.073,length(vec2(rib-.14,sy-.814))))+vec3(.077,.107,.16)*fr;
            } else c += mix(vec3(.39,.149,.035),vec3(.36,.546,.74),smoothstep(-.12,.44,reflect(-E,N).y))*(.085+.46*fr)*(1.-ru);
          }
        } else {
          vec2 uv = vec2(rest.x+.739*rest.z,rest.y+.46*rest.z);
          M vec3 r = reflect(-E,N);
          c = a*(.42+.59*smoothstep(-.17,.62,r.y+m(weather(uv*2.31))*.42))+vec3(.24,.341,.48)*(smoothstep(.77,.882,m(fract(uv.x*.73+uv.y*.416+float(r.x)*.491)))*.66+fr);
          if (abs(rest.x-37.35)<.385 && rest.z> -8.4 && rest.z< -8.) c += vec3(1.74,.611,.123)*(.55+.38*m(weather(rest.xy*4.)));
        }
        if (rest.z< -6. && rest.y<3.22) {
          vec3 P = vec3(37.35,2.321,-7.725)-rest, Q = vec3(31.15,1.52,-7.6)-rest;
          c += vec3(3.3,1.24,.314)*(m(max(0.,dot(n,normalize(P)))/(1.+4.7*dot(P,P)))+.54*m(max(0.,dot(n,normalize(Q)))/(1.+2.8*dot(Q,Q))))*(.116+a);
        }
      } else {
        if (leaf) c = c*(.67+.4*lf.x+.27*lf.y+.28*(1.-smoothstep(.012,.117+lf.w,lf.z)))+vec3(.063,.049,.005)*smoothstep(.68,1.,la);
        c = c*(.57+.62*smoothstep(3.,11.,py))+a*vec3(.91,.644,.143)*max(0.,-nds);
      }
    } else if (materialId < 4.5) c = a*(.62+.42*m(weather(rest.xz*5.6)));
    else c = rest.x>34. ? vec3(5.1,2.32,.66) : vec3(2.61,.716,.103)*exp(-.63*m(length(rest.xy-vec2(31.19,1.69))))*(.51+.49*m(weather(rest.xy*vec2(19.,1.7))));
    gl_FragColor = vec4(c*(.45+.55*smoothstep(0.,1.16,py))+vec3(.009,.011,.014),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function damageGeometry(random) {
  const farm = farmMesh(random);
  artwork.barn(farm);
  artwork.farmhouse(farm);
  farmGrove(farm);
  artwork.tractor(farm);
  for (let i=0; i<113; i++) {
    const size = .1+random()**3*.86;
    farm.box(24,-1-random()*6,-32,size,.046,size*.51,random()<.6 ? 0x785032 : 0x483328,0,.01+random());
  }
  return farm.geometry();
}

export function prairieDamage(add,random,seconds,bank={value:new THREE.Vector3()}) {
  const geometry = scenery('farm',() => damageGeometry(random));
  return add('Wind damage',geometry,new THREE.ShaderMaterial({
    vertexShader, fragmentShader, side: THREE.DoubleSide, uniforms: { seconds, bank },
  }),0);
}
