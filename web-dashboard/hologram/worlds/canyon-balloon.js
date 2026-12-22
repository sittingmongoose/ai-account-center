import { prepareLayout } from './scene-view.js';
import { burnerHeat, burnerPhase } from './balloon-clock.js';
import * as THREE from 'three';
import { scenery } from './scenery.js';
import { flightPath, visitor } from './frame-flight.js';

function aerostat() {
  const positions = [], panels = [], indices = [];
  function lathe(part,count,profile,x=0,z=0,tag=0) {
    let last;
    for (const [y,r,span=1] of profile) {
      const start = positions.length/3;
      const stride = part<2 && tag>=0 ? count+1 : count;
      const lobe = part ? 0 : Math.min(1,Math.max(0,(r-.35)/3.2));
      for (let i=0;i<stride;i++) {
        const a = i%count*2*Math.PI/count+Math.PI/4;
        const radius = r*(1-lobe*(i%4 ? i%4===2 ? 0 : .014 : .068));
        positions.push(x*span+radius*Math.cos(a),y,z*span+radius*Math.sin(a));
        panels.push(part,tag<0 ? tag : part<2 ? tag+i/count : tag);
        if (last!==undefined && i<count) {
          const j = (i+1)%stride;
          indices.push(last+i,start+i,last+j,last+j,start+i,start+j);
        }
      }
      last = start;
    }
  }
  lathe(0,40,[[-5.86,1.06],[-5.32,1.19],[-3.22,3.09],[-1.40,4.37],[.31,5.01],
    [2.08,4.96],[3.69,4.31],[4.92,3.06],[5.64,1.60],[5.90,.02]]);
  lathe(1,4,[[-9.58,.04],[-9.58,1.04],[-8.48,1.14],[-8.25,1.24],[-8.31,.97]]);
  lathe(1,4,[[-8.31,.97],[-9.48,.90]],0,0,2);
  for (const s of [-1,1]) lathe(1,4,[[-9.44,.21],[-8.39,.21],[-8.28,.04]],.34,s*.34,-1);
  for (const x of [-.78,.78]) for (const z of [-.78,.78]) {
    lathe(2,3,[[-8.36,.064],[-5.68,.054,.93]],x,z);
    lathe(2,3,[[-7.52,.052,.97],[-3.15,.046,2.60]],x,z);
  }
  lathe(3,4,[[-7.44,.14],[-6.96,.38],[-6.32,.27],[-5.28,.026]]);
  lathe(4,4,[[-8.48,.38],[-8.04,.20],[-7.94,.24],[-7.69,.22],[-7.61,.04]],-.35,.17);
  lathe(5,4,[[-7.56,1.11],[-7.47,1.11],[-7.47,.97]],0,0,1);
  lathe(5,4,[[-7.55,.26],[-7.40,.21]],0,0,-1);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('panel',new THREE.Float32BufferAttribute(panels,2));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  const normals = Int8Array.from(geometry.attributes.normal.array,v=>Math.round(v*127));
  geometry.setAttribute('normal',new THREE.BufferAttribute(normals,3,true));
  return geometry;
}

const vertexShader = `
  attribute vec2 panel;
  uniform float time,variant,burn;
  varying vec3 p,n,eye;
  varying vec2 fabric;
  varying float fire,radius;
  void main() {
    p = position;
    n = normal;
    fabric = panel;
    radius = panel.x==0. ? length(p.xz) : position.y;
    if (panel.x==0.) fabric.y *= radius;
    fire = smoothstep(.38,.94,cos(burn))*(.94+.06*sin(time*19.+sin(time*7.)));
    if (panel.x==3.) {
      float h = (p.y+7.44)*(.07+.93*fire);
      p.y = h-7.44;
      p.xz = p.xz*(.26+.74*fire)+vec2(.09,.06)*h*sin(time*13.-h*3.+vec2(0.,1.5));
    }
    float pendulum = .89*time+variant*3.;
    if (panel.x>.5) {
      vec2 swing = vec2(.133,.078)*sin(vec2(pendulum,.73*pendulum+1.4));
      float drop = max(0.,-5.86-p.y);
      p.y += (dot(swing,p.xz)+.5*drop*dot(swing,swing))*smoothstep(.0,1.5,drop);
      p.xz += drop*swing;
      n.y += dot(swing,n.xz);
      n.xz -= normal.y*swing;
    }
    vec4 v = modelViewMatrix*vec4(p,1.);
    eye = -v.xyz*mat3(modelViewMatrix);
    gl_Position = projectionMatrix*v;
  }
`;

