import * as THREE from 'three';
import { vault } from './vault.js';
import { createProjection } from '../../web-dashboard/hologram/projection.js';

const tau=2*Math.PI;
export const windingTime=4400;
const pivot=34;
const depth=32;

function assembly(centerZ) {
  const positions=[],normals=[],finishes=[],stations=[],indices=[];
  let moving=false;
  function add(part,finish,x=0,y=pivot,z=0,station) {
    part.translate(x,y,z+centerZ);
    const start=positions.length/3;
    const {position,normal}=part.attributes;
    for(let i=0;i<position.count;i++){
      positions.push(position.getX(i),position.getY(i),position.getZ(i));
      normals.push(normal.getX(i),normal.getY(i),normal.getZ(i));
      finishes.push(finish);
      stations.push(station ?? (centerZ ? Number(moving) : position.getZ(i)));
    }
    for(const index of part.index.array) indices.push(index+start);
    part.dispose();
  }
  function geometry() {
    const g=new THREE.BufferGeometry();
    g.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    g.setAttribute('normal',new THREE.Float32BufferAttribute(normals,3));
    g.setAttribute('finish',new THREE.Float32BufferAttribute(finishes,1));
    g.setAttribute('station',new THREE.Float32BufferAttribute(stations,1));
    g.setIndex(indices);
    return g;
  }
  return {add,geometry,move(on) {moving=on;}};
}

function gauge() {
  const {add,geometry}=assembly(depth);
  for (let i=-5;i<=5;i++) {
    const x=i*6;
    const z=22;
    const height=67;
    const a=Math.sign(i)*.104;
    add(new THREE.CylinderGeometry(.45,.45,height,12).rotateZ(-a),2,x+.5*height*Math.sin(a),height*.5*Math.cos(a),z-depth,0);
    add(new THREE.SphereGeometry(1.48,16,8),0,x,0,z-depth,0);
    add(new THREE.SphereGeometry(1.19,16,8),2,x+height*Math.sin(a),height*Math.cos(a),z-depth,0);
  }
  return geometry();
}

function hoops() {
  const x=new THREE.Vector3(1,0,0), y=new THREE.Vector3(0,1,0);
  const planes=[new THREE.Vector3(),new THREE.Vector3(),new THREE.Vector3()];
  const middle=planes[1].set(0,0,1).applyAxisAngle(x,.57).applyAxisAngle(y,-.75).applyAxisAngle(x,.47).clone();
  const inner=planes[2].set(0,0,1).applyAxisAngle(x,-1.24).applyAxisAngle(y,.36).applyAxisAngle(x,.47).clone();
  let pitch,spin,height;
  function point(swing,drive,extend) {
    if (pitch===swing && spin===drive && height===extend) return;
    pitch=swing;
    spin=drive;
    height=extend;
    planes[0].set(0,0,1);
    planes[1].copy(middle).applyAxisAngle(y,drive);
    planes[2].copy(inner).applyAxisAngle(y,drive);
    for(const plane of planes){
      plane.applyAxisAngle(x,swing).applyAxisAngle(y,.08+.68*extend).applyAxisAngle(x,-.365*extend);
    }
  }
  return {planes,point};
}

