import { scenery } from './scenery.js';
import * as THREE from 'three';

const tau=2*Math.PI;
const coverage=[];
const autumnDyes=[
  [.156,.026,.04], [.37,.052,.035], [.52,.107,.04],
  [.56,.224,.061], [.61,.363,.094], [.25,.221,.072],
].map(rgb=>new THREE.Color(...rgb));

function mapleColor(hue,light) {
  const t=THREE.MathUtils.clamp(hue,0,1)*(autumnDyes.length-1);
  const i=Math.min(Math.floor(t),autumnDyes.length-2);
  return autumnDyes[i].clone().lerp(autumnDyes[i+1],t-i).multiplyScalar(light);
}

function spray(single=false) {
  const key=Number(single);
  if(coverage[key]) return coverage[key];
  const size=256;
  const data=new Uint8Array(size*size*4);
  let seed=93671;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  function stamp(x,y,angle,length,width,shade){
    const c=Math.cos(angle),s=Math.sin(angle);
    const reach=Math.ceil(length+width);
    for(let i=Math.max(0,Math.floor(x)-reach);i<=Math.min(255,x+reach);i++){
      for(let j=Math.max(0,Math.floor(y)-reach);j<=Math.min(255,y+reach);j++){
        const u=((i-x)*c+(j-y)*s)/length;
        const v=((j-y)*c-(i-x)*s)/width;
        if(u<0||u>1) continue;
        const margin=1-Math.abs(u*2-1);
        if(Math.abs(v)>margin*(1+.095*Math.sin(u*49))) continue;
        const index=(i+size*j)*4;
        data[index]=Math.min(255,shade*(Math.abs(v)<.054 ? 1.25 : v<0 ? 1 : .78));
        data[index+1]=shade*(.42+.56*u);
        data[index+2]=shade*.84;
        data[index+3]=255;
      }
    }
  }
  for(let i=0;i<(single ? 1 : 52);i++){
    const a=i*2.4;
    const r=single ? 0 : Math.sqrt(random())*96;
    const x=128+Math.cos(a)*r,y=128+Math.sin(a)*r;
    const theta=single ? Math.PI*.5 : random()*tau;
    const length=single ? 125 : 13+random()*16;
    const shade=single ? 235 : 131+random()*124;
    for(let j=-3;j<=3;j++){
      const l=length*(1-.146*Math.abs(j))*(.93+.07*random());
      stamp(x,y,theta+.52*j,l,l*.265,shade);
    }
    stamp(x,y,theta+Math.PI,length*.78,single ? 3.5 : 1.23,95);
  }
  coverage[key]=data;
  return data;
}

function leafTexture(single){
  const map=new THREE.DataTexture(scenery(single?'petal':'branch',()=>spray(single)),256,256);
  map.magFilter=THREE.LinearFilter;
  map.minFilter=THREE.LinearMipmapLinearFilter;
  map.generateMipmaps=true;
  map.needsUpdate=true;
  return map;
}

