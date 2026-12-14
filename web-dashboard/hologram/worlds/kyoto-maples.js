import { shopRows } from './kyoto-site.js';
import { scenery } from './scenery.js';
import * as THREE from 'three';

const {cos,sin,abs,min,max,PI}=Math,tau=2*PI,coverage=[];
const V=THREE.Vector3,M=THREE.Matrix4;
const autumnDyes=[
  [.156,.026,.04], [.37,.052,.035], [.52,.107,.04],
  [.56,.224,.061], [.61,.363,.094], [.25,.221,.072],
].map(rgb=>new THREE.Color(...rgb));

function mapleColor(hue,light) {
  const t=THREE.MathUtils.clamp(hue,0,1)*(autumnDyes.length-1);
  const i=min(Math.floor(t),autumnDyes.length-2);
  return autumnDyes[i].clone().lerp(autumnDyes[i+1],t-i).multiplyScalar(light);
}

function spray(single=false) {
  const key=Number(single);
  if(coverage[key]) return coverage[key];
  const size=256,data=new Uint8Array(size*size*4);
  let seed=93671;
  const random=()=>(seed=seed*16807%2147483647)/2147483647;
  function stamp(x,y,a,l,w,shade,thin,hue){
    const c=cos(a),s=sin(a),r=Math.ceil(l+w)+1;
    for(let j=max(4,Math.floor(y)-r);j<=min(251,y+r);j++) for(let i=max(4,Math.floor(x)-r);i<=min(251,x+r);i++){
      const u=((i-x)*c+(j-y)*s)/l;
      if(u<0||u>1) continue;
      const v=((j-y)*c-(i-x)*s)/w,b=thin?sin(u**.78*PI):1-.4*u;
      const e=(b*(thin?1+(single?.13:.09)*sin(u*(single?42:28))*sin(u*PI):1)-abs(v))*w;
      if(e<=0) continue;
      const k=(i+size*j)*4;
      const rv=min(255,shade*(thin?(abs(v)<.08?1.22:v<0?1.03:.82)*(.82+.24*u):.9+.22*u));
      const gv=thin?min(255,thin*(.4+.58*u+.19*abs(v)/max(.05,b))):0;
      const bv=min(255,hue);
      if(single){ data[k]=rv; data[k+1]=gv; data[k+2]=bv; data[k+3]=255; continue; }
      const a2=min(255,e*330),o=data[k+3]/255,na=a2/255,q=o*(1-na),wt=na+q;
      data[k]=min(255,(rv*na+data[k]*q)/wt+.5);
      data[k+1]=min(255,(gv*na+data[k+1]*q)/wt+.5);
      data[k+2]=min(255,(bv*na+data[k+2]*q)/wt+.5);
      data[k+3]=max(data[k+3],a2);
    }
  }
  function palm(x,y,a,l,shade,hue){
    for(let j=-3;j<=3;j++){
      const len=l*(1-.17*abs(j))*(.93+.07*random());
      stamp(x,y,a+.46*j,len,len*.23,shade,shade,hue+10*abs(j));
    }
    if(single) stamp(x,y,a+PI,l*.72,3.1,62,0,22);
  }
  if(single){
    palm(128,112,PI*.5,114,234,132);
  }else{
    stamp(127,26,PI*.5+.02,164,1.5,50,0,20);
    for(let pass=0;pass<4;pass++){
      seed=93671+pass*7919;
      for(let i=0;i<9;i++){
        const side=i===8?0:i%2?1:-1,tier=i>>1;
        const bx=128+side*4,by=26+tier*44+(i%2)*6;
        const ang=PI*.5+side*(1.16-tier*.16)+(random()-.5)*.12;
        const reach=(i===8?56:102-tier*7)*(.92+.14*random());
        const ex=bx+cos(ang)*reach,ey=by+sin(ang)*reach;
        if(!pass){ stamp(bx,by,ang,reach*.68,1.25-tier*.15,48,0,20); continue; }
        const n=pass===1?6:pass===2?7:6;
        for(let k=0;k<n;k++){
          const t=.04+(k+.36*random())/n*.96;
          const ox=bx+(ex-bx)*t+(random()-.5)*18,oy=by+(ey-by)*t+(random()-.5)*16;
          const l=(pass===1?24+random()*9:pass===2?23+random()*9:20+random()*8)*(1-.06*tier-.04*t);
          palm(ox,oy,ang+(k-n*.45)*.38+(random()-.5)*.4,l,pass===1?78+random()*46:pass===2?136+random()*58:194+random()*61,pass===1?148+random()*94:pass===2?84+random()*142:42+random()*165);
        }
      }
    }
    const cp=new Uint8Array(data.length);
    for(let st=0;st<2;st++){
      cp.set(data);
      for(let y=1;y<255;y++) for(let x=1;x<255;x++){
        const k=(x+size*y)*4;
        if(cp[k+3]) continue;
        let r=0,g=0,b=0,n=0;
        for(const d of [-4,4,-1024,1024]){
          const nk=k+d;
          if(cp[nk+3]>24||cp[nk]||cp[nk+1]||cp[nk+2]){ r+=cp[nk]; g+=cp[nk+1]; b+=cp[nk+2]; n++; }
        }
        if(n){ data[k]=r/n; data[k+1]=g/n; data[k+2]=b/n; }
      }
    }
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

function frond(){
  const g=new THREE.BufferGeometry();
  const pos=[
    -.5,-.48,-.08,.5,-.48,-.08,.48,.5,-.15,-.48,.5,-.15,0,.02,.2,
    -.45,-.46,-.23,.45,-.47,.13,.43,.5,.22,-.42,.48,-.13,
  ];
  g.setAttribute('position',new THREE.Float32BufferAttribute(pos,3));
  g.setAttribute('uv',new THREE.Float32BufferAttribute([0,0,1,0,1,1,0,1,.5,.52,0,0,1,0,1,1,0,1],2));
  g.setIndex([0,1,4,1,2,4,2,3,4,3,0,4,5,6,8,6,7,8]);
  g.computeVertexNormals();
  const nm=g.attributes.normal,v=new V(),n=new V();
  for(let i=0;i<nm.count;i++){
    v.set(pos[i*3],pos[i*3+1],pos[i*3+2]+.36).normalize();
    n.fromBufferAttribute(nm,i).lerp(v,.56).normalize();
    nm.setXYZ(i,n.x,n.y,n.z);
  }
  return g;
}

function grow(face,random,fans) {
  const bark=[.074,.035,.024];
  function branch(a,b,w,r){
    const dir=b.clone().sub(a);
    if(dir.lengthSq()<1e-5) return b;
    dir.normalize();
    const z=abs(dir.z)>.9,axis=new V(0,+z,+!z).cross(dir).normalize(),other=dir.clone().cross(axis);
    const n=w>.38 ? 7 : w>.15 ? 4 : 3;
    const ring=(p,d)=>Array.from({length:n},(_,i)=>p.clone().addScaledVector(axis,d*cos(i*tau/n)).addScaledVector(other,d*sin(i*tau/n)).toArray());
    const start=ring(a,w),end=ring(b,r);
    for(let i=0;i<n;i++){
      const j=(i+1)%n;
      face(0,bark,r<.02?[start[i],b.toArray(),start[j]]:[start[i],end[i],end[j],start[j]]);
    }
    return b;
  }
  const grove=[
    [-38.6,-32.3,36.5,.09,15,-.18], [37.4,-34.1,39,.38,15,.22],
    [-25.4,-53.8,31.8,.70,11,.16],  [22.2,-68.2,32.2,.16,12,-.22],
    [-17.3,-96.5,24.8,.21,9,-.14],  [15.4,-109.5,20.6,.72,9,.16],
  ];
  for(const [x,z,h,tint,count,lean] of grove){
    const s=Math.sign(x),spread=h/37,depthScale=z>-42?.52:.88,row=shopRows[+(s>0)];
    function fit(p,pad,arc=pad){
      p.z=min(p.z,-14.3-pad*1.15);
      let eave=48;
      for(let i=0;i<7;i++) if(abs(p.z-(7-i*24+s*2))<14.4+pad) eave=min(eave,row[i]-4.83);
      const lane=min(eave-pad-1.2,p.z<-88?(s>0?7.8:7.4):p.z<-48?(s>0?10.6:8.2):11);
      if(s*p.x<lane+pad*.45) p.x=s*(lane+pad*.45);
      if(s*p.x>eave-pad){
        if(p.y>30.8) p.y=max(p.y,33.4+.24*(s*p.x-eave)+pad*.72);
        else p.x=s*(eave-pad);
      }
      if(z>-42) p.z=min(p.z,-Math.sqrt(max(0,(46.2+arc)**2-p.x*p.x)));
      return p;
    }
    function sprayPad(o,a,th,rk,hu,ly,sc=1){
      const yaw=th+(ly%2?1:-1)*(.36+.6*ly)+(random()-.5)*.4,dp=-.24+.3*rk+(random()-.5)*.26;
      const sp=(2.35+random()*1.25)*(h<28?.86:h<34?.95:1)*sc;
      const m=new M().makeRotationFromEuler(new THREE.Euler(dp-PI*.5,-PI*.5-yaw,(random()-.5)*.38,'YXZ'));
      const p=o.clone().lerp(a,ly*.5).add(new V(cos(yaw)*sp*.22-sin(yaw)*(random()-.5)*.8,(random()-.5)*.6+.16*ly,sin(yaw)*sp*.22+cos(yaw)*(random()-.5)*.8));
      m.scale(new V(sp,sp*.96,sp*.88)).setPosition(fit(p,sp*.74,sp*.74));
      const vr=random(),ot=.42+.58*(1-ly);
      fans.push([m,mapleColor(hu+.09*cos(yaw)+.18*(vr-.5)-.08*(1-ot),(.7+.34*vr)*(.78+.26*rk)*(.86+.18*ot))]);
    }
    const pt=(u,v,w,pad=.5,arc=pad)=>fit(new V(x-s*u*spread,h*v,z+w*depthScale),pad,arc);
    const foot=branch(new V(x,0,z),pt(.6,.13,.7,.45,.6),1.16,.76);
    const fork=branch(branch(foot,pt(2.35,.26,-.8,.45,1.4),.78,.55),pt(1.95,.36,.5,.55,2.2),.56,.4);
    const arms=[];
    for(let i=0;i<4;i++){
      const wDir=[-5.4,4.2,-2.6,1.6][i],uMul=[.78,1.18,1.12,.52][i],v0=[.41,.47,.54,.61][i],vs=[.055,.095,.11,.13][i];
      const a=branch(fork,pt(3.8*uMul,v0,wDir+lean*2.2,.65,2.5),.33,.21);
      const b=branch(a,pt(7.2*uMul+lean*1.6,v0+vs,wDir*1.3+lean*2.8,.85,2.6),.22,.125);
      arms.push([a,b,branch(b,pt(10.2*uMul+lean*2.2,v0+vs*1.75,wDir*1.4+lean*2.6,1.25,2.6),.13,.048)]);
      const sh=branch(fork.clone().lerp(a,.42),fit(fork.clone().lerp(a,.72).add(new V(-s*1.5*spread,.55,wDir*.32*depthScale)),1.95,2.5),.1,.025);
      const sa=Math.atan2(sh.z-fork.z,sh.x-fork.x),shu=tint+random()*.3-.06;
      for(let k=0;k<4;k++) sprayPad(sh,a,sa,i*.22,shu,k/3,.98);
    }
    for(let i=0;i<count;i++){
      const rank=(i+random()*.4)/count,[a,b,c]=arms[i%4];
      const start=rank<.5 ? a.clone().lerp(b,rank*2) : b.clone().lerp(c,2*rank-1);
      const sweep=-1.15+2.35*((i%5)/4)+(random()-.5)*.5,r=(3.6+random()*3.6)*(1-.28*rank);
      const tip=fit(start.clone().add(new V(-s*(.34+.58*cos(sweep))*r*spread,.45+rank*1.4+random()*1.4,sin(sweep)*r*depthScale)),1.95,2.65);
      const elbow=branch(start,fit(start.clone().lerp(tip,.5).add(new V(-s*.4,.72,(random()-.5)*.8)),1.5,2.6),.15,.08);
      branch(elbow,tip,.082,.028);
      const hue=tint+random()*.34-rank*.12,ba=Math.atan2(tip.z-elbow.z,tip.x-elbow.x);
      for(let k=0;k<2;k++) sprayPad(elbow,start,ba+(k?1.15:-1.15),rank*.8,hue,.6+.25*k,.95);
      for(let j=0;j<3;j++){
        const theta=ba+(j-1)*.82+(random()-.5)*.34,reach=1.35+random()*1.8,anchor=j?tip:elbow.clone().lerp(tip,.65);
        const twig=fit(anchor.clone().add(new V(cos(theta)*reach*spread,random()*1.05-.38,sin(theta)*reach*depthScale)),2.25,2.7);
        branch(anchor,twig,.042,.012);
        for(let k=0;k<5;k++) sprayPad(twig,anchor,theta,rank,hue,k/4,1.04);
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
        leafNormal=normalize(mat3(instanceMatrix)*normal);
        p=(instanceMatrix*vec4(position,1.)).xyz;
        float tip=smoothstep(.06,1.,uv.y),sway=smoothstep(9.,36.,p.y)*(.12+.88*tip);
        float gust=sin(.86*clock+.06*p.x+.08*p.z),swell=sin(1.48*clock+.11*p.x-.07*p.z),fl=sin(2.45*clock+.34*p.x+.27*p.z);
        p.xz+=vec2(.88,.38)*(.21*gust+.08*swell+.04*fl*tip)*sway+vec2(-.38,.88)*(.045*fl*tip*sway);
        p.y+=(.06*sin(1.9*clock+.31*p.x+.23*p.z)-.055*tip*pow(.5+.5*sin(3.1*clock+p.x*1.4+p.z*1.1),6.))*sway;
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
        if(mask.a<mix(.44,.2,clamp(log2(max(length(fwidth(coord)*256.),1.))*.25,0.,1.))) discard;
        float openSky=exposure(p);
        vec3 n=normalize(leafNormal),eye=normalize(viewer-p),vn=dot(n,eye)<0.?-n:n,sun=vec3(-.42,.81,.4);
        vec3 gr=fleck(p.xz*.38+p.y*.27).rgb;
        float ambient=gr.r,top=smoothstep(-.35,.85,n.y);
        vec3 leaf=mask.rgb;
        float blade=smoothstep(.04,.22,leaf.g),ao=mix(.64,1.06,smoothstep(.06,.84,coord.y))*(.74+.26*top);
        vec3 trans=mix(vec3(.62,.16,.05),mix(vec3(.78,.47,.1),vec3(.34,.45,.13),smoothstep(.6,.94,leaf.b)),smoothstep(.24,.76,leaf.b));
        vec3 pigment=mix(vec3(.072,.032,.022),ink*mix(vec3(1.),.56+trans*1.12,.42)*(.34+.76*leaf.r)*ao,blade);
        float backlit=pow(clamp(dot(-eye,sun),0.,1.),2.)+max(0.,-dot(n,eye)*dot(n,sun));
        float wax=pow(max(0.,dot(vn,normalize(sun+eye))),24.)*(.5+.5*leaf.r);
        float rim=pow(1.-clamp(dot(vn,eye),0.,1.),3.);
        float bead=pow(fleck(p.xz*.92+vec2(0.,clock*.55)+p.y*.4).g,4.)*top*openSky;
        vec3 cool=vec3(.64,.82,1.16)*(.14+.22*ambient)*(.62+.38*top);
        vec3 ray=vec3(.88,.91,1.)*(.22+.54*(.22+.78*max(0.,dot(n,sun))));
        vec3 c=pigment*(cool+openSky*(ray+trans*leaf.g*(.24+.74*backlit+.3*(1.-top))));
        if(vista.z>0.) {
          float distant=smoothstep(23.,75.,-p.z);
          c+=pigment*(vec3(.32,.2,.05)*(.42+leaf.g)+vec3(.78,.31,.056)*clamp(.78-abs(dot(n,eye)),0.,1.)*openSky*distant*leaf.g)*blade;
          c*=1.-.14*distant*(1.-ambient);
        }
        float lamp=(exp(-.125*abs(p.y-15.5))*smoothstep(7.,24.,abs(p.x))*(.68+.32*cos(p.z*.26+gr.b*2.))+.72*exp(-.00095*dot(p.xz,p.xz)-.055*abs(p.y-20.)))*(1.+.035*sin(clock*2.1+p.z*.19));
        c+=pigment*vec3(.88,.53,.17)*(.2+.66*leaf.g)*mix(.48,1.08,smoothstep(.45,-.55,n.y))*lamp*blade;
        c+=vec3(.095,.14,.22)*openSky*(wax+rim*(.24+.32*top)+.5*bead)+vec3(.007,.013,.026)*(.46+ambient);
        gl_FragColor=vec4(veil(c,p),1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=instances('kyoto-canopy',frond(),material,fans.length,tree=>{
    fans.forEach(([m,c],i)=>{
      tree.setMatrixAt(i,m);
      tree.setColorAt(i,c);
      env.light.spray(m,leaves.image);
    });
  });
  add('Autumn maples',mesh,true);
}

function drift({random,instances,add,depth,uniforms,finish,atmosphere,perspective,tint,lights}){
  const leaf=new THREE.BufferGeometry();
  leaf.setAttribute('position',new THREE.Float32BufferAttribute([-1,.19,-1,0,0,-1,1,.13,-1,-1,.22,1,0,.09,1,1,.2,1],3));
  leaf.setAttribute('uv',new THREE.Float32BufferAttribute([0,0,.5,0,1,0,0,1,.5,1,1,1],2));
  leaf.setIndex([0,1,3,3,1,4,1,2,4,4,2,5]);
  const leaves=leafTexture(true);
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,leaves:{value:leaves},lights:{value:lights},glow:{value:new THREE.Color(tint==='cool'?0x47daff:0xffa04d)}},side:THREE.DoubleSide,
    vertexShader:perspective+`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord,state;
      uniform float clock;
      uniform vec4 lights[5];
      mat2 rot(float a){float c=cos(a),s=sin(a);return mat2(c,s,-s,c);}
      void main(){
        coord=uv;
        vec3 o=instanceMatrix[3].xyz,q=position,d;
        float air=0.,wet=0.,fade=1.;leafNormal=vec3(0.,1.,0.);
        if(o.y>1.){
          vec3 h=fract(o*.17);float a=fract(o.x+o.z),b=fract(o.y+o.x),u=fract(h.y+clock/(16.+10.*h.z)),t=min(u/.74,1.),rc,w=6.283;
          air=1.-smoothstep(.67,.74,u);fade=1.-smoothstep(.92,1.,u);float sway=air*smoothstep(0.,.14,t);
          if(h.x<.44){
            float dp=step(.6,a),lt=step(.6,b),rt=1.-lt;rc=5.+rt*(15.-6.*dp);
            o=vec3((rt-lt)*(14.-6.*dp)*(1.+.4*h.z),14.+3.5*rt*(1.-dp)+h.z,-44.+7.*lt-24.*dp+10.*fract(a*7.));
          }else{
            float lo=step(.36,a);rc=18.+48.*lo;o=vec3(mix(34.+12.*b,24.+20.*a,lo),12.+7.*h.z,16.+19.*lo+(28.-7.*lo)*b);
          }
          rc*=1.+.45*h.z;o=vec3(o.x-rc*t,mix(o.y,.045,t*(.4+1.8*t-1.2*t*t)),o.z-(4.+.15*rc)*t);
          float gust=sin(.86*clock+.06*o.x+.08*o.z),ph=t*(9.+7.*a)+h.x*w+clock*(.55+.35*h.z),sp=sin(ph),cp=cos(ph);
          o.z+=(.8*sp+.45*gust)*sway;o.y=max(.045,o.y+.7*sp*cp*sway*(1.-t));
          float lim=13.+29.*smoothstep(-60.,24.,o.z);o.x=clamp(o.x+(1.6*cp+1.1*gust)*sway,-lim,lim);
          float f=.28+.72*air,g=.2*gust;q.x*=.9+.2*a;q.y*=f;vec3 n=vec3(-.35*q.x*f,1.,0.);
          mat2 mz=rot((.9*sp+g)*sway),mx=rot(floor(max(0.,5.*a-2.))*w*smoothstep(0.,.95,t)+(.4*cp+g)*sway),my=rot(h.x*w+t*(9.*a-4.5)+.6*sway*cp);
          q.xy=mz*q.xy;n.xy=mz*n.xy;q.yz=mx*q.yz;n.yz=mx*n.yz;q.xz=my*q.xz;n.xz=my*n.xz;
          d=q*((.86+.44*h.z)*smoothstep(0.,.06,u)*fade);leafNormal=n;
        }else{
          q.y*=.22;d=mat3(instanceMatrix)*q*1.7;
          if(abs(abs(o.x)-38.1)<.39&&o.z>.39&&o.z<19.){
            float tr=fract((o.z-.39+clock*(1.17+.66*sin(4.2*o.x)))/18.61);wet=1.;
            o.z=.39+tr*18.61;o.x+=.14*sin(o.z*1.42+clock);o.y+=.019*sin(4.2*clock+o.z);
            d.xz=rot(1.36*sin(.89*o.z))*d.xz;d*=1.1*smoothstep(0.,.05,tr)*(1.-smoothstep(.96,1.,tr));
          }
        }
        p=o+d;ink=instanceColor*(.45+.55*fade);state=vec2(air,wet);
        vec2 eave=vec2(abs(p.x)-mix(22.,47.5,smoothstep(-68.,10.,p.z)),p.y-12.);
        float lantern=.83*exp(-.0058*dot(eave,eave))*(1.-smoothstep(15.,32.,p.z));
        beam=vec4(vec3(-sign(p.x)*eave.x,-eave.y,0.)*(lantern+.001),lantern);
        for(int i=0;i<5;i++){
          vec4 l=lights[i];
          vec3 toLight=vec3(l.x,l.w,l.y)-p;
          float falloff=1./(1.+.0024*dot(toLight,toLight));
          beam+=vec4(toLight,1.)*(l.z*falloff*falloff);
        }
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p,ink,leafNormal;
      varying vec4 beam;
      varying vec2 coord,state;
      uniform sampler2D leaves;
      uniform vec3 glow;
      ${atmosphere}
      void main(){
        vec4 mask=texture2D(leaves,coord);
        float openSky=exposure(p);
        vec3 n=normalize(leafNormal),eye=normalize(viewer-p),vn=dot(n,eye)<0.?-n:n,sun=vec3(-.42,.81,.4);
        vec3 leaf=mask.rgb/max(mask.a,.31);
        float blade=smoothstep(.04,.22,leaf.g),air=state.x,wet=max(state.y,smoothstep(.5,.65,fleck(p.xz*.09).r));
        vec3 wd=normalize(beam.xyz+vec3(0.,.01,0.)),cool=vec3(.64,.82,1.16);
        float lamp=.12+1.82*beam.w/(1.+beam.w);
        vec3 pigment=mix(vec3(.075,.034,.024),ink*(.46+.74*leaf.r),blade)*mix(.66-.14*wet,1.,air);
        vec2 h=max(vec2(0.),vec2(dot(vn,normalize(sun+eye)),dot(vn,normalize(wd+eye))));h*=h;h*=h;h*=h;
        float rim=1.-abs(dot(vn,eye)),gl=.08+.14*wet+.06*air;
        vec3 c=pigment*(cool*(.22+.09*vn.y)+openSky*vec3(.88,.91,1.)*(.22+.52*max(0.,dot(vn,sun))))+(pigment+pigment.r*.18)*glow*lamp*(.3+.55*max(0.,dot(vn,wd))+air*(.3*max(0.,-vn.y)+(.25+.6*max(0.,-dot(n,eye)*dot(n,wd)))*leaf.g));
        c+=cool*openSky*(gl*h.x+air*rim*rim*.12)+glow*lamp*gl*h.y;
        vec3 filtered=veil(c,p);
        if(mask.a<.2) discard;
        gl_FragColor=vec4(filtered,1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=instances('kyoto-drift',leaf,material,486,scatter=>{
    for(let i=0;i<scatter.count;i++){
      const falling=i<76,afloat=i>=scatter.count-18;
      const x=afloat ? (i%2 ? -1 : 1)*(37.89+.42*random()) : (random()-.5)*79;
      const z=falling ? -19-random()*51 : afloat ? .4+random()*18.5 : 5+random()*51+5*sin(x*.43);
      const m=new M().makeRotationY(random()*tau);
      const r=.15+random()**2*.34;
      m.scale(new V(r,r,r)).setPosition(x,falling ? 80+random()*44 : .037,z);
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
