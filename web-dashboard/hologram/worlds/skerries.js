import { soundings } from './soundings.js';
import * as THREE from 'three';
import { naturalBridge,landing } from './haven.js';
import { scenery } from './scenery.js';
import { capeShadow,moonward } from './cape-shadow.js';
import { outcrops,islandFrame,mooring,puffinPerches } from './skerry-chart.js';
import { seawardEdge,seawardRadius } from './hour-glass.js';
import { defaultEye,measuredSide } from '../eye.js';

const fallback=defaultEye();

const {sin,cos,PI}=Math;
const puffinScale=.55;
const puffinShadow=(1.78/(puffinScale*puffinScale)).toFixed(3);

const cell=.3,horizon=[.6,1.3,2.6,4.6];

function openSky(points,facets,pigment){
  const stone=i=>pigment[4*i+3]===0;
  const bounds=new THREE.Box2(),at=new THREE.Vector2();
  for(let i=0;i<points.length/3;i++)if(stone(i))bounds.expandByPoint(at.set(points[3*i],points[3*i+2]));
  bounds.expandByScalar(horizon.at(-1)+cell);
  const {min}=bounds,columns=Math.ceil((bounds.max.x-min.x)/cell),rows=Math.ceil((bounds.max.y-min.y)/cell);
  const roof=new Float32Array(columns*rows).fill(-1.96);
  for(let i=0;i<facets.length;i+=3){
    if(!stone(facets[i]))continue;
    const [a,b,c]=[0,1,2].map(k=>facets[i+k]*3).map(k=>[(points[k]-min.x)/cell-.5,(points[k+2]-min.y)/cell-.5,points[k+1]]);
    const ux=b[0]-a[0],uz=b[1]-a[1],vx=c[0]-a[0],vz=c[1]-a[1],area=ux*vz-uz*vx;
    if(!area)continue;
    for(let row=Math.ceil(Math.min(a[1],b[1],c[1]));row<=Math.max(a[1],b[1],c[1]);row++){
      for(let column=Math.ceil(Math.min(a[0],b[0],c[0]));column<=Math.max(a[0],b[0],c[0]);column++){
        const x=column-a[0],z=row-a[1],u=(x*vz-z*vx)/area,v=(z*ux-x*uz)/area;
        if(u<0||v<0||u+v>1)continue;
        const k=row*columns+column;
        roof[k]=Math.max(roof[k],a[2]+u*(b[2]-a[2])+v*(c[2]-a[2]));
      }
    }
  }
  for(let i=0;i<points.length/3;i++){
    if(!stone(i))continue;
    const [x,y,z]=points.slice(3*i,3*i+3);
    let open=0;
    for(let k=0;k<8;k++){
      const dx=cos(k*PI/4),dz=sin(k*PI/4);
      let rise=0;
      for(const d of horizon){
        const column=Math.floor((x+d*dx-min.x)/cell),row=Math.floor((z+d*dz-min.y)/cell);
        rise=Math.max(rise,(roof[row*columns+column]-y-.12)/d);
      }
      open+=1/(1+rise*rise);
    }
    pigment[4*i]=open/8;
  }
}

function ledges(build){
  const points=[],facets=[],pigment=[],rig=[];
  function point(x,y,z,r,g,b,id,axis=0,turn=0){
    const i=points.length/3;
    points.push(x,y,z);
    pigment.push(r,g,b,id);
    rig.push(axis,turn);
    return i;
  }
  build(point,facets,points,pigment,rig);
  openSky(points,facets,pigment);
  const rock=new THREE.BufferGeometry();
  rock.setIndex(facets);
  rock.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  rock.setAttribute('pigment',new THREE.Float32BufferAttribute(pigment,4));
  rock.setAttribute('hinge',new THREE.Float32BufferAttribute(rig,2));
  rock.computeVertexNormals();
  return rock;
}