const shadowCode=`
  uniform vec3 orbits[3];
  uniform vec2 orbit;
  const vec3 keyLight=normalize(vec3(-.51,.87,-.36));
  float castHoop(vec3 q,float along,vec3 normal,float radius,float tube) {
    float cosine=dot(keyLight,normal);
    float sine=sqrt(max(.0001,1.-cosine*cosine));
    float x=dot(q,cross(normal,keyLight))/sine;
    float y=dot(q,normal)/sine;
    vec2 dimensions=vec2(radius,max(.18,radius*abs(cosine)));
    vec2 p=abs(vec2(x,y));
    vec2 direction=vec2(.70710678);
    vec2 axes=vec2(1.,-1.)*(dimensions.x*dimensions.x-dimensions.y*dimensions.y)/dimensions;
    for(int i=0;i<2;i++) {
      vec2 cusp=axes*direction*direction*direction;
      vec2 line=p-cusp;
      float lengthScale=length(dimensions*direction-cusp)/max(.0001,length(line));
      direction=normalize(max(vec2(.0001),min(vec2(1.),(cusp+line*lengthScale)/dimensions)));
    }
    vec2 arc=direction*dimensions;
    float t=radius*direction.y*sine;
    float u=abs(x)-arc.x, v=arc.y*(cosine<0.?-1.:1.);
    vec2 gap=sqrt(u*u+vec2((y+v)*(y+v),(y-v)*(y-v)));
    vec2 travel=vec2(t,-t)-along;
    vec2 blur=.28+.044*max(vec2(0.),travel);
    vec2 mask=smoothstep(vec2(tube)-blur,vec2(tube)+blur,gap);
    vec2 coverage=(1.-mask)*smoothstep(vec2(1.4),vec2(3.3),travel)*min(vec2(1.),tube/blur);
    return max(coverage.x,coverage.y);
  }
  float shadowDistance(vec3 q,vec3 a,vec3 b,float radius) {
    vec3 projected=q-a;
    vec3 axis=b-a;
    vec3 span=axis-dot(axis,keyLight)*keyLight;
    float phase=clamp(dot(projected,span)/max(.001,dot(span,span)),0.,1.);
    vec3 v=projected-axis*phase;
    float travel=-dot(v,keyLight);
    float d=length(v+keyLight*travel);
    float blur=.19+.032*max(0.,travel);
    return (1.-smoothstep(radius-blur,radius+blur,d))*smoothstep(1.,2.8,travel)*min(1.,radius/blur);
  }
  float armShade(vec3 q) {
    vec3 spoke=vec3(orbit.x,0.,-orbit.y);
    vec3 pin=vec3(0.,9.47,0.);
    vec3 low=pin+24.*spoke, high=pin-21.7*spoke;
    vec3 ember=low+vec3(0.,5.65,0.), ice=high+vec3(0.,6.77,0.);
    float contact=shadowDistance(q,low,high,.57);
    contact=max(contact,shadowDistance(q,low,ember,.62));
    contact=max(contact,shadowDistance(q,high,ice,.55));
    contact=max(contact,shadowDistance(q,ember,ember,3.67));
    contact=max(contact,shadowDistance(q,ice,ice,2.21));
    return 1.-.91*contact;
  }
  float wheelShadow(vec3 q) {
    float t=dot(q,keyLight);
    vec3 axis=q-t*keyLight;
    float range=dot(axis,axis);
    if(range>720.||t>23.) return 1.;
    float shade=castHoop(axis,t,orbits[0],21.,1.42);
    shade=max(shade,castHoop(axis,t,orbits[1],16.4,1.28));
    shade=max(shade,castHoop(axis,t,orbits[2],12.7,.81));
    return 1.-.83*shade;
  }
`;