function grow(face,random,fans) {
  const bark=[.081,.038,.025];
  function branch(a,b,w,r){
    const dir=b.clone().sub(a).normalize();
    const axis=new THREE.Vector3(0,0,1).cross(dir).normalize();
    const other=dir.clone().cross(axis);
    const n=w>.39 ? 7 : w>.16 ? 4 : 3;
    const ring=(p,d)=>Array.from({length:n},(_,i)=>p.clone().addScaledVector(axis,d*Math.cos(i*tau/n)).addScaledVector(other,d*Math.sin(i*tau/n)).toArray());
    const start=ring(a,w),end=ring(b,r);
    for(let i=0;i<n;i++){
      const j=(i+1)%n;
      face(0,bark,[start[i],end[i],end[j],start[j]]);
    }
    return b;
  }
  const grove=[
    [-33,-28,36,.09,20,-.23], [33,-32,39,.37,20,.31],
    [-26,-55,31,.71,14,.24], [21,-69,34,.16,16,-.35],
    [-16,-97,25,.2,11,-.18], [16,-121,27,.73,12,.25],
  ];
  for(const [x,z,h,tint,count,lean] of grove){
    const s=Math.sign(x);
    const spread=h/37;
    const depthScale=z>-42 ? .48 : .93;
    const origin=new THREE.Vector3(x,0,z);
    const point=(u,v,w)=>new THREE.Vector3(x-s*u*spread,h*v,z+w*depthScale);
    const foot=branch(origin,point(.84,.13,1.3),1.14,.77);
    const fork=branch(foot,point(2.39,.37,-.29),.79,.58);
    const arms=[];
    for(let i=0;i<3;i++){
      const bend=i-1;
      const a=branch(fork,point(3.3+bend*4.6,.54-i*.026,bend*3.96+1.7),.44,.31);
      const b=branch(a,point(3.7+bend*5.4+lean*4,.69,bend*5.74),.32,.19);
      const c=branch(b,point(6+bend*6.4+lean*9,.89-.12*Math.abs(bend),bend*4.7-2.4),.19,.077);
      arms.push([a,b,c]);
    }
    for(let i=0;i<count;i++){
      const rank=(i+random()*.43)/count;
      const arm=i%3;
      const [a,b,c]=arms[arm];
      const start=rank<.5 ? a.clone().lerp(b,rank*2) : b.clone().lerp(c,2*rank-1);
      const angle=i*2.4+random()*.83;
      const r=(5+random()*5.41)*(1-.57*rank);
      const tip=start.clone().add(new THREE.Vector3(-s*r*Math.cos(angle)*spread,1.36+rank*2.1+random()*3.66,r*Math.sin(angle)*depthScale));
      const elbow=branch(start,start.clone().lerp(tip,.53).add(new THREE.Vector3(random()-.5,1.54,-.76)),.21,.124);
      branch(elbow,tip,.13,.059);
      const hue=tint+random()*.37-rank*.16;
      for(let j=0;j<6;j++){
        const theta=angle+j*2.4+random()*.7;
        const reach=1.89+random()*3.54;
        const twig=tip.clone().add(new THREE.Vector3(Math.cos(theta)*reach*spread,random()*3.03-1.49,Math.sin(theta)*reach*depthScale));
        branch(tip,twig,.075,.018);
        for(let k=0;k<7;k++){
          const f=k*2.4+theta;
          const span=(1.97+random()*1.77)*(h<30 ? .87 : 1);
          const p=twig.clone().lerp(tip,k*.129);
          p.x+=Math.cos(f)*1.35;
          p.z+=Math.sin(f)*1.54*depthScale;
          p.y+=random()*2.03-1.05;
          const m=new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(random()*1.87-.97,random()*tau,f,'YXZ'));
          m.scale(new THREE.Vector3(span,span*.8,1)).setPosition(p);
          const variation=random();
          const light=(.73+.35*variation)*(.8+.25*rank);
          fans.push([m,mapleColor(hue+.075*Math.cos(theta)+.14*(variation-.5),light)]);
        }
      }
    }
  }
}