function haven(point,facets,points,pigment,rig){
  let seed=17841;
  const random=()=>((seed=Math.imul(1664525,seed)+1013904223>>>0)/4294967296);
  function skirt(start,n){
    for(let j=0;j<n;j++){
      const a=start+j,b=start+(j+1)%n;
      facets.push(a,b,a+n,b,b+n,a+n);
    }
  }
  function lid(base,n,tip,flip=false){
    for(let i=0;i<n;i++){
      const a=base+i,b=base+(i+1)%n;
      facets.push(tip,flip?b:a,flip?a:b);
    }
  }
  function stone(x,z,width,depth,height,bearing,main) {
    const n=main?12:7;
    const offset=random();
    const spokes=Array.from({length:n},(_,i)=>[(i+.15*random())*PI*2/n,.75+random()*.4,random()*.24]);
    const tilt=-.53+.88*random(),slant=.18+.3*random();
    const tone=.5*(random()+random()),sod=main?.4+.387*random():.66*random();
    const layers=main?[[-1,.97],[0,1.07],[.28,.91],[.76,.89],[.94,.64],[1,.48]]:[[-1,.9],[0,1],[.72,.91],[1,.56]];
    const flat=height*.88;
    for(const [k,[h,scale]] of layers.entries()){
      const base=points.length/3;
      for(let j=0;j<n;j++){
        const [a,s,t]=spokes[j];
        const r=s*scale*(.91+.19*random());
        const u=width*(r*sin(a+offset)+tilt*Math.max(0,h)*.31);
        const v=depth*(r*cos(a+offset)+slant*Math.max(0,h)*.25);
        const last=k===layers.length-1;
        const y=h<0?-1.86:last?flat:height*(h*(.92-t)+.041*random()+tilt*.32*u/width);
        point(x+u*cos(bearing)+v*sin(bearing),y,z+v*cos(bearing)-u*sin(bearing),0,tone,sod,0);
      }
      if(k)skirt(base-n,n);
    }
    const top=point(x,flat,z,0,tone,sod,0);
    lid(top-n,n,top);
    return flat;
  }
  function tussock(x,y,z,k){
    for(let i=0;i<13;i++){
      const b=i*2.39996+k;
      const c=cos(b),s=sin(b);
      const h=.53+random()*.87,w=.31+random()*.81;
      const start=point(x-.14*c,y-.24,z+.14*s,.054,.072,.009,1);
      point(x+.14*c,y-.24,z-.14*s,.054,.072,.009,1);
      point(x+w*s*.44-.082*c,y+h*.65,z+w*c*.44+.082*s,.27,.31,.031,1,.46,b);
      point(x+w*s*.44+.082*c,y+h*.65,z+w*c*.44-.082*s,.24,.273,.039,1,.46,b);
      point(x+w*s,y+h,z+w*c,.65,.52,.094,1,1,b);
      facets.push(start,start+1,start+2,start+1,start+3,start+2,start+2,start+3,start+4);
    }
  }
  function puffin(x,y,z,yaw,size) {
    size*=puffinScale;
    const blue=[.014,.02,.036],pearl=[.82,.88,.8],gold=[1.12,.56,.012];
    const ochre=[1.22,.133,.018],wing=[.024,.032,.045];
    const c=cos(yaw),s=sin(yaw);
    function oval(cx,cy,cz,rx,ry,rz,tilt,tint,body=2,n=7,m=4,draw=0){
      function plot(u,h,w){
        const r=1.+draw*h;
        const dx=cx+rx*u*r,dy=cy+ry*h*cos(tilt)-rz*w*sin(tilt),dz=cz+rz*w*cos(tilt)+ry*h*sin(tilt);
        return point(x+size*(dx*c+dz*s),y+dy*size,z+size*(dz*c-dx*s),...tint,body,x+size*.21*s,z+size*.21*c);
      }
      const base=plot(0,-1,0);
      for(let j=1;j<m;j++){
        const a=PI*(j/m-.5);
        for(let i=0;i<n;i++)plot(cos(a)*sin(2*PI*i/n),sin(a),cos(a)*cos(2*PI*i/n));
        if(j===1)lid(base+1,n,base,true);
        else skirt(base+1+(j-2)*n,n);
      }
      const crown=plot(0,1,0);
      lid(crown-n,n,crown);
    }
    oval(0,.91,-.13,.56,.92,.549,.56,blue,2,11,7,-.21);
    oval(0,.84,.11,.45,.72,.477,.292,pearl,2,10,6,-.16);
    oval(0,.621,-.72,.34,.62,.162,1.419,blue,2,7,4,.31);
    for(const side of [-1,1]) {
      oval(side*.435,.897,-.278,.158,.77,.3,.81,wing,2,8,5,.29);
      oval(side*.195,.161,-.077,.06,.263,.083,.14,ochre,2,5,3);
      oval(side*.195,.054,.117,.157,.076,.291,-.065,ochre,2,6,3);
    }
    oval(0,1.716,.21,.481,.516,.492,0,blue,3,12,7);
    for(const side of [-1,1]){
      oval(side*.267,1.724,.373,.234,.383,.316,.31,pearl,3,9,6,-.13);
      oval(side*.45,1.797,.533,.073,.096,.081,.07,blue,3,7,4,-.15);
      oval(side*.504,1.823,.569,.017,.028,.02,.07,pearl,3,4,3);
    }
    oval(0,1.616,.652,.216,.32,.142,-.12,gold,3,9,5,-.28);
    oval(0,1.627,.716,.192,.286,.136,-.085,[.087,.117,.129],3,9,5,-.16);
    oval(0,1.62,.788,.169,.26,.122,.05,gold,3,9,5);
    oval(0,1.633,.911,.157,.333,.213,-1.14,ochre,3,9,6,.53);
    oval(0,1.479,.946,.141,.035,.233,.39,blue,3,7,3);
  }
  for(const [j,[x,z,r,s,a,h]] of outcrops.entries()){
    const first=points.length/3;
    const firstFacet=facets.length;
    const crown=stone(x,z,r,s,h,a,true);
    const above=facets.length;
    const count=points.length/3;
    for(let i=0;i<10;i++){
      const t=(i+random()*.407)*PI*2/10;
      const u=r*sin(t)*(.86+random()*.23);
      const v=s*cos(t)*(.81+random()*.19);
      const scale=.156+.247*random();
      stone(x+cos(a)*u+sin(a)*v,z+cos(a)*v-sin(a)*u,r*scale,s*(scale+.048),Math.max(.3,h*(.1+(sin(t)>.25?.39:.74)*random())),a+random()*.41,false);
    }
    if(r>4.12) {
      const down=new THREE.Ray(new THREE.Vector3(),new THREE.Vector3(0,-1,0));
      const surface=new THREE.Vector3(),face=new THREE.Triangle();
      const root=(x,z)=>{
        down.origin.set(x,h*2,z);
        let floor=-Infinity;
        for(let i=firstFacet;i<above;i+=3){
          face.a.fromArray(points,facets[i]*3);
          face.b.fromArray(points,facets[i+1]*3);
          face.c.fromArray(points,facets[i+2]*3);
          if(down.intersectTriangle(face.a,face.b,face.c,false,surface))floor=Math.max(floor,surface.y);
        }
        return floor;
      };
      const start=points.length;
      tussock(x-r*.19,crown,z+s*.172,2*j);
      tussock(x-r*.23,crown,z-s*.15,j*.3);
      tussock(x-.55,crown,z-s*.182,2.4*j);
      for(let i=start;i<points.length;i+=3) {
        if(rig[2*i/3]===0)points[i+1]=root(points[i],points[i+2])-.15;
      }
    }
    const perch=puffinPerches.find(item=>item.ledge===j);
    if(perch){
      const px=x+perch.dx,pz=z+perch.dz;
      puffin(px,crown,pz,perch.yaw,perch.size);
      for(let i=first;i<count;i++){
        rig[i*2]=px;
        rig[i*2+1]=pz;
      }
    }
  }
  naturalBridge(point,facets);
  landing(point,facets);
}