function instrumentBody() {
  const {add,geometry,move}=assembly(depth);
  function disk(bottom,top,y,h,finish,x=0) {
    add(new THREE.CylinderGeometry(top,bottom,h,80),finish,x,y+h*.5);
  }
  function ring(radius,tube,finish,tilt=0,turn=0,roll=0) {
    add(new THREE.TorusGeometry(radius,tube,12,104).rotateX(tilt).rotateY(turn).rotateZ(roll),finish);
  }
  function button(x,y,z,r,finish) {
    add(new THREE.SphereGeometry(r,18,10),finish,x,y,z);
  }
  function stud(z,finish,size) {
    const part=new THREE.CylinderGeometry(size,size*1.18,.7,36).rotateX(Math.PI*.5);
    add(part,finish,0,pivot,z);
  }
  add(new THREE.CylinderGeometry(29.4,29.4,75,96,1,true).scale(-1,1,1),4,0,-37.5);
  disk(29.6,29.6,-75.5,.8,4);
  disk(14.3,14.3,-70,70.3,1);
  for(const level of [0, -4.7, -11.3, -21, -33, -48, -65]) {
    disk(16.4,16.4,level-1.15,1.18,0);
    disk(16.46,16.46,level-1.01,.28,2);
  }
  disk(21,21,0,.68,1);
  disk(21,20.1,.68,.48,0);
  disk(20.1,20.1,1.16,1.38,1);
  disk(20.25,20.25,1.72,.16,2);
  disk(20.25,19.6,2.54,.53,0);
  disk(19.6,17.3,3.07,.49,1);
  disk(17.3,12,3.56,.41,0);
  disk(12,10,3.97,1.5,1);
  disk(10,9,5.47,.5,0);
  disk(9,8.5,5.97,.33,2);
  disk(8.5,4,6.3,1.95,1);
  disk(4.1,4.1,8.25,2.1,0);
  for(let i=0;i<120;i++) {
    const a=tau*i/120,h=i%10===0?3.7:i%5===0?2.3:1.18;
    const r=17.05-h*.5;
    add(new THREE.BoxGeometry(i%10===0?.52:.16,.16,h).rotateX(.08).rotateY(a),i%10===0?2:1,
      r*Math.sin(a),3.61+.04*h,r*Math.cos(a));
  }
  button(0,8.6,0,3.44,0);
  move(true);
  add(new THREE.TorusGeometry(24.7,1.94,14,88,Math.PI).rotateZ(Math.PI),0);
  add(new THREE.TorusGeometry(24.7,1.04,14,88,Math.PI).rotateZ(Math.PI),1,0,pivot,1.24);
  for(const side of [-1,1]) {
    add(new THREE.CylinderGeometry(.81,.81,16.8,24).rotateZ(Math.PI*.5),0,side*19.1);
    for(const [x,radius,width,finish] of [[14,1.28,1.2,1],[14.72,1.02,.48,0],[17.36,1.34,.3,0],[17.96,1.46,.78,1],[20.91,1.95,2.6,0],[27.35,1.65,.93,0],[28.04,1.1,.62,1]]) {
      add(new THREE.CylinderGeometry(radius,radius,width,32).rotateZ(Math.PI*.5),finish,side*x);
    }
    button(side*24.7,pivot,0,3,1);
    button(side*24.7,pivot,1.2,2.22,0);
    button(side*24.7,pivot,2.76,1.19,3);
  }
  move(3);
  ring(21,1.26,0,-.47);
  ring(22.15,.31,1,-.47);
  ring(19.84,.22,2,-.47);
  ring(18.94,.55,0,-.47);
  move(4);
  ring(16.4,1.2,1,.57,-.75);
  ring(16.4,.87,0,.54,-.79);
  ring(14.65,.37,2,.57,-.75);
  ring(12.7,.78,0,-1.24,.36);
  ring(11.25,.29,2,-1.24,.36);
  move(3);
  for(let i=0;i<60;i++) {
    const a=tau*i/60;
    const r=i%5===0?.78:.25;
    const dy=19.4*Math.sin(a);
    button(19.4*Math.cos(a),pivot+dy*Math.cos(.47),-dy*Math.sin(.47),r,i%5?0:2);
  }
  add(new THREE.CylinderGeometry(.54,.54,42,20).rotateX(-.47),0);
  for(const side of [-1,1]) {
    for(const [position,radius,height,finish] of [[10,.96,1.7,0],[11.1,1.52,.85,1],[11.69,1.42,.28,0],[17.86,1.64,.62,1],[19.12,1.16,2.15,0]]) {
      add(new THREE.CylinderGeometry(radius,radius,height,24).rotateX(-.47),finish,
        0,pivot+side*position*Math.cos(.47),-side*position*Math.sin(.47));
    }
  }
  move(false);
  for(let i=0;i<6;i++) {
    const a=i*tau/6+.52;
    const x=Math.sin(a)*18.43, z=Math.cos(a)*18.43;
    add(new THREE.CylinderGeometry(.56,.64,.34,20),1,x,3.53,z);
    add(new THREE.BoxGeometry(.84,.12,.12).rotateY(a+.45),0,x,3.69,z);
  }
  for(const [lo,hi,start,height,paint] of [[2.45,1.55,0,8.6,0],[1.55,3.1,8.6,3.3,1],[2.6,2.6,2,.39,2],[2.04,2.04,5.9,.63,1],[3.12,3.12,10.6,.55,0]]){
    add(new THREE.CylinderGeometry(hi,lo,height,32),paint,0,8.6+start+height*.5,0,2);
  }
  move(6);
  function shaft(x,y,z,r0,r1,h,finish,tilt=0) {
    add(new THREE.CylinderGeometry(r1,r0,h,28).rotateZ(tilt),finish,x,y,z);
  }
  shaft(0,9.45,0,4.32,4.32,1.05,1);
  shaft(0,10.03,0,4.61,4.38,.24,0);
  shaft(0,8.99,0,4.62,4.44,.32,0);
  for(const side of [-1,1]) {
    const radius=side>0 ? 24 : 21.7;
    const height=side>0 ? 15.12 : 16.24;
    const size=side>0 ? 3.67 : 2.21;
    const arm=side*(radius-3);
    shaft(side*3+arm*.5,9.47,0,.59,.35,radius-3,0,-side*tau*.25);
    shaft(14*side,9.47,0,.65,.65,4,1,-side*tau*.25);
    shaft(15.93*side,9.47,0,.72,.72,.32,0,-side*tau*.25);
    const x=radius*side;
    button(x,9.47,0,1.26,1);
    shaft(x,(9.47+height)*.5,0,.68,.26,height-9.47,0);
    shaft(x,10.76,0,.84,.8,.62,0);
    shaft(x,height-size+.13,0,.6,1.78,1,0);
    button(x,height,0,size,side>0 ? 3.17 : 3.39);
    add(new THREE.TorusGeometry(size+.39,.162,8,54).rotateX(1.26).rotateZ(-.41),0,x,height);
  }
  move(5);
  add(new THREE.SphereGeometry(9.55,56,40),3);
  ring(9.45,.5,0,Math.PI*.5);
  ring(9.54,.17,2,Math.PI*.5,0,.16);
  stud(9.28,0,2.7);
  stud(9.94,1,2);
  button(0,pivot,10.08,1.45,2);
  return new THREE.Mesh(geometry(),new THREE.ShaderMaterial({
    vertexShader:`
      uniform vec2 lift;
      uniform vec4 mast;
      uniform vec4 rings;
      uniform vec2 axis,orbit;
      attribute float finish,station;
      varying vec3 globeNormal;
      varying float paint;
      varying vec3 p,n;
      void main(){
        paint=finish;
        globeNormal=normal;
        p=position;
        n=normal;
        if(station>5.5) {
          mat2 turn=mat2(orbit.x,-orbit.y,orbit.y,orbit.x);
          p.xz=turn*(p.xz-vec2(0.,32.))+vec2(0.,32.);
          n.xz=turn*n.xz;
        } else if (station>.5) {
          mat2 swivel=mat2(mast.x,mast.y,-mast.y,mast.x);
          vec2 hinge=vec2(8.6,32.);
          vec2 local=p.yz-hinge;
          if(station>2.5) {
            vec2 center=vec2(25.4,0.);
            local-=center;
            mat2 upright=mat2(.89156829,.45288629,-.45288629,.89156829);
            mat2 pivot=mat2(rings.x,rings.y,-rings.y,rings.x);
            local=upright*local;
            n.yz=upright*n.yz;
            if(station>3.5) {
              vec2 yaw=station>4.5?axis:rings.zw;
              mat2 spin=mat2(yaw.x,-yaw.y,yaw.y,yaw.x);
              vec2 spoke=spin*vec2(p.x,local.y);
              p.x=spoke.x;
              local.y=spoke.y;
              n.xz=spin*n.xz;
            }
            local=pivot*local+center;
            n.yz=pivot*n.yz;
          }
          if(station<1.5||station>2.5) {
            float heading=.08+.68*mast.z;
            mat2 turn=mat2(cos(heading),-sin(heading),sin(heading),cos(heading));
            vec2 axle=turn*vec2(p.x,local.y);
            p.x=axle.x;
            local.y=axle.y;
            n.xz=turn*n.xz;
            local.x+=mast.z*11.5;
          } else local.x*=mast.z;
          p.yz=swivel*local+hinge;
          n.yz=swivel*n.yz;
        }
        if (finish<3.5) p.y+=lift.x;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
      }
    `,
    uniforms:{bodyScale:{value:1},rings:{value:new THREE.Vector4()},axis:{value:new THREE.Vector2()},mast:{value:new THREE.Vector4()},lift:{value:new THREE.Vector2()}},
    fragmentShader:`
      ${shadowCode}
      uniform float bodyScale;
      varying vec3 globeNormal;
      uniform vec2 lift;
      uniform vec4 mast;
      varying float paint;
      varying vec3 p,n;
      void main(){
        if(paint>3.5) {
          vec2 a=p.xz-vec2(0.,32.);
          float y=max(0.,-p.y);
          float floorRing=length(a);
          float edge=max(.024,fwidth(y));
          float ribs=sin(atan(a.y,a.x)*24.);
          float bands=abs(fract((y+2.)/9.)-.5)*9.;
          float lamp=1.-smoothstep(.11,.25+edge,bands);
          float source=exp(-.041*y);
          vec3 lining=vec3(.034,.098,.13)*(.71+.24*ribs);
          float azimuth=atan(a.y,a.x);
          float cogs=smoothstep(.2,.37,cos(azimuth*72.+.05));
          float rail=smoothstep(.87,.94,cos(azimuth*12.));
          lining+=vec3(1.,.51,.112)*(rail*.31+(.18+.34*cogs)*exp(-abs(bands-1.32)*3.));
          lining*=.5+.5*smoothstep(-.6,.4,cos(azimuth+1.7));
          lining+=vec3(.04,.6,.94)*(lamp*.79+.25*exp(-bands));
          if (y>74.5) lining=vec3(.08,.53,.73)*exp(-abs(floorRing-25.)*.58);
          gl_FragColor=vec4(lining*source,1.);
          return;
        }
        vec3 N=normalize(n);
        vec3 V=normalize(cameraPosition/bodyScale-p);
        float fixedBase=1.-smoothstep(2.,9.,p.y-lift.x);
        V=normalize(mix(V,normalize(vec3(.0,.78,.62)),fixedBase));
        vec3 R=reflect(-V,N);
        vec3 L=keyLight;
        float key=max(0.,dot(N,L));
        float edge=pow(1.-clamp(dot(N,V),0.,1.),3.);
        float spec=pow(max(0.,dot(L,R)),68.);
        float panel=smoothstep(.876,.906,dot(R,normalize(vec3(.65,.58,-.7))))*.72;
        panel+=smoothstep(.94,.957,dot(R,normalize(vec3(-.82,.3,.4))));
        float stripe=1.-smoothstep(.04,.12,abs(R.y-.28));
        vec3 env=mix(vec3(.016,.026,.06),vec3(.44,.57,.74),smoothstep(-.15,.94,R.y));
        env+=vec3(.18,.51,.72)*(.38+.62*R.x)*stripe;
        env+=vec3(1.,.93,.78)*(panel*.68+spec*1.6);
        env+=vec3(.87,.23,.045)*pow(max(0.,dot(R,normalize(vec3(.7,.14,.6)))),16.);
        float occlusion=(.48+.52*smoothstep(0.,7.,p.y-lift.x))*(.16+.84*smoothstep(-29.,.5,p.y));
        vec3 tint=vec3(.84,.39,.10);
        vec3 q=p-vec3(0.,8.6+mast.x*mast.w+lift.x,32.+mast.y*mast.w);
        float globe=length(q);
        float panelOcclusion=1.-.44*exp(-.19*max(globe-9.6,0.));
        vec3 shade=q-L*min(0.,dot(q,L));
        float penumbra=smoothstep(8.,13.,length(shade));
        float shadow=mix(penumbra,1.,smoothstep(-6.,0.,dot(q,L)));
        float radial=length(p.xz-vec2(0.,32.));
        if(p.y-lift.x<6.) {
          float falloff=smoothstep(.2,2.7,abs(radial-17.56));
          float groove=smoothstep(.0,.09,abs(fract(radial*.8)-.5));
          panelOcclusion*=.48+.52*falloff;
          panelOcclusion*=.92+.08*groove;
        }
        float shadeKey=wheelShadow(q);
        if (p.y-lift.x<8.8) shadeKey*=armShade(p-vec3(0.,lift.x,32.));
        if(paint<2.5) shadeKey*=shadow;
        occlusion*=(.41+.59*shadeKey)*(paint<2.5 ? panelOcclusion : 1.);
        key*=.21+.79*shadeKey;
        spec*=shadeKey;
        env*=.7+.52*smoothstep(.0,.55,abs(R.y));
        env+=vec3(.45,.57,.79)*pow(max(0.,dot(R,normalize(vec3(-.23,.35,-.78)))),13.);
        env*=1.-.49*fixedBase;
        float softbox=pow(max(0.,dot(R,normalize(vec3(-.72,.61,.32)))),14.);
        float bevel=1.-smoothstep(.015,.082,abs(dot(R,normalize(vec3(.72,-.37,-.66)))-.15));
        env+=vec3(.94,.58,.24)*bevel*(.34+1.8*softbox);
        env+=vec3(.75,.91,1.)*(.88*softbox+.06)*smoothstep(-.4,.4,R.y);
        env+=vec3(.17,.65,.88)*exp(-abs(R.z+.37)*27.)*smoothstep(-.26,.8,R.x);
        env*=.38+.62*shadeKey;
        float fill=max(0.,dot(N,normalize(vec3(.34,.26,.92))));
        vec3 color=tint*(.034+.22*key+.086*fill+env*.72)+vec3(.057,.047,.028)*edge;
        if(paint>.5) color=vec3(.013,.055,.078)*(.19+.8*key)+env*(.21+.45*edge);
        if(paint>1.5) color=vec3(.036,.52,.79)*(.47+.53*key)+env*.22;
        if(paint>2.5) {
          float light=pow(max(0.,dot(N,normalize(vec3(.47,-.62,.63)))),4.);
          color=vec3(.006,.11,.164)*(.24+key+.42*fill)+vec3(.02,.56,.88)*(light+.21*edge);
          vec3 pole=normalize(vec3(-.39,.91,-.13));
          vec3 surface=normalize(globeNormal);
          float latitude=dot(surface,pole);
          float meridian=atan(surface.z+.16*latitude,dot(surface,vec3(.92,.39,0.)));
          float arc=abs(sin(latitude*10.8));
          float longitude=abs(sin(meridian*9.))*sqrt(max(.0001,1.-latitude*latitude));
          float etched=1.-smoothstep(.024,.096,min(arc,longitude));
          float enamel=sin(14.*surface.z+4.*surface.y)+.49*sin(23.*surface.y+8.*surface.x)+.22*sin(51.*surface.x+21.*surface.z);
          color+=vec3(.012,.104,.14)*smoothstep(.29,.68,enamel)*(.23+.77*key);
          color+=vec3(.12,.45,.48)*etched*(.24+.68*fill);
          float focus=pow(max(0.,dot(-N,normalize(vec3(-.43,.76,-.74)))),6.);
          color*=.58+.33*smoothstep(-1.,1.,N.y);
          color+=env*(.11+.39*edge)+vec3(.82)*spec+vec3(.016,.31,.54)*focus;
        }
        if(paint<.5){
          float mask=pow(dot(max(env-vec3(.65),vec3(0.)),vec3(.33)),2.);
          color+=vec3(.49,.66,.69)*min(.84,mask)*.74;
        }
        if(paint>3.08) {
          vec3 sun=normalize(vec3(-.42,.71,.56));
          float lit=smoothstep(-.38,.57,dot(N,sun));
          float corona=pow(1.-clamp(dot(N,V),0.,1.),2.);
          float lat=dot(globeNormal,normalize(vec3(-.37,1.,.4)));
          float swirl=lat+.047*sin(lat*15.+globeNormal.x*4.)+.029*sin(globeNormal.z*11.+lat*6.);
          float crust=.45+.26*sin(11.*swirl)+.17*cos(31.*swirl)+.11*cos(45.*swirl);
          vec3 sand=mix(vec3(.35,.036,.008),vec3(1.,.58,.13),crust);
          vec3 frost=mix(vec3(.012,.17,.25),vec3(.29,.84,.81),crust);
          vec3 pigment=paint>3.28?frost:sand;
          color=pigment*(.14+.88*key+.45*lit+.17*fill)+pigment*.39*pow(1.-lit,2.)*corona;
          color+=vec3(.35,.57,.75)*corona*(.13+.87*lit)+env*.093+vec3(1.,.87,.52)*spec;
        }
        color*=occlusion;
        gl_FragColor=vec4(color/(1.+.36*color),1.);
      }
    `,
  }));
}

