import { scenery, scenerySet } from './scenery.js';
import * as THREE from 'three';

const {cos,sin,abs,min,max,PI,atan2,hypot}=Math,S=256;
let px;
const rng=s=>()=>(s=s*16807%2147483647)/2147483647,cl=(v,a,b)=>min(b,max(a,v));

function spray(){
  if(px)return px;
  const d=px=new Uint8Array(S*S*4);
  function blade(x,y,a,l,w,sh,th,ln){
    const c=cos(a),s=sin(a),r=l+w+2;
    for(let j=max(4,y-r|0);j<=min(251,y+r);j++)for(let i=max(4,x-r|0);i<=min(251,x+r);i++){
      const u=((i-x)*c+(j-y)*s)/l;
      if(u<0||u>1)continue;
      const v=((j-y)*c-(i-x)*s)/w-ln*.5*u*(1-u),eg=abs(v),lb=th?sin(u**.7*PI)*(1.05-.2*u)*(.95+.05*sin(44*u)):1-.5*u,e=(lb-eg)*w;
      if(e<=0)continue;
      const k=4*(j*S+i),na=min(1,e*.85),q=d[k+3]/255*(1-na),wt=na+q,er=eg/max(.1,lb),m=(o,val)=>{d[k+o]=(val*na+d[k+o]*q)/wt+.5;};
      m(0,min(255,sh*(th?(v<0?1.05:.85):1)*(.75+.25*u+(th&&(eg<.06||abs((6.5*u-2*eg)%1)<.055)?.11:0))));
      m(1,th?cl(128+110*(ln+(v<0?-1:1)*(.3+.35*er)),0,255):128);
      m(2,th?min(255,th*(.45+.5*u+.2*er)):0);
      d[k+3]=max(d[k+3],na*255);
    }
  }
  blade(128,4,PI/2,210,3.4,48,0,0);
  for(let p=0;p<4;p++){
    const r=rng(7589+p*4919);
    for(let i=0;i<7;i++){
      const sd=i===6?0:i%2?1:-1,tr=i>>1,y=44+tr*42+(i%2)*8,a=PI/2+sd*(.9-.15*tr+(r()-.5)*.1),rc=(i===6?44:86-tr*10)*(.9+.2*r());
      if(!p){blade(128,y,a,rc*.85,1.6-.15*tr,46,0,0);continue;}
      for(let k=0;k<9;k++){
        const f=k/8,t=(.2+.8*f+(r()-.5)*.1)*rc,sc=(1.3-.15*p)*(1-.08*tr-.1*f),sd2=k<8?(k%2?1:-1):0;
        blade(128+t*cos(a)+(r()-.5)*8,y+t*sin(a)+(r()-.5)*7,a+sd2*(.75-.35*f)+(r()-.5)*.2,(36+r()*10)*sc,(18+r()*5)*sc,30+p*52+r()*36,75+p*48+r()*50,r()*.6-.3);
      }
    }
  }
  for(let s=2;s--;){
    const cp=d.slice();
    for(let k=1028;k<d.length-1028;k+=4)if(!cp[k+3]){
      let r=0,g=0,b=0,n=0;
      for(const o of [-4,4,-1024,1024])if(cp[k+o+3]>24||cp[k+o])r+=cp[k+o],g+=cp[k+o+1],b+=cp[k+o+2],n++;
      if(n)d[k]=r/n,d[k+1]=g/n,d[k+2]=b/n;
    }
  }
  return d;
}