const vertexShader=`
  ${islandFrame}
  uniform float seconds,emerge,horizon;
  attribute vec4 pigment;
  attribute vec2 hinge;
  varying vec3 p,ridge;
  varying vec4 hue;
  varying vec2 hingeSeat;
  void main() {
    p=position;
    hue=pigment;
    hingeSeat=hinge;
    ridge=normal;
    if(pigment.w==1.)p.x+=hinge.x*(.133+.154*sin(2.43*seconds+.641*p.x+.413*p.z)+.09*sin(3.32*seconds+hinge.y));
    if(pigment.w==3.){
      float t=seconds*.96+hinge.x*.335;
      float a=.59*sin(t)*smoothstep(-.29,.57,cos(1.346*t))+.135*cos(2.8*t);
      mat2 yaw=mat2(cos(a),-sin(a),sin(a),cos(a));
      p.xz=hinge+yaw*(p.xz-hinge);
      ridge.xz=yaw*ridge.xz;
    }
    if(pigment.w==6.){
      float wave=6.1*seconds-6.7*hinge.x;
      p.z+=hinge.x*(.45*sin(wave)+.19*sin(1.41*wave));
      p.y+=.174*hinge.x*sin(1.17*wave);
    }
    p.y=mix(-1.96,p.y,emerge);
    p.y=min(p.y,p.y/skerryScale);
    vec4 world=modelMatrix*vec4(p,1.);
    if(horizon>.2){
      float d=max(0.,-world.z-28.);
      world.z+=d*d/(17.+d);
    }
    gl_Position=projectionMatrix*viewMatrix*world;
    float heightScale=length(modelMatrix[1].xyz)/length(modelMatrix[0].xyz);
    p.y*=heightScale;
    ridge.y/=heightScale;
    vec2 origin=vec2(0.,mooring);
    p.xz=mix(origin,p.xz,skerryScale);
    p.y*=skerryScale;
    hingeSeat=mix(origin,hingeSeat,skerryScale);
  }
`;

