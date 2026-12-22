import * as THREE from 'three';
import { scenery } from './scenery.js';
import { artwork } from './artwork.js';
import { farmGrove } from './farm-grove.js';
import { farmMesh, metal, plank, soil } from './farm-mesh.js';
import { farmBench } from './farm-relief.js';
import { prairieWind } from './farm-wind.js';
import { gustCycle, fenceHit, roofHit, railHit, sheetTear } from './farm-clock.js';
import { funnelAxisGlsl, funnelPath, glslFloat } from './squall-field.js';

const vertexShader = prairieWind+`
  attribute vec4 motion, surface;
  uniform vec3 bank, eye;
  uniform float rise;
  attribute vec3 tint;
  attribute float finish;
  flat varying vec3 albedo;
  varying vec4 finishDetail;
  varying vec3 point, rest, viewRay;
  varying float covered;
  flat varying float materialId;
  mat2 rotateBy(float a) { float c = cos(a), s = sin(a); return mat2(c,s,-s,c); }
  float win(float x,float a,float b,float c,float d){return smoothstep(a,b,x)*(1.-smoothstep(c,d,x));}
  float slam(float u,float t0,float t1,float t){float p=smoothstep(t0-1.2,t0,u),d=max(0.,u-t1);return p*(1.-p)*(.9+.3*sin(24.*t))+win(u,t0-.15,t0+.45,t1-.75,t1)*(1.+.1*sin(13.*t))+.26*step(t1,u)*abs(sin(d*8.7))*exp(-3.4*d);}
  ${funnelAxisGlsl}
  float coreRadius(float y) { float h = clamp(y*(1./${glslFloat(funnelPath.height)}),0.,1.); return 3.9+h*(7.8+12.5*h*h); }
  vec3 passFunnel(vec3 from,vec3 ray,float y,float t) {
    vec2 axis = funnelAxis(y,t)-from.xz;
    float along = clamp(dot(axis,ray.xz)/max(.0001,dot(ray.xz,ray.xz)),0.,1.);
    return vec3(along,from.y+ray.y*along,length(axis-ray.xz*along));
  }
  float behindFunnel(vec3 at,vec3 viewer,vec3 lean,float t) {
    float level = viewer.y/(1.+lean.y);
    vec3 from = vec3(viewer.x-lean.x*level,level,viewer.z-lean.z*level), ray = at-from;
    vec3 pass = passFunnel(from,ray,passFunnel(from,ray,passFunnel(from,ray,at.y,t).y,t).y,t);
    float core = coreRadius(pass.y);
    return smoothstep(0.,2.,(1.-pass.x)*length(ray))*(1.-smoothstep(.62*core,.95*core,pass.z))*(1.-smoothstep(36.,60.,pass.y));
  }
  vec3 arc(vec3 p0,vec3 p1,float a,float h,float sd,float t,float u){
    bool hp=h>0.;if(hp&&a<=1.2){float k=a/1.2;return mix(p0,p1,k)+vec3(0.,h*4.*k*(1.-k),0.);}
    float d=hp?a-1.2:a,l=smoothstep(0.,3.,d),ej=smoothstep(7.3,10.1,u);
    vec3 base=hp?p1:p0;
    float y=mix(base.y,6.5+d*3.6,l)+d*1.4+2.*win(d,0.,.8,1.6,3.4);
    y=mix(y,.35,ej*ej);
    vec2 ax=funnelAxis(y,t), rel=base.xz-ax;
    float r0=max(.001,length(rel)), r=mix(r0,6.2+sin(sd)*1.8+d*.85,l)+7.5*ej*ej;
    vec2 dir=rotateBy(-d*(1.35+.7*l))*(rel/r0);
    return vec3(ax.x+r*dir.x,y,ax.y+r*dir.y);
  }
  void main() {
    vec3 p = position;
    float flight = 0.;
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
        flight=1.;
        float tier = clamp((-motion.y-1.)*(1./6.),0.,1.);
        float id = fract(mw*37.13), band = floor(fract(mw*13.7)*3.);
        float rate = mix(.148,.102,tier)*(.88+.24*id);
        float life = fract(t*rate+mw);
        float inflow = 1.-smoothstep(0.,.22,life), eject = smoothstep(.58,.94,life);
        float climb = smoothstep(.10,.60,life), drop = clamp((life-.58)*(1./.36),0.,1.);
        float peakY = mix(14.,46.,tier*(.55+.45*tier))*(.86+.28*fract(mw*19.3));
        float y = .35+(peakY-.35)*climb*(1.-drop*drop)+.7*sin(life*12.566+mw*19.)*climb*(1.-drop);
        vec3 squall = windAt(motion.xz+vec2(-1.,-2.)*motion.y,t);
        float suction = 1.4*(1.-tier*.6)*(1.-eject)*sin(band*2.0944-t*2.4+life*6.);
        float radius = coreRadius(y)+mix(1.2,3.8,tier)+1.8*id+8.5*inflow+mix(9.5,12.5,1.-tier*.25)*eject*eject+squall.z*1.1+suction;
        float turns = mix(2.9,2.1,tier)*(.9+.2*id);
        float fastCore = .62*life+.38*smoothstep(.12,.64,life);
        float angle = band*2.094395+(id-.5)*.95-fastCore*turns*6.283185;
        vec2 ax = funnelAxis(y,t);
        vec3 center = vec3(ax.x+radius*cos(angle),y,ax.y+radius*sin(angle));
        center.xz += squall.xy*(squall.z*1.1*(1.-.5*eject));
        float spin = t*(4.4+5.8*id)+mw*41.;
        local *= smoothstep(0.,.05,life)*(1.-smoothstep(.94,1.,life));
        local.xy = rotateBy(spin)*local.xy;
        local.yz = rotateBy(spin*(.72+.54*fract(mw*23.1)))*local.yz;
        local.xz = rotateBy(-angle+.35*sin(spin*.6))*local.xz;
        p = center+local;
      } else if (mw<47.) {
        float age=max(0.,t-mw),radius,angle;
        vec3 center, storm=windAt(motion.xz,t);
        float flap = (.034+.233*storm.z)*smoothstep(mw-2.,mw,t)*(.59+.41*sin(13.*t+mw))*(1.-smoothstep(0.,.39,age));
        flight=smoothstep(.8,3.7,age);
        float dx=motion.x-31.,side=sign(dx);
        vec2 hinge=vec2(-side*.285,(abs(dx)>2.28?1.32:.39)*.285-.0185);
        float wv=lv*win(u,2.,3.4,5.,7.)*(.16+.23*fract(mw*6.)+.18*sin(17.*t+mw*9.));
        local.xy = rotateBy(side*(flap+wv*(1.-smoothstep(0.,.4,age))))*(local.xy-hinge)+hinge;
        float sm = sin(mw), sid = fract(mw*17.3);
        if (age < 9.2) {
          float lift = smoothstep(.0,2.4,age), ej = smoothstep(5.4,8.6,age);
          float y = mix(motion.y,13.,lift)+age*(1.8+.5*sm);
          y = max(.35,y*(1.-ej*ej)+.35*ej*ej+.52*sin(age*5.)*(1.-ej));
          radius = 7.5+sm*2.+11.*ej*ej; angle = 1.35-age*2.15;
          vec2 ax = funnelAxis(y,t);
          center = mix(motion.xyz,vec3(ax.x+radius*cos(angle),y,ax.y+radius*sin(angle)),lift);
          center.xz += storm.xy*(1.-lift)*age*(2.+4.*storm.z);
          local *= 1.-smoothstep(8.2,9.2,age);
        } else {
          float sl = fract((age-9.2)*(.105+.035*sid)), ej = smoothstep(.56,.94,sl);
          float cl = smoothstep(.08,.58,sl), dr = clamp((sl-.56)*(1./.38),0.,1.);
          float y = .35+(16.+20.*sid)*cl*(1.-dr*dr);
          radius = 5.6+3.2*sid+7.5*(1.-smoothstep(0.,.20,sl))+10.5*ej*ej;
          angle = mw*9.+sid*6.283185-(.62*sl+.38*smoothstep(.12,.64,sl))*14.5;
          vec2 ax = funnelAxis(y,t);
          center = vec3(ax.x+radius*cos(angle),y,ax.y+radius*sin(angle));
          local *= smoothstep(0.,.06,sl)*(1.-smoothstep(.94,1.,sl));
        }
        local.xy = rotateBy(age*4.7)*local.xy;
        local.yz = rotateBy(age*(6.+sm*3.))*local.yz;
        p = center+local;
      } else if (mw<50.) {
        if(mw<49.){float s=clamp(local.z/3.3,0.,1.),a=lv*1.62*slam(u,3.25,${roofHit},t);local.xy=rotateBy(-.08*a*s)*local.xy;local.zy=rotateBy(a*(.64+.46*s))*local.zy;}
        else{float a=lv*.82*slam(u,3.35,${railHit},t);local.xy=rotateBy(a)*local.xy;local.xz=rotateBy(-.45*a)*local.xz;}
        p=motion.xyz+local;
      } else if (mw < 99.) {
        float id=mw-50.,a=u-${sheetTear}-id*.25,sh=step(id,.5),sz=sh*clamp((local.z+1.75)/3.5,0.,1.);
        if(a<0.){float pr=lv*smoothstep(-1.1,0.,a)*(.42+.1*sin(24.*t+id)*(1.-smoothstep(-.2,0.,a)));local.zy=rotateBy(pr*sz)*local.zy;local.xy=rotateBy(pr*(1.-sh))*local.xy;p=motion.xyz+local;}
        else if(u<10.7){flight=smoothstep(1.2,4.4,a);float b1=step(1.5,id);local.zy=rotateBy(.42*(1.-smoothstep(0.,.6,a))*sz)*local.zy;local.xy=rotateBy(.42*(1.-sh)+(b1>.5&&a>1.2?9.6-4.*a:4.*a))*local.xy;local.yz=rotateBy(a*4.5)*local.yz;p=arc(motion.xyz,vec3(34.5,.75,-5.2),a,1.5*b1,2.1+id*3.,t,u)+local*(1.-smoothstep(10.05,10.7,u));}
        else{p=motion.xyz+local*smoothstep(12.2,12.45,u);p.y-=mix(.12*id,.055,sh)*(1.-smoothstep(12.5,13.7,u));}
      } else {
        vec4 b=baleAt(t);float id=mw-100.,dt=u-${fenceHit};
        if(u<=${fenceHit}||u>=10.9){local.xy=rotateBy(b.z)*local.xy;p=vec3(b.x,.88+.06*abs(sin(b.z*2.))*win(u,3.45,3.6,5.,${fenceHit}),b.y)+local*(u<6.?1.:smoothstep(10.9,11.4,u));}
        else{flight=smoothstep(1.2,4.4,dt);local.xy=rotateBy(10.4+dt*(3.+id))*local.xy;local.yz=rotateBy(dt*(2.5-id))*local.yz;p=arc(vec3(31.8,.88,-5.),vec3(26.2+id,.92,-7.8+id*.6),dt,id<1.5?1.2+.4*id:0.,1.5+id*2.,t,u)+local*(1.-smoothstep(10.05,10.7,u));}
      }
    }
    covered = flight>0. ? flight*behindFunnel(p,eye,bank,t) : 0.;
    if (motion.w>0.) p+=bank*p.y*mix(smoothstep(7.,14.,p.y),1.,flight);
    finishDetail = finish<.5&&surface.w>.5 ? vec4(position-motion.xyz,1.) : surface;
    point = p; rest = position; materialId = finish; albedo = tint;
    p.y=p.y*rise+${farmBench}*(1.-flight);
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
  varying float covered;
  flat varying float materialId;
  uniform float seconds;
  float hash(vec2 p) { vec3 v = fract(p.xyx*.1031); v += dot(v,v.yzx+33.33); return fract((v.x+v.y)*v.z); }
  float weather(vec2 p) {
    vec2 cell = floor(p), f = fract(p); f *= f*(3.-2.*f);
    return mix(mix(hash(cell),hash(cell+vec2(1,0)),f.x),mix(hash(cell+vec2(0,1)),hash(cell+1.),f.x),f.y);
  }
  void main() {
    if (covered>.5) discard;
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
    float flash = mod(seconds+2.1,17.9);
    M float bolt = exp(-14.*abs(flash-6.))+.4*exp(-11.*abs(flash-6.29));
    c+=vec3(.32,.53,.91)*bolt*(.19+.81*a)*smoothstep(.04,3.2,py);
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
  const sheets = [0x9aa6a8,0x7b898c,0x8e4b35,0x5c6b73];
  const boards = [0xb38752,0x8a5b39,0x67412d,0xb3361d,0xd9c7a3];
  const chaff = [0xd59f3e,0xb68a38,0x7c5432,0x563d28];
  const clods = [0x3c291d,0x4e3625,0x5f422c,0x2f2018];
  for (let i=0; i<113; i++) {
    const tier = (i+random())/113;
    const phase = .01+((i*.6180339887+random()*.08)%1);
    const scale = tier>.78 ? .80+.2*random() : 1;
    const kind = i%10;
    let w, h, d, paint, finish = plank;
    if (kind===0 || kind===5) {
      w = (.62+random()*.70)*scale; h = .045; d = (.40+random()*.44)*scale;
      paint = sheets[i%sheets.length]; finish = metal;
    } else if (kind===4 || kind===9) {
      w = (.38+random()*.32)*scale; h = (.20+random()*.12)*scale; d = (.30+random()*.24)*scale;
      paint = clods[i%clods.length]; finish = soil;
    } else if (kind===3 || kind===8) {
      w = (.46+random()*.44)*scale; h = (.14+random()*.10)*scale; d = (.28+random()*.22)*scale;
      paint = chaff[i%chaff.length];
    } else {
      w = (.72+random()*.80)*scale; h = (.075+random()*.04)*scale; d = (.18+random()*.14)*scale;
      paint = boards[i%boards.length];
    }
    farm.box(24,-1-tier*6,-32,w,h,d,paint,0,phase,finish);
  }
  return farm.geometry();
}

export function prairieDamage(add,random,seconds,bank={value:new THREE.Vector3()},eye={value:new THREE.Vector3(0,55,140)}) {
  const geometry = scenery('farm',() => damageGeometry(random));
  return add('Wind damage',geometry,new THREE.ShaderMaterial({
    vertexShader, fragmentShader, side: THREE.DoubleSide, uniforms: { seconds, bank, eye, rise: {value:1} },
  }),0);
}