function foliage(trees,lamps){
  const B=[],V=[],W=[],L=[],C=[],K=[],r=rng(1274);
  for(const{x,z,limbs}of trees){
    const hu=r(),tp=r();
    for(const{path,tips,rank}of limbs)for(const[tj,tip]of tips.entries()){
      const o=path[tj%3?1:2],rx=tip[0]-x,rz=tip[2]-z,dy=atan2(tip[2]-o[2]+rz*.5,tip[0]-o[0]+rx*.5),d2=p=>(p.x-tip[0])**2+(p.z-tip[2])**2;
      const lp=lamps.reduce((a,b)=>d2(a)<d2(b)?a:b),jt=r()*6.28,rn=cl(hypot(rx,rz)/1.6,.15,1),hn=cl((tip[1]-2.1)/2.8,0,1);
      for(let i=0;i<5;i++){
        const ot=i/4,yw=dy+(i-2)*.55+(r()-.5)*.35+.2*sin(jt+i*2),pt=cl(-.3+rank*.55+ot*.2+(r()-.5)*.3,-.6,.8);
        const c=cos(yw),s=sin(yw),cp=cos(pt),sp=sin(pt),l=max(.43,min((.75-.3*ot+r()*.2)*(1.05-.2*rank),tip[1]-1.85));
        const aw=max(.43,l*(1-.15*ot)),rl=(r()-.5)*(1.35+.55*ot),cr=cos(rl)*aw,sr=sin(rl)*aw,vl=(.5+.45*r())*(.7+.35*rank+.2*ot),fl=ot*hn*(.15+.15*hu);
        B.push(...tip);V.push(c*cp*l,sp*l,s*cp*l);W.push(-s*cr-c*sp*sr,cp*sr,c*cr-s*sp*sr);L.push(lp.x,lp.y,lp.z);
        C.push((.04+.065*hu+fl*.065)*vl,(.125+.055*hu+fl*.04)*vl,max(.01,.048-.03*hu-fl*.02)*vl);
        K.push(cl(.3+.35*rn+.25*hn+.15*ot,.3,1),cl(.2+.55*hn+.25*rn*(.5+.5*ot),.15,1),(tp+rank*.35+i*.2)%1);
      }
    }
  }
  return[B,V,W,L,C,K].map(a=>Float32Array.from(a));
}

function sprays(arbor,lamps){
  const get=scenerySet('avenue',()=>foliage(arbor(),lamps)),g=new THREE.InstancedBufferGeometry();
  g.setIndex([0,1,4,1,2,4,2,3,4,3,0,4,5,6,7,5,7,8]);
  g.setAttribute('position',new THREE.Float32BufferAttribute([-.5,0,-.1,.5,0,-.1,.5,1,-.1,-.5,1,-.1,0,.5,.25,-.5,0,-.25,.5,0,.25,.5,1,.25,-.5,1,-.25],3));
  for(const[i,k]of['basePoint','span','across','lamp','pigment','crown'].entries())g.setAttribute(k,new THREE.InstancedBufferAttribute(get(i),3));
  g.instanceCount=g.attributes.basePoint.count;
  return g;
}