const fragmentShader=`
  ${islandFrame}
  varying vec3 p,ridge;
  varying vec4 hue;
  varying vec2 hingeSeat;
  uniform vec3 sun,perspective;
  uniform float daylight,twilight,sweepAngle,seconds;
  uniform sampler2D rock,stoneNormal;
  ${capeShadow}
  void main(){
    vec3 view=normalize(perspective-p);
    vec3 key=normalize(mix(${moonward},sun,daylight));
    vec3 lunar=vec3(.18,.32,.61);
    vec3 fill=mix(lunar,vec3(1.42,1.28,1.08),daylight)+vec3(1.22,.35,.07)*twilight;
    vec3 sky=mix(vec3(.13,.23,.44),vec3(.62,.83,.99),daylight);
    vec2 ray=normalize(p.xz+vec2(5.,9.));
    float fan=dot(ray,vec2(cos(sweepAngle),sin(sweepAngle)));
    float beam=smoothstep(.942,.998,fan)*(1.-.89*daylight);
    vec3 lamplight=vec3(1.48,.71,.18)*(.045+.64*beam+.14*twilight);
    vec3 n=normalize(ridge);
    vec3 across=dFdx(p),down=dFdy(p);
    vec3 slope=normalize(cross(across,down));
    vec3 tint=hue.xyz;
    float part=floor(hue.w+.5);
    float wet=0.;
    if(part<.5){
      vec3 side=abs(slope),along=side.x>side.z?vec3(0.,0.,1.):vec3(1.,0.,0.),upward=vec3(0.,1.,0.);
      if(side.y>.64){along=vec3(1.,0.,0.);upward=vec3(0.,0.,1.);}
      vec2 uv=vec2(dot(p,along),dot(p,upward))*.083+hue.g*vec2(3.1,7.3);
      vec2 gu=vec2(dot(across,along),dot(across,upward))*.083,gv=vec2(dot(down,along),dot(down,upward))*.083;
      vec3 chips=textureGrad(rock,uv,gu,gv).rgb;
      vec3 detail=textureGrad(stoneNormal,uv,gu,gv).rgb-.5;
      n=normalize(mix(n,slope,.82)+2.6*(detail.x*along+detail.y*upward));
      float worn=(chips.r-.23)*7.;
      tint=mix(vec3(.092,.104,.128),vec3(.252,.2,.166),hue.g)*clamp(1.+worn,.3,1.9);
      float moss=smoothstep(.42,.85,hue.b+.6*detail.x+.9*worn)*smoothstep(1.7,3.7,p.y)*smoothstep(.61,.96,n.y);
      tint=mix(tint,mix(vec3(.176,.25,.038),vec3(.449,.298,.037),hue.g)*(.61+.61*chips.g),moss);
      float swell=.45+.22*sin(.97*p.x+.52*p.z+3.28*seconds+sin(.484*p.z-1.72*seconds));
      wet=1.-smoothstep(swell,swell+2.5,p.y+worn);
      tint*=1.-.66*wet;
    }
    if((part==1.||part>3.5)&&!gl_FrontFacing)n=-n;
    float up=clamp(.55+.45*n.y,0.,1.);
    float sunlit=max(.0,dot(key,n))*(1.-.76*towerShadow(p));
    float rim=1.-max(0.,dot(n,view));
    float open=part<.5?hue.r*(.18+.62*hue.r):1.;
    vec3 light=sky*(.39+.82*up)*open+fill*sunlit+lamplight*max(.0,dot(n,vec3(-ray.x,.75,-ray.y)));
    vec3 color=tint*light;
    if(part<.5){
      color+=fill*pow(max(0.,dot(n,normalize(view+key))),41.)*(.09+.3*wet)*hue.r;
      color+=lamplight*rim*rim*.32;
      vec2 toe=(p.xz-hingeSeat)/skerryScale;
      color*=1.-.74*exp2(-${puffinShadow}*dot(toe,toe))*smoothstep(.21,.71,n.y);
    } else if(part>3.5){
      if(part==5.)color+=tint*mix(3.3,.34,daylight);
      else color+=tint*(.12+.29*twilight)+sky*.07*rim*rim;
    } else if(part>1.5){
      color+=tint*(.32+.3*twilight)+sky*.21*rim*rim;
    }
    color*=smoothstep(-1.6,2.,p.y);
    gl_FragColor=vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function keepReadingsClear(kit,mesh,fit,outer) {
  const mode=kit.exhibit.heatView??'day';
  const edge=seawardEdge(mode);
  const radius=seawardRadius(mode);
  const bank=outer.geometry.attributes;
  let margin=Infinity;
  for(let i=0;i<bank.position.count;i++){
    const flutter=bank.hinge.getX(i);
    const height=bank.position.getY(i)+flutter*.174;
    if(height<=0)continue;
    const near=Math.hypot(bank.position.getX(i),bank.position.getZ(i))-.64*flutter;
    margin=Math.min(margin,(near-radius)/height);
  }
  const {position,pigment,hinge}=mesh.geometry.attributes;
  let previous=-1;
  kit.prepareView(()=>{
    const config=kit.phase.config;
    const place=config?.seat??fallback;
    const slope=kit.phase.folded?Math.hypot(measuredSide,Math.min(680,place.z+60))/Math.max(150,place.y-60)
      :Math.hypot(70,490)/180;
    if(slope===previous)return;
    previous=slope;
    outer.scale.y=Math.min(1,margin/slope);
    if(mode==='dial')return;
    let support=0;
    for(let i=0;i<position.count;i++){
      const y=position.getY(i);
      if(y<=0)continue;
      let z=position.getZ(i);
      if(pigment.getW(i)===3)z=hinge.getY(i)-Math.hypot(position.getX(i)-hinge.getX(i),z-hinge.getY(i));
      support=Math.max(support,mooring-z+y*slope);
    }
    const scale=fit.value=Math.min(1,(mooring-edge)/support);
    mesh.scale.setScalar(scale);
    mesh.position.z=mooring*(1-scale);
  });
}

export function skerries(kit,light,reflection) {
  const skerryScale={value:1};
  const uniforms={skerryScale,...light,rock:{value:kit.textures?.acquire?.('basalt')},stoneNormal:{value:kit.textures?.acquire?.('basalt-relief')},emerge:{value:1}};
  function headland(title,key,build,signals) {
    const mesh=new THREE.Mesh(scenery(key,()=>ledges(build)),new THREE.ShaderMaterial({uniforms:signals,vertexShader,fragmentShader,side:THREE.DoubleSide}));
    mesh.name=title;
    mesh.userData.unlit=mesh.userData.light=mesh.userData.crosses=true;
    mesh.raycast=()=>{};
    mesh.layers.enable(reflection);
    kit.root.add(mesh);
    return mesh;
  }
  const mesh=headland('Puffin ledges','puffin-ledge',haven,uniforms);
  const outer=headland('Sounding rocks','outer-reefs',soundings,{...uniforms,skerryScale:{value:1}});
  keepReadingsClear(kit,mesh,skerryScale,outer);
  kit.animate(t=>{
    uniforms.emerge.value=THREE.MathUtils.smootherstep(t,0,.37);
    mesh.visible=outer.visible=uniforms.emerge.value>0;
  });
  return skerryScale;
}