function surface() {
  const grid=new THREE.Vector2(),span=new THREE.Vector3(),opening=new THREE.Vector2();
  const panel=new THREE.Mesh(new THREE.PlaneGeometry(2,2),new THREE.ShaderMaterial({
    uniforms:{grid:{value:grid},span:{value:span},opening:{value:opening}},
    vertexShader:`
      uniform vec3 span;
      uniform vec2 aacProjectionOffset;
      varying vec2 mm;
      void main(){
        float d=viewMatrix[3].z;
        vec4 hinge=projectionMatrix*vec4(0.,0.,d,1.);
        gl_Position=vec4(position.xy,hinge.z/hinge.w,1.);
        vec2 at=position.xy-aacProjectionOffset;
        mm=vec2(span.x*at.x,mix(span.y,span.z,at.y*.5+.5));
      }
    `,
    fragmentShader:`
      varying vec2 mm;
      ${shadowCode}
      uniform vec2 grid,opening,lift;
      uniform vec4 rings;
      uniform vec4 mast;
      uniform float bodyScale;
      float band(vec2 uv,vec2 pix) {
        vec2 h=abs(fract(uv+.5)-.5)/pix;
        float d=grid.y>1.5?length(h)*.44:min(h.x,h.y);
        return 1.-smoothstep(.35,.96,d);
      }
      void main(){
        vec2 p=vec2(mm.x,-mm.y)/bodyScale-vec2(0.,32.);
        vec2 pixel=max(fwidth(mm),vec2(.0001));
        vec2 slot=abs(mm-vec2(0.,opening.y))/max(.001,opening.x);
        float lip=max(max(slot.x-45.,slot.y-26.),(slot.x+slot.y-65.)*.7071);
        if(opening.x>0.&&lip< -1.78) discard;
        float radius=length(p);
        if(opening.x<=0.&&radius<lift.y) discard;
        float light=exp(-.0012*dot(mm,mm));
        vec3 base=mix(vec3(.003,.006,.013),vec3(.022,.061,.091),light);
        float line=band(mm/grid.x,pixel/grid.x);
        float major=band(mm/(4.*grid.x),pixel/(4.*grid.x));
        if(grid.y>.5) base+=vec3(.026,.072,.095)*(.36*line+.62*major);
        float guide=1.-smoothstep(.014,.089,abs(mm.y));
        base+=vec3(.076,.39,.56)*(.35*guide);
        if(opening.x<=0.) {
          float height=8.6+mast.x*mast.w+lift.x;
          vec2 fall=vec2(.51,.36)/.87;
          vec2 shade=p-vec2(0.,mast.y*mast.w)-fall*height;
          float shadow=1.-smoothstep(7.2,16.7,length(shade));
          vec3 delta=vec3(p.x,-height,p.y-mast.y*mast.w);
          float relief=mix(1.,(.18+.82*wheelShadow(delta))*(1.-.81*shadow),smoothstep(-2.,20.,height));
          if(radius<42.) relief*=.19+.81*armShade(vec3(p.x,-lift.x,p.y));
          vec2 cap=p-vec2(24.*orbit.x,-24.*orbit.y);
          float bounceGold=exp(-.017*dot(cap,cap))*smoothstep(-12.,-.1,lift.x);
          vec2 pool=(p-vec2(6.,.8))*vec2(.025,.033);
          vec3 bounce=mix(vec3(.061,.13,.175),vec3(.15,.17,.181),smoothstep(-12.,12.,p.x));
          base+=bounce*exp(-dot(pool,pool));
          if(radius<30.5){
            float blade=fract(atan(p.y,p.x)*1.9098593+.033*radius+.015*lift.y);
            float rib=smoothstep(.0,.052,blade)*(1.-smoothstep(.93,1.,blade));
            float seam=exp(-2.3*abs(radius-lift.y-.2))*(1.-smoothstep(.0,.38,21.38-lift.y));
            float tooth=pow(abs(cos(atan(p.y,p.x)*36.)),9.);
            vec3 hatch=vec3(.086,.129,.156)*(.22+rib*(.92-.54*blade));
            hatch+=vec3(.065,.14,.151)*exp(-abs(radius-26.)*.36)*light;
            hatch+=vec3(.02,.19,.29)*seam;
            hatch*=.28+.72*smoothstep(20.9,26.8,radius);
            hatch+=vec3(.57,.31,.11)*exp(-4.*abs(radius-29.95))*(.44+.56*tooth);
            base=mix(base,hatch,1.-smoothstep(27.6,30.,radius));
          }
          if(radius>28.1 && radius<31.42){
            float angle=atan(p.y,p.x);
            float inset=radius-28.2;
            float graduations=1.-smoothstep(.12,.42,abs(sin(60.*angle)));
            float major=1.-smoothstep(.04,.15,abs(sin(6.*angle)));
            float ridge=smoothstep(.03,.3,inset)*(1.-smoothstep(.38,.72,inset));
            ridge+=.62*exp(-22.*abs(inset-2.71));
            float brass=ridge+.87*major+graduations*(1.-smoothstep(1.16,1.54,inset));
            vec3 rim=vec3(.01,.026,.036)+vec3(.48,.21,.059)*brass*(.28+.38*pow(abs(sin(angle+.44)),2.));
            rim+=vec3(.035,.34,.51)*(.61*exp(-6.*abs(inset-.036))+.16*major);
            base=mix(base,rim,1.-smoothstep(2.8,3.19,inset));
          }
          float ring=1.-smoothstep(.046,.17,abs(radius-24.));
          base+=vec3(.076,.39,.56)*(.46*ring);
          base+=vec3(.32,.14,.041)*.09*exp(-abs(radius-21.4)*.66);
          base+=vec3(.104,.031,.004)*bounceGold;
          base*=relief*(.21+.79*smoothstep(20.94,23.6,radius));
        } else {
          float inverseScale=1./max(opening.x,.001);
          float d=lip+1.78;
          float edge=max(.08,max(pixel.x,pixel.y)*inverseScale);
          float trim=1.-smoothstep(2.81-edge,2.81+edge,d);
          float inset=smoothstep(.08,.46,d)*(1.-smoothstep(1.75,2.6,d));
          float ridge=smoothstep(.54,.88,d)*(1.-smoothstep(.92,1.35,d));
          float glint=.52+.21*sin(mm.x*.092+mm.y*.13)+.17*cos(mm.x*.19-mm.y*.04);
          vec3 metal=vec3(.012,.028,.043)*(.35+.65*inset);
          metal+=vec3(.151,.079,.034)*(.29*inset+.55*ridge)*(.42+.53*glint);
          metal+=vec3(.012,.074,.087)*exp(-4.*abs(d-2.28))*(.33+.67*glint);
          float joint=length(slot-vec2(40.84,21.82));
          float rivet=1.-smoothstep(.49,.68+edge,joint);
          metal=mix(metal,vec3(.117,.067,.033)*(.4+.41*glint),rivet);
          base=mix(base,metal,trim);
        }
        gl_FragColor=vec4(base,1.);
      }
    `,
  }));
  panel.material.uniformsNeedUpdate=true;
  panel.frustumCulled=false;
  panel.renderOrder=-1;
  return {grid,span,panel,opening};
}