function trees(batch,env) {
  const {random,add,depth,uniforms,finish,atmosphere,instances}=env;
  const fans=[];
  batch('Japanese maple boughs',face=>grow(face,random,fans));
  const leaves=leafTexture(false);
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,leaves:{value:leaves}},side:THREE.DoubleSide,
    vertexShader:env.perspective+`
      varying vec3 p,ink,leafNormal;
      varying vec2 coord;
      uniform float clock;
      void main(){
        coord=uv;
        ink=instanceColor;
        leafNormal=instanceMatrix[2].xyz;
        p=(instanceMatrix*vec4(position,1.)).xyz;
        p.x+=.28*sin(.92*clock+.16*p.z)+.11*cos(1.7*clock+.38*p.x);
        p.y+=.14*sin(clock*2.2+.54*p.x+.31*p.z);
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p,ink,leafNormal;
      varying vec2 coord;
      uniform sampler2D leaves;
      ${atmosphere}
      void main(){
        vec4 mask=texture2D(leaves,coord);
        float openSky=exposure(p);
        float ambient=fleck(p.xz*.36+p.y*.29).r;
        if(mask.a<.295||dot(p.xz,normalize(viewer.xz))>32.) discard;
        vec3 sun=vec3(-.42,.81,.4);
        float facing=abs(dot(leafNormal,sun));
        vec3 leaf=mask.rgb/max(mask.a,.31);
        vec3 pigment=ink*(.36+.76*leaf.r);
        vec3 eye=normalize(viewer-p);
        float backlit=max(0.,-dot(leafNormal,eye)*dot(leafNormal,sun));
        float wax=pow(abs(dot(leafNormal,normalize(sun+eye))),19.);
        vec3 cool=vec3(.68,.84,1.14)*(.16+.21*ambient);
        vec3 ray=vec3(.89,.92,1.)*(.24+.54*facing);
        vec3 transmitted=vec3(.45,.28,.08)*leaf.g*(.22+backlit);
        vec3 c=pigment*(cool+openSky*(ray+transmitted));
        if(vista.z>0.) c+=pigment*vec3(.42,.29,.06)*(.46+leaf.g);
        c+=pigment*vec3(.82,.53,.18)*(.19+.58*leaf.g)*exp(-.135*abs(p.y-16.));
        c+=vec3(.082,.113,.17)*openSky*wax;
        c+=vec3(.008,.014,.029)*(.49+ambient);
        gl_FragColor=vec4(veil(c,p),1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=instances('kyoto-canopy',new THREE.PlaneGeometry(),material,fans.length,tree=>{
    fans.forEach(([m,c],i)=>{
      tree.setMatrixAt(i,m);
      tree.setColorAt(i,c);
      env.light.spray(m,leaves.image);
    });
  });
  add('Autumn maples',mesh,true);
}

function drift({random,instances,add,depth,uniforms,finish,perspective}){
  const leaf=new THREE.BufferGeometry();
  leaf.setAttribute('position',new THREE.Float32BufferAttribute([-1,.19,-1,0,0,-1,1,.13,-1,-1,.22,1,0,.09,1,1,.2,1],3));
  leaf.setAttribute('uv',new THREE.Float32BufferAttribute([0,0,.5,0,1,0,0,1,.5,1,1,1],2));
  leaf.setIndex([0,1,3,3,1,4,1,2,4,4,2,5]);
  const leaves=leafTexture(true);
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,leaves:{value:leaves}},side:THREE.DoubleSide,
    vertexShader:perspective+`
      uniform float clock;
      varying vec3 ink;
      varying vec2 coord;
      void main(){
        coord=uv;
        vec3 origin=instanceMatrix[3].xyz;
        vec3 d=mat3(instanceMatrix)*position;
        ink=instanceColor*(.74+.27*position.x);
        if(origin.y>1.){
          float t=clock+origin.x;
          float h=mod(origin.y-clock*(1.76+.56*cos(origin.x)),44.);
          float f=smoothstep(0.,5.,h);
          float a=f*(1.62*sin(t*2.36)+.49*sin(t));
          d.yz=mat2(cos(a),sin(a),-sin(a),cos(a))*d.yz;
          origin.x+=3.48*sin(t*.76)+1.6*sin(t*1.57);
          origin.z+=2.64*cos(t);
          origin.y=h+.054+.74*f*sin(2.2*t);
        }else if(abs(abs(origin.x)-38.1)<.39 && origin.z>.39 && origin.z<19.){
          float travel=fract((origin.z-.39+clock*(1.17+.66*sin(4.2*origin.x)))/18.61);
          origin.z=.39+travel*18.61;
          origin.x+=.14*sin(origin.z*1.42+clock);
          origin.y+=.019*sin(4.2*clock+origin.z);
          float twist=1.36*sin(.89*origin.z);
          d.xz=mat2(cos(twist),sin(twist),-sin(twist),cos(twist))*d.xz;
          d*=smoothstep(0.,.05,travel)*(1.-smoothstep(.96,1.,travel));
        }
        gl_Position=projectionMatrix*modelViewMatrix*street(origin+d);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 ink;
      varying vec2 coord;
      uniform sampler2D leaves;
      void main(){
        vec4 mask=texture2D(leaves,coord);
        if(mask.a<.21) discard;
        gl_FragColor=vec4(ink*mask.rgb/max(mask.a,.26),1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=instances('kyoto-drift',leaf,material,486,scatter=>{
    for(let i=0;i<scatter.count;i++){
      const falling=i<76;
      const afloat=i>=scatter.count-18;
      const x=afloat ? (i%2 ? -1 : 1)*(37.89+.42*random()) : (random()-.5)*79;
      const z=falling ? -19-random()*51 : afloat ? .4+random()*18.5 : 5+random()*51+5*Math.sin(x*.43);
      const m=new THREE.Matrix4().makeRotationY(random()*tau);
      const r=.15+random()**2*.34;
      m.scale(new THREE.Vector3(r,r,r)).setPosition(x,falling ? 80+random()*44 : .037,z);
      scatter.setMatrixAt(i,m);
      scatter.setColorAt(i,mapleColor(random()**1.46,.56+.39*random()));
    }
  });
  mesh.frustumCulled=false;
  add('Fallen and drifting momiji',mesh);
}

export function autumn(batch,env) {
  trees(batch,env);
  drift(env);
}