const fragmentShader = `
  uniform float variant;
  uniform vec3 sunlight;
  varying vec3 p,n,eye;
  varying vec2 fabric;
  varying float fire,radius;
  float R(float d,float w,float q) { return clamp((w+.5*q-abs(d))/q,0.,min(1.,2.*w/q)); }
  float S(float a,float b,float x) { return smoothstep(a,b,x); }
  void main() {
  vec3 V=normalize(eye),L=sunlight,H=normalize(V+L),color;
  vec3 sunC=vec3(2.38,1.44,.68),fireC=vec3(3.1,1.02,.14),specC=vec3(1.,.78,.48);
  vec3 skyLo=vec3(.06,.04,.08),skyHi=vec3(.23,.323,.545),sandB=vec3(.36,.15,.07);
  float dy=max(.01,fwidth(p.y)),sl=dot(-V,L),backV=max(0.,sl);
  backV*=backV;
  bool flm=fabric.x>2.5&&fabric.x<3.5;
  if (fabric.x<.5) {
    float r=length(p.xz),dr=max(.01,fwidth(r));
    vec2 rad=p.xz/max(.001,r);
    vec3 N0=normalize(vec3(rad*length(n.xz)*S(0.,.45,r),n.y).xzy),T=vec3(-rad.y,0.,rad.x),M=cross(T,N0);
    float inn=gl_FrontFacing ? 0. : 1.,gore=fabric.y*10./max(.01,radius),aa=max(.001,fwidth(gore));
    float u=fract(gore),s=2.*u-1.,sd=.5-abs(u-.5),res=1.-S(.13,.58,aa);
    float crs=atan(p.y-.65,max(.01,r))*3.2,dc=max(.002,fwidth(crs)),hRes=1.-S(.14,.52,dc);
    float cap=step(3.5,p.y),vent=cap*S(1.63,1.53,r),vRing=cap*R(r-1.58,.08,dr);
    float hub=S(.3,.2,r),skt=S(-5.,-5.2,p.y),body=(1.-vent)*(1.-skt);
    float val=1.-s*s,tape=R(sd,.02,aa)*(1.-hub),hSeam=R(.5-abs(fract(crs)-.5),.015,dc)*body*hRes;
    float wf=1.-S(.02,.07,max(dc,aa*1.6));
    vec2 wq=vec2(100.53*gore,62.83*crs),wc=cos(wq),ws=sin(wq)*(.04*wf),wk=cos(wq*.25);
    wk*=wk; wk*=wk; wk*=wk;
    float weave=(.025*wc.x*wc.y-.02*(wk.x+wk.y))*wf;
    vec3 gold=mix(vec3(.9,.5,.15),vec3(.84,.72,.56),variant),pipe=mix(gold,specC,.25);
    vec3 ink=mix(vec3(.095,.02,.06),vec3(.024,.065,.14),variant);
    vec3 dye=mix(vec3(.78,.06,.028),vec3(.036,.44,.52),variant);
    float arc=abs(fract(.5*gore+.13*variant*p.y)-.5),belt=abs(p.y-.42+variant*1.12);
    float edge=mix(belt-1.38-arc*(6.2-3.1*arc),1.2-arc*4.55,variant),w=dy+aa*2.3;
    vec3 silk=mix(mix(dye,ink,S(2.,5.3,belt)),gold,S(-.55*w,.55*w,edge));
    float eSeam=R(edge,.1,w);
    silk=mix(mix(silk,ink,eSeam),pipe,R(edge+.37,.07,w));
    silk=mix(silk,mix(gold,ink,variant),R(belt,mix(.35,.22,variant),dy));
    silk=mix(silk,ink,R(abs(belt-.38),.085,dy)*(1.-variant));
    silk=mix(silk,ink+gold*.35,vent);
    silk=mix(silk,pipe,R(abs(belt-mix(.5,.28,variant)),.05,dy)+R(p.y+5.14,.05,dy)+vRing);
    silk=mix(mix(silk,specC*.25,hub),ink*.5+sandB*.18,skt);
    float tT=.58*s*S(0.,max(.05,aa*1.5),sd)*S(1.,2.3,r)*(1.-.85*vent)*res+ws.x;
    float tM=-.085*sin(6.283*crs)*body*hRes+ws.y+3.*vRing*(1.58-r);
    vec3 N=normalize(N0+T*tT+M*tM)*(gl_FrontFacing ? 1. : -1.);
    float mnl=dot(N0,L),ndl=dot(N,L),nh=max(0.,dot(N,H)),litM=S(-.2,.16,mnl);
    float ao=(.8+.2*val)*(1.-.25*tape-.08*hSeam-.14*vRing-.06*eSeam);
    float tm=clamp(1.-.75*tape-.4*hSeam-.6*vRing-.6*skt-.32*eSeam,.12,1.)*(.85+.15*val);
    float key=max(0.,ndl)*litM*mix(.48+.52*val,.8+.2*val,S(.05,.6,mnl))*(1.-.22*tape)*(1.-inn);
    vec3 amb=mix(mix(skyLo,skyHi,max(0.,N.y))+sandB*max(0.,-N.y)*(.55+.45*litM),skyLo*.5,inn)*ao;
    float sT=.2*S(-.6,.1,ndl)*(1.-S(0.,.5,ndl))+S(.4,-.7,mnl)*(.25+.75*backV)*(gl_FrontFacing ? .22 : .34);
    vec3 sTrans=silk*(.4+.6*silk)*mix(fireC,sunC,.2)*sT*tm*(.6+.4*val);
    float rv=1.-max(0.,dot(N,V)),r0=1.-abs(dot(N0,V)),sh=nh*nh;
    sh*=sh; sh*=sh; r0*=r0;
    float sat=sh*(.25+.75*rv*rv*rv)*.32+sh*sh*(.16+.45*hub);
    vec3 rim=mix(skyHi*.6,mix(fireC,sunC,.55)*(.35+.4*backV),S(-.16,.68,mnl))*r0*r0*(1.-inn);
    float py=max(0.,p.y+5.1),p2=py*py,heat=(exp(-.2*p2)+.35*exp(-.04*p2))*fire;
    vec3 fGlow=fireC*heat*mix(tm*(.2+silk)+.25*skt,vec3(1.2),inn)*(1.35-.35*litM);
    color=silk*(1.+weave)*(amb+sunC*key)+sTrans+mix(silk,specC,.5)*sat*key*(1.-.75*skt*(1.-hub))+rim+fGlow;
  } else {
    vec3 N=normalize(n),fN=normalize(cross(dFdx(p),dFdy(p))+1e-6*N);
    if (dot(fN,N)<0.) fN=-fN;
    float y0=radius,pt=fabric.x,wf=1.-S(.07,.22,dy),ao=1.,sp=.5,fK=.5,kS=1.;
    vec3 dark=sandB*.38,cane=sandB*1.45,steel=vec3(.3),mat=steel;
    if (pt<1.5) {
      if (fabric.y<-.5) { N=mix(N,fN,.25); mat=y0>-8.36?dark:steel*1.3; ao=.75; kS=.75; fK=.4; }
      else {
        bool inn=fabric.y>1.5||y0<-9.5&&V.y>.05,bol=!inn&&y0>-8.46;
        N=mix(N,fN,bol?.25:.75)+vec3(0.,bol?0.:.18*cos(34.*y0)*wf,0.);
        mat=bol?dark*2.:abs(fract(fabric.y*4.)-.5)>.41||y0<-9.4||abs(y0+8.95)<.05?dark:cane*(.85+.15*sin(34.*y0)*cos(100.53*fabric.y)*wf);
        ao=inn?.16+.36*S(-9.5,-8.2,y0):.58+.42*S(-8.45,-8.65,y0);
        kS=inn?.35:1.; sp=bol?.38:.08; fK=inn?.95:bol?.42:.16;
      }
    } else if (pt<2.5) {
      bool up=y0<-7.5;
      mat=up?dark:steel*.65; sp=up?.12:.45; fK=.45*exp(-.55*(y0+7.1)*(y0+7.1));
    } else if (pt<4.5) {
      N=mix(N,fN,.4); mat=y0>-7.95?(y0>-7.75?dark:specC*.35):mix(skyHi,dark*2.5,variant); sp=.08; fK=.38;
    } else { N=mix(N,fN,.5); if (fabric.y<0.) { mat=mix(steel,cane,.4); fK=1.2; } }
    N=normalize(N);
    float key=max(0.,dot(N,L))*kS,nh=max(0.,dot(N,H));
    nh*=nh; nh*=nh; nh*=nh; nh*=nh;
    vec3 lit=mix(skyLo,skyHi,.5+.5*N.y)+sandB*.8*max(0.,-N.y)+sunC*key;
    color=mat*lit*ao+specC*nh*key*sp+fireC*fire*fK*(.3+.7*max(0.,N.y))*S(-9.5,-8.2,y0);
    if (flm) {
      float fh=S(-7.44,-5.5,p.y);
      color=mix(mix(vec3(.2,.58,1.7),sunC*1.8,S(0.,.28,fh)),fireC,S(.4,1.,fh))*(.55+.45*abs(dot(N,V)))*(.7+fire);
    }
  }
  vec3 air=mix(skyHi*1.1+skyLo,sunC*.35,S(-.2,.85,sl));
  gl_FragColor=vec4(mix(color,air,(.015+.068*variant)*(flm?.25:1.)),1.);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
  }
`;