export function canopy(kit,arbor,lamps){
  const leaves=new THREE.DataTexture(scenery('avenue-leaves',spray),S,S);
  leaves.magFilter=THREE.LinearFilter;leaves.minFilter=THREE.LinearMipmapLinearFilter;leaves.generateMipmaps=leaves.needsUpdate=true;
  const moving={value:1},sync=()=>{moving.value=kit.phase?.enabled===false?0:1;};
  sync();kit.tick?.(sync);kit.prepareView?.(sync);
  const material=new THREE.ShaderMaterial({
    side:THREE.DoubleSide,forceSinglePass:true,
    uniforms:{leaves:{value:leaves},clock:kit.phase.time,moving},
    vertexShader:`
attribute vec3 basePoint,span,across,lamp,pigment,crown;
varying vec3 ax,tn,ln,ink,eye,ci,lp;
varying vec2 coord;
uniform float clock,moving;
void main(){
coord=position.xy+vec2(.5,0.);
vec3 sD=normalize(span),aD=normalize(across),up=normalize(cross(span,across)),p=basePoint+span*position.y+across*position.x+up*position.z*length(span);
float tp=smoothstep(.05,1.,coord.y),sw=tp*(.3+.7*crown.x)*moving*smoothstep(0.,.08,abs(clock));
float w=clock*1.32+p.x*.143+p.z*.16,q=p.x*2.+p.z*2.+crown.z*9.,g=.55*sin(w)+.3*sin(w*2.+crown.z*6.),fl=sin(clock*4.+q),pt=.5+.5*sin(clock*3.5+q*1.5);
pt*=pt;pt*=pt;pt*=pt;
p.xz+=(vec2(.91,.41)*(.06*g+.02*fl)+vec2(-.41,.91)*(.02*fl))*sw;
p.y+=(.02*fl-.05*pt*crown.y)*sw-.025*tp*tp*crown.y;
eye=(cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix);
ax=sD;tn=aD;ln=normalize(aD*position.x+sD*(position.y-.5)+up*(position.z*1.6+.5));
lp=lamp-p;ink=pigment;ci=crown;
gl_Position=projectionMatrix*(modelViewMatrix*vec4(p,1.));
}`,
    fragmentShader:`
uniform sampler2D leaves;
uniform float clock,moving;
varying vec3 ax,tn,ln,ink,eye,ci,lp;
varying vec2 coord;
float p8(float x){x*=x;x*=x;return x*x;}
void main(){
float mip=clamp(log2(max(length(fwidth(coord)*256.),1.))*.25,0.,1.),m1=1.-mip;
vec4 lf=texture2D(leaves,coord);
if(lf.a<mix(.45,.2,mip))discard;
vec3 n=normalize(ln+(lf.g-.5)*1.3*tn+(lf.r-.5)*.3*ax),v=normalize(eye),vn=dot(n,v)<0.?-n:n,mn=normalize(vec3(-.4,.85,.35));
float bl=smoothstep(.05,.2,lf.b),tp=smoothstep(-.3,.85,vn.y),sk=ci.y,ao=ci.x*mix(.6,1.,smoothstep(.05,.8,coord.y))*(.7+.3*tp),ld=dot(lp,lp),la=1.8/(1.+.054*ld);
vec3 lD=lp/max(.001,sqrt(ld)),sky=vec3(.24,.34,.43),wrm=vec3(1.,.63,.235),bs=mix(vec3(.05,.03,.02),ink*mix(vec3(.9,1.,1.05),vec3(1.1,1.,.8),lf.b*.5)*ao,bl)*(.4+.8*lf.r);
float bk=clamp(dot(-v,lD),0.,1.),mh=p8(max(0.,dot(vn,normalize(mn+v)))),lh=p8(max(0.,dot(vn,normalize(lD+v)))),rm=1.-clamp(dot(vn,v),0.,1.);
float rf=coord.y*5.5-clock*moving*(1.+.4*ci.z)+sin(coord.x*18.+ci.z*24.)*.35,bd=p8(max(0.,sin(rf*6.28))),dt=smoothstep(.7,.95,coord.y)*(.4+.6*tp)*bl*m1;
bd*=bd*smoothstep(.1,.8,sin(coord.x*28.+floor(rf)*5.+ci.z*30.))*bl*tp*sk*m1;
vec3 c=bs*(sky*((.3+.7*tp)*(.35+.45*sk)+max(0.,dot(vn,mn))*(.5+sk))+wrm*la*((.2+.9*max(0.,dot(vn,lD)))*mix(.4,1.1,(1.-smoothstep(-.55,.45,vn.y)))+lf.b*(.2+.7*(bk*bk+max(0.,-dot(n,v)*dot(n,lD))))*bl));
c+=sky*(mh*(.095+mh*mh*.29)*tp*sk+rm*rm*rm*(.3+.7*sk)*.107)+wrm*(lh*lh*la*.32+dt*.1*la)+(sky*.65+wrm*.58*la)*(bd*.65+dt*.1*sk);
gl_FragColor=vec4(c,1.);
#include <tonemapping_fragment>
#include <colorspace_fragment>
}`,
  });
  material.addEventListener('dispose',()=>leaves.dispose());
  const mesh=new THREE.Mesh(sprays(arbor,lamps),material);
  mesh.name='Rain soaked crowns';
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  mesh.frustumCulled=false;
  const bounds=new THREE.Box3().setFromBufferAttribute(mesh.geometry.attributes.basePoint).expandByScalar(1.5);
  const volume=new THREE.Frustum(), local=new THREE.Matrix4();
  mesh.onBeforeRender=(_,scene,camera,g)=>{
    local.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse).multiply(mesh.matrixWorld);
    volume.setFromProjectionMatrix(local);
    g.setDrawRange(0,volume.intersectsBox(bounds)?g.index.count:0);
  };
  kit.root.add(mesh);
  kit.animate(t=>{mesh.visible=t>0;mesh.scale.y=Math.max(.001,t);});
}