export function calibrationModel() {
  const projection=createProjection();
  const {panel,grid,span,opening}=surface();
  const chamber=vault(assembly(0));
  const body=instrumentBody();
  const sculpture=body.geometry;
  let marker;
  const wheel=hoops();
  const orbit=new THREE.Vector2();
  panel.material.uniforms.orbit=body.material.uniforms.orbit={value:orbit};
  panel.material.uniforms.orbits=body.material.uniforms.orbits={value:wheel.planes};
  panel.material.uniforms.bodyScale=body.material.uniforms.bodyScale;
  panel.material.uniforms.lift=body.material.uniforms.lift;
  panel.material.uniforms.mast=body.material.uniforms.mast;
  panel.material.uniforms.rings=body.material.uniforms.rings;
  const lift=body.material.uniforms.lift.value;
  const scene=new THREE.Scene();
  scene.add(panel,chamber,body);
  return {
    scene,
    render(output,size,config,eye,rise=1,reference,winding=rise) {
      const smooth=THREE.MathUtils.smootherstep;
      panel.visible=!config.gauge;
      body.geometry=config.gauge ? marker??=gauge() : sculpture;
      const seconds=windingTime*.001*winding;
      const swing=-.47+1.04*(1-smooth(seconds,.87,2.61))-.19*(smooth(seconds,1.96,2.88)-smooth(seconds,2.88,3.9));
      const drive=-1.62*(1-smooth(seconds,1.02,3.28))+.28*(smooth(seconds,2.48,3.17)-smooth(seconds,3.17,4.17));
      const spin=2.22*(1-smooth(seconds,.61,4.4));
      body.material.uniforms.rings.value.set(Math.cos(swing),Math.sin(swing),Math.cos(drive),Math.sin(drive));
      body.material.uniforms.axis.value.set(Math.cos(spin),Math.sin(spin));
      const extend=smooth(rise,.55,.98);
      const rotationAngle=-.41+3.2*(1-smooth(seconds,.91,4.26))-.11*(smooth(seconds,3.5,4.06)-smooth(seconds,4.06,4.4));
      orbit.set(Math.cos(rotationAngle),Math.sin(rotationAngle));
      wheel.point(swing,drive,extend);
      lift.set(-62*(1-smooth(rise,.08,.78)),29.28*smooth(rise,0,.22)-8.34*smooth(rise,.72,.98));
      body.material.uniforms.mast.value.set(Math.cos(-.365*extend),Math.sin(-.365*extend),extend,25.4+11.5*extend);
      const passes=projection.update({...size,config,eye});
      if (passes.length!==2) return null;
      const halfGap=config.stripMm*.5||0;
      const back=config.heightMm*config.hinge;
      grid.set(24*config.widthMm/size.width,config.grid==='dots'?2:config.grid==='off'?0:1);
      const scale=Math.min(1,config.widthMm/95,(back-halfGap)/63,(config.heightMm-back)/64);
      body.scale.setScalar(scale);
      body.material.uniforms.bodyScale.value=scale;
      const rotation=(90-config.angle)*Math.PI/180;
      const vaultScale=Math.min(1,config.widthMm/99,(back-halfGap)/68);
      const elevation=halfGap+32.5*vaultScale;
      chamber.scale.setScalar(vaultScale);
      chamber.rotation.x=rotation;
      const y=reference?.y ?? config.eyeY ?? 260;
      const z=reference?.z ?? config.eyeZ ?? 350;
      const height=Math.cos(rotation)*y+Math.sin(rotation)*z-elevation;
      const reach=Math.cos(rotation)*z-Math.sin(rotation)*y;
      const grade=THREE.MathUtils.clamp(height/Math.max(reach,70),-1.25,1.75);
      chamber.material.uniforms.grade.value=grade;
      chamber.position.set(0,elevation*Math.cos(rotation),elevation*Math.sin(rotation));
      scene.updateMatrixWorld();
      chamber.material.uniforms.viewer.value.copy(passes[0].camera.position).applyMatrix4(chamber.matrixWorld.clone().invert());
      output.begin(size,passes,true);
      for(const [i,pass] of passes.entries()){
        chamber.visible=i===0 && !config.gauge;
        opening.set(i===0?vaultScale:0,elevation);
        span.set(pass.halfWidthMm,i?-pass.farMm:pass.nearMm,i?-pass.nearMm:pass.farMm);
        output.draw(scene,pass);
      }
      output.present(passes,scale,.64,1,undefined,1);
      return output.result(rise<1||winding<1);
    },
    dispose() {
      body.geometry=sculpture;
      marker?.dispose();
      for(const mesh of [panel,chamber,body]){
        mesh.geometry.dispose();
        mesh.material.dispose();
      }
    },
  };
}