export const balloonShade = `
  uniform vec4 aerostats[2];
  float penumbra(vec3 p,vec4 balloon) {
    float area = balloon.w*balloon.w;
    if (area<.001) return 0.;
    vec3 delta = balloon.xyz-p;
    float reach = dot(delta,sun);
    if (reach<0.) return 0.;
    vec3 axis = delta-sun*reach;
    float d = dot(axis,axis);
    if (d>144.*area) return 0.;
    float pen = .091*reach*balloon.w;
    float shade = 1.-smoothstep(15.*area-pen,33.*area+pen,d-.19*axis.y*axis.y);
    vec3 rig = vec3(0.,8.9,-.19-2.*max(0.,balloon.w-1.))*balloon.w;
    vec3 basket = axis-rig+sun*dot(sun,rig);
    float shadow = 1.-smoothstep(.24*area,2.4*area+.29*pen,dot(basket,basket));
    return max(.72*shade,.38*shadow);
  }
  float passingShade(vec3 p) {
    return max(penumbra(p,aerostats[0]),penumbra(p,aerostats[1]));
  }
`;

const ridge=flightPath([[.4,.63,.63],[.7,.48,.8],[.95,.36,.98],[.81,.7,1.],[.52,.95,.9],[.25,.86,.69]]);

function rimBalloon(kit,geometry,direction) {
  const sun={value:direction.clone()},burn={value:0};
  function build() {
    const uniforms={time:kit.phase.time,variant:{value:0},burn,sunlight:sun,sun};
    const craft=new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader,fragmentShader,side:THREE.DoubleSide}));
    craft.name='Balloon over the rim';
    return craft;
  }
  visitor(kit,build,{path:ridge,period:66,size:.0216,start:.2,hull:[[0,0,5.1],[0,-4.6,3],[0,-8.2,1.6]],sun:direction,
    lamp:{at:[0,-6.6,0],color:[1,.46,.12],level:seconds=>.25+1.5*burnerHeat(seconds,0)},
    steer(node,{seconds}) {
      burn.value=burnerPhase(seconds,0);
      node.rotation.set(.035*Math.sin(.31*seconds),.07*seconds,.04*Math.sin(.27*seconds+1));
    }});
}

export function balloons(kit,foreshorten) {
  const geometry = scenery('aerostat',aerostat);
  const sun = new THREE.Vector3(-.86,.46,-.55).normalize();
  const inverse = new THREE.Quaternion();
  const crosswind = new THREE.Vector3();
  const {smoothstep,lerp} = THREE.MathUtils;
  rimBalloon(kit,geometry,sun);
  const paths = [[-17,31.5,-95,1],[5,37,-124,.59]];
  const aerostats = paths.map(([x,y,z,size],variant)=>{
    const sunlight = sun.clone();
    const surface = new THREE.ShaderMaterial({
      uniforms:{time:kit.phase.time,variant:{value:variant},burn:{value:0},sunlight:{value:sunlight}},
      vertexShader,fragmentShader,side:THREE.DoubleSide,
    });
    const craft = new THREE.Mesh(geometry,surface);
    craft.name = variant ? 'Far balloon' : 'Sunrise balloon';
    craft.userData.light = craft.userData.roams = true;
    craft.userData.crosses = !variant;
    craft.raycast = ()=>{};
    craft.scale.setScalar(size);
    kit.root.add(craft);
    const center = new THREE.Vector4(x,y,z,size);
    const route = new THREE.Vector3(x,y,z);
    let approach = 0, gust = 0, wander = 0;
    const passage = ()=>{
      const {config,folded} = kit.phase;
      const opening = smoothstep(config?.angle ?? 105,105,132);
      const sweep = folded ? config?.tabletop ? lerp(1,opening,smoothstep(kit.phase.closeup||0,0,1)) : opening : .68;
      return sweep*smoothstep(Math.cos(kit.root.rotation.y),.39,.97);
    };
    const face = sweep=>{
      const {folded,config} = kit.phase;
      const seated=folded && config?.tabletop ? 1-smoothstep(kit.phase.closeup||0,0,1) : 0;
      const pitch = -.018+.021*Math.sin(gust)-(1-seated)*(variant ? .052 : .194)*sweep;
      craft.rotation.set(pitch,.38*Math.sin(wander*2.1),.039*Math.sin(gust-1.3));
      if (seated) {
        const heading=kit.root.rotation.y;
        const lean=smoothstep((config.seat?.y??config.eyeY??314)/(config.seat?.z??config.eyeZ??223),.58,1.55);
        const angle=-seated*(.055+.22*lean)*smoothstep(Math.cos(heading),.1,.48);
        crosswind.set(Math.cos(heading),0,Math.sin(heading));
        craft.quaternion.premultiply(inverse.setFromAxisAngle(crosswind,angle));
      }
      sunlight.copy(sun).applyQuaternion(inverse.copy(craft.quaternion).invert());
    };
    kit.tick(time=>{
      const t = kit.phase.enabled===false ? 0 : time;
      gust = .32*t+variant*2;
      wander = t*(.082-.021*variant)+.101*Math.sin(gust);
      approach = Math.cos(wander);
      const burn = burnerPhase(t,variant);
      surface.uniforms.burn.value = burn;
      route.x = x+(variant ? 4 : 6)*Math.sin(wander);
      route.y = y+1.18*Math.sin(.208*t+variant*2)+.59*Math.sin(.05*t)+.21*Math.sin(burn-.7);
      route.z = z+1.85*Math.sin(wander*1.7);
      craft.position.copy(route);
      center.set(route.x,route.y,route.z,craft.scale.x);
    });
    prepareLayout(kit,eye=>{
      const {folded} = kit.phase;
      const sweep = passage();
      face(sweep);
      const compression = foreshorten.value;
      const current=kit.phase.config?.tabletop ? sweep : 0;
      if (variant) {
        const shift = 13+60*compression;
        center.x = route.x+2.4*current;
        center.y = folded ? lerp(route.y,27.8+.29*(route.y-y),sweep)-2.35*current : route.y;
        center.z = folded ? lerp(route.z+shift,-84.65+.16*(route.z-z),sweep) : route.z;
      } else {
        const lift = 5+7.8*compression-36*compression**4;
        center.x = route.x-9*sweep+1.85*current;
        center.y = route.y+lerp(folded ? lift : 0,4+.9*approach,sweep)+1.65*current;
        center.z = lerp(route.z+(folded ? 51*compression-8 : 0),-42+10*approach,sweep);
        craft.scale.setScalar(size+.79*sweep);
      }
      if (folded) {
        const angle = kit.root.rotation.y;
        const s = Math.sin(angle), c = Math.cos(angle);
        const air = kit.phase.config?.tabletop ? smoothstep(c,.12,.74) : 0;
        const drift = s*air*(variant ? .90+.195*s : .84-.13*s);
        center.y += air*s*s*(variant ? 8 : 53);
        const dx = center.x, dz = center.z;
        const across = Math.cos(drift), along = Math.sin(drift);
        center.x = dx*across-dz*along;
        center.z = dz*across+dx*along;
        const setback = Math.max(0,(kit.root.position.z+6)/kit.root.scale.x-center.x*s+center.z*c);
        const exit = 72*s*smoothstep(1-c,.11,.88)*(1-air)/kit.root.scale.x;
        center.x += s*setback-c*exit;
        center.z -= c*setback+s*exit;
        if (air>0) {
          const {config,scale,closeup}=kit.phase;
          const a=((config.angle??134.06)-90)*Math.PI/180;
          const up=Math.cos(a),back=Math.sin(a);
          const high=config.seat?.y??config.eyeY??314,forward=config.seat?.z??config.eyeZ??223;
          const unit=scale?.value??1, span=Math.max(.001,unit*kit.root.scale.x);
          const fit=air*smoothstep(span,.08,.32)*(1-smoothstep(closeup||0,0,1));
          const depth=variant ? -21+1.4*approach : 13+4*approach;
          const altitude=variant ? 49.2+.52*(route.y-y) : 38.5+.85*(route.y-y)-2.95*approach;
          const pull=depth/Math.max(1,high*back+forward*up);
          const offset=altitude*(1-pull);
          const height=(offset*up+high*pull-unit*kit.root.position.y)/span;
          const distance=(forward*pull-offset*back-unit*kit.root.position.z+(kit.phase.setback||0))/span;
          const advance=fit*(distance+s*center.x-c*center.z);
          center.y+=fit*(height-center.y);
          center.x-=s*advance;
          center.z+=c*advance;
        }
        craft.visible = c>.1 && eye.z*c-eye.x*s>0;
      } else {
        const behind = -(center.x*eye.x+center.z*eye.z)/Math.max(1,Math.hypot(eye.x,eye.z));
        craft.visible = behind>(variant ? 50 : 50-40*sweep);
      }
      craft.position.set(center.x,center.y,center.z);
      center.w = craft.visible ? craft.scale.x : 0;
      if(kit.soundAt){
        const pendulum=.89*kit.phase.time.value+variant*3;
        const x=.133*Math.sin(pendulum),z=.078*Math.sin(.73*pendulum+1.4);
        kit.soundAt(variant,craft,1.58*x,-7.44+.79*(x*x+z*z),1.58*z);
      }
    });
    return center;
  });
  return {value:aerostats};
}
