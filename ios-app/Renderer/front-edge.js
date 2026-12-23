import * as THREE from 'three';
import { layers } from '../../web-dashboard/hologram/worlds/crossing.js';

const { abs, atan2, ceil, cos, floor, hypot, max, min, sin, PI } = Math;
const { clamp, lerp, smoothstep } = THREE.MathUtils;
const reach={side:8,front:5.2,lead:36,soft:.6,rim:.5,round:14,ledge:18,merge:60,emerge:12,slip:8};
export const spans={side:16,corner:5,front:28};
const crests=2*(spans.side+spans.corner)+spans.front+1;
const steps=60;
const finer=4;
const skirt={reach:.7,step:.15,hold:.3};
export const hold=.3;
const facets=2.4;
const inside={depths:14,light:.5,lamps:.4};

const soil={depth:5.1,cap:.7,wave:.5,beds:.62,stones:.42,course:0,wet:0,vault:0};
const cuts={
  skyline:{...soil,colors:[0x364259,0x2f2f39,0x111017,0x4a4650],cap:.8,wave:0,beds:0,stones:.12,vault:9.5},
  beams:{...soil,colors:[0x9fe2e0,0x0e5866,0x021219,0x8fe3df],cap:.3,wave:.35,wet:1},
  heat:{...soil,colors:[0xb7daf0,0x0d4670,0x020b17,0x8cc8ee],cap:.3,wave:.5,wet:1},
  ring:{...soil,colors:[0xe9c78f,0x94602f,0x3f2214,0xd9be93],cap:.9,beds:.5,stones:.3},
  deck:{...soil,colors:[0x3f4557,0x2a2c39,0x0e0c0f,0x4a4a58],cap:0,wave:0,beds:0,stones:0,course:2.7},
  columns:{...soil,colors:[0xb9822f,0x3b1f0d,0x170b05,0x7d5f40],cap:.8,beds:.4,stones:.5},
  stack:{...soil,colors:[0xe8935c,0xa8452a,0x4b1c22,0xe0b283],cap:.5,beds:.9,stones:.1},
  ribbon:{...soil,colors:[0xf1f7ff,0x7fb0e8,0x1c3560,0xcfe6ff],depth:6,cap:2.2,beds:.5,stones:.12},
};

function evenly(trail,gone,count,put) {
  const lengths=[0];
  let skipped=0;
  for (let i=1;i<trail.length;i++) {
    const length=trail[i].distanceTo(trail[i-1]);
    lengths.push(lengths[i-1]+length);
    skipped+=length*gone(i);
  }
  for (let j=0,k=1;j<=count;j++) {
    const at=lerp(skipped,lengths.at(-1),j/count);
    while (k<trail.length-1 && lengths[k]<at) k++;
    put(j,trail[k-1].clone().lerp(trail[k],max(0,at-lengths[k-1])/max(1e-6,lengths[k]-lengths[k-1])));
  }
}

const unlike=[5,12],brow=5.4,around=[];
for (let v=-floor(brow);v<=brow;v++) for (let u=-floor(brow);u<=brow;u++) if (hypot(u,v)<=brow) around.push([u,v]);
function landform(node,root) {
  const {index,attributes:{position}}=node.geometry,place=root.matrixWorld.clone().invert().multiply(node.matrixWorld).setPosition(0,0,0);
  place.premultiply(new THREE.Matrix4().makeRotationY(atan2(place.elements[2],place.elements[0])));
  const {array:spots}=position.clone().applyMatrix4(place),{min:low,max:high}=new THREE.Box3().setFromArray(spots);
  const left=floor(low.x)-1,back=floor(low.z)-1,wide=ceil(high.x)-left+2,deep=ceil(high.z)-back+2,tops=new Float32Array(wide*deep).fill(-Infinity);
  const corner=index ? k=>3*index.getX(k) : k=>3*k;
  for (let i=0;i<(index ?? position).count;i+=3) {
    const a=corner(i),b=corner(i+1),c=corner(i+2),x=spots[a]-left,z=spots[a+2]-back;
    const ux=spots[b]-spots[a],uz=spots[b+2]-spots[a+2],vx=spots[c]-spots[a],vz=spots[c+2]-spots[a+2],area=ux*vz-vx*uz;
    if (!area) continue;
    for (let j=ceil(z+min(0,uz,vz));j<=z+max(0,uz,vz);j++) for (let k=ceil(x+min(0,ux,vx));k<=x+max(0,ux,vx);k++) {
      const u=((k-x)*vz-(j-z)*vx)/area,v=((j-z)*ux-(k-x)*uz)/area,at=j*wide+k;
      if (min(u,v,1-u-v)>-1e-6) tops[at]=max(tops[at],spots[a+1]+u*(spots[b+1]-spots[a+1])+v*(spots[c+1]-spots[a+1]));
    }
  }
  const brows=new Float32Array(tops.length).fill(NaN),known=k=>tops[k],highest=k=>{
    if (brows[k]===brows[k]) return brows[k];
    const i=k%wide,j=floor(k/wide);
    let top=-Infinity;
    for (const [u,v] of around) if (i+u>=0 && i+u<wide && j+v>=0 && j+v<deep) top=max(top,tops[k+v*wide+u]);
    return brows[k]=top;
  };
  const toLand=new THREE.Matrix4(),spot=new THREE.Vector3();
  let rise;
  return {node,
    face(glass,up) {
      const {elements}=toLand.copy(node.matrixWorld).invert().premultiply(place).multiply(glass);
      rise=elements[5]*up.y+elements[9]*up.z;
    },
    heights(a,y,z) {
      spot.set(a,y,z).applyMatrix4(toLand);
      const u=clamp(spot.x-left,0,wide-1.001),v=clamp(spot.z-back,0,deep-1.001),i=floor(u),j=floor(v),k=j*wide+i;
      return [known,highest].map(of=>{
        const high=lerp(lerp(of(k),of(k+1),u-i),lerp(of(k+wide),of(k+wide+1),u-i),v-j);
        return high>=low.y ? (high-spot.y)/rise : -Infinity;
      });
    }};
}

export function landCrest({rise:[level,toward],shore,seat,halfWidth,halfHeight,ceiling,ground,height},out=new Float32Array(3*crests)) {
  const {side,corner,front}=spans,last=crests-1,{round}=reach,heights=[];
  const advance=(y,h)=>{
    const s=(shore*level+h-seat*toward)/(y*level-seat*toward);
    return (seat*(1-s)-h*toward)/level;
  };
  const half=lead=>(halfWidth+reach.side*smoothstep(lead,0,reach.lead))*(seat-lead)/seat;
  const on=(a,b,h)=>new THREE.Vector3(a,shore-b*toward+h*level,b*level+h*toward);
  const place=(i,point)=>point.toArray(out,3*i);
  const foot=-(halfHeight+reach.front),top=advance(ceiling+reach.rim,0),near=-reach.lead;
  let mean=0,lowest=Infinity,brink=advance(foot,0),lead=brink*level;
  const cut=(i,a,b)=>{
    const h=height(a,b);
    lowest=min(lowest,h);
    place(i,on(a,b,h));
  };
  for (let pass=0;pass<4;pass++) {
    let sum=0;
    for (let i=0;i<=front;i++) sum+=heights[i]=ground(half(lead)*(2*i/front-1),brink);
    mean=sum/(front+1);
    brink=advance(foot,max(mean,max(...heights)-reach.ledge));
    lead=brink*level+mean*toward;
  }
  const stand=(a,b)=>{
    const high=height(a,b,brink-round-b),low=min(high,ground(a,b));
    return on(a,b,low+(high-low)*clamp(on(a,b,high).z/reach.emerge,0,1));
  };
  const edges=[-1,1].map(sign=>{
    let edge=halfWidth,broad=halfWidth+reach.rim,crown=-Infinity;
    const trail=[new THREE.Vector3(sign*broad,ceiling+reach.rim,0)];
    for (let j=0;j<=steps;j++) {
      const t=j/steps*1.25-.25,b=t<0 ? near+4*t*(near-top) : near+(brink-round-near)*t*t;
      let point=stand(sign*edge,b);
      if (point.z>0) {
        broad=max(broad,halfWidth+reach.side*smoothstep(point.z,0,reach.lead));
        edge=broad*(seat-point.z)/seat;
        point=stand(sign*edge,b);
      }
      trail.push(point.z>0 ? point : point.set(sign*broad,point.y*seat/(seat-point.z),0));
    }
    const under=[],raised=[];
    for (let i=trail.length-1;i>=0;i--) {
      const point=trail[i],nearer=seat/(seat-point.z);
      crown=max(crown,point.y*nearer);
      raised[i]=crown-point.y*nearer;
      under[i]=ceiling+reach.rim-crown;
      point.y=crown/nearer;
    }
    const gone=i=>1-clamp(under[i]/max(1e-9,.2*(under[i]-under[i-1]),min(reach.slip,raised[i-1])),0,1);
    evenly(trail,gone,side,(j,point)=>{
      if (!j) point.y=max(point.y,(ceiling+reach.rim)*(seat-point.z)/seat);
      place(sign<0 ? j : last-j,point);
    });
    for (let j=1;j<=corner;j++) {
      const angle=j*PI/2/corner,a=sign*(edge-round*(1-cos(angle))),b=brink-round*(1-sin(angle));
      cut(sign<0 ? side+j : last-side-j,a,b);
    }
    return sign*(edge-round);
  });
  for (let i=1;i<front;i++) cut(side+corner+i,lerp(...edges,i/front),brink);
  return {crest:out,mean,lowest,front:{y:shore-brink*toward+mean*level,z:brink*level+mean*toward}};
}

const vertexShader=(grip,own='')=>`
  attribute vec3 spot;
  uniform mat4 glass,grain;
  uniform vec3 crest[${crests}];
  uniform vec4 form,slope,panel;
  uniform float depthShift;${own}
  varying vec4 cut;
  varying vec3 place,over;
  varying vec2 behind;
  varying float facing;
  vec3 ridge(float at) {
    int k=int(min(floor(at),${(crests-2).toFixed(1)}));
    float f=at-float(k);
    vec3 a=crest[max(k-1,0)],b=crest[k],c=crest[k+1],d=crest[min(k+2,${crests-1})];
    return b+.5*f*(c-a+f*(2.*a-5.*b+4.*c-d+f*(3.*(b-c)+d-a)));
  }
  void main() {
    float row=position.x,front=spot.y,inner=1.-min(row,1.);
    vec3 at=ridge(spot.x);
    vec3 axis=vec3(grain[0].x,0.,grain[0].z),here=(grain*vec4(at,1.)).xyz;
    float aside=sign(spot.z)*step(.001,abs(spot.z));
    vec2 inland=vec2(slope.y,-slope.x);
    float lies=(dot(here,normalize(axis))+aside*dot(at.yz-crest[${(crests-1)/2}].yz,inland)*length(axis))*${facets.toFixed(1)};
    at.yz+=slope.xy*(front*form.z*(1.-inner)*(.5*sin(.41*lies)+.3*sin(1.13*lies+1.7)+.2*sin(2.7*lies+.6)));
    at.x-=spot.z*inner*(1.-front)*${reach.soft.toFixed(1)}*smoothstep(0.,9.,at.z);
    at.yz-=vec2(-slope.y,slope.x)*(inner*front*${reach.rim.toFixed(1)});
    float high=dot(at.yz,slope.xy)-slope.z,deep=high*front*step(1.5,row);
    at.yz-=slope.xy*deep;
    vec4 view=viewMatrix*(glass*vec4(at,1.));
    float held=-view.z*(1.-${grip}*position.y);
    if(row>2.5) {
      vec3 corner=crest[at.x<0. ? ${spans.side} : ${crests-1-spans.side}];
      float seat=slope.w,away=seat-at.z,plane=seat*abs(front>0. ? corner.x : at.x);
      vec2 outward=${skirt.reach.toFixed(1)}*vec2(spot.z*panel.x,-front*panel.z),seen=at.xy*(seat/away);
      float met=front>0. ? away : seat*(seat*slope.x+corner.y*slope.y-corner.z*slope.x)/(seat*slope.x+seen.y*slope.y);
      float ends=max(0.,(plane/met-abs(seen.x))/max(.0001,abs(outward.x))),turns=front>0. ? min(1.,ends) : 0.,along=row>5.5 ? 1. : min(front>0. || row>3.5 ? 1. : ${skirt.step.toFixed(2)},ends);
      float far=mix(away,min(away,plane/max(.0001,abs(seen.x+outward.x))),smoothstep(0.,${reach.lead.toFixed(1)},at.z));
      away=1./mix(1./away,1./far,(along-turns)/max(.0001,1.-turns));
      at=vec3((seen+along*outward)*(away/seat)+step(6.5,row)*outward,seat-away);
      view=viewMatrix*(glass*vec4(at,1.));
      if(front==0.) held=-view.z*(1.-${grip}*position.y);
    }
    gl_Position=projectionMatrix*view;
    float away=min(-view.z,held);
    gl_Position.z=(projectionMatrix[3][2]/away-projectionMatrix[2][2])*gl_Position.w;
    gl_Position.z=mix(gl_Position.z,gl_Position.w,depthShift);
    cut=vec4(lies,deep,row,high-deep);
    place=at;
    over=vec3(gl_Position.xy,gl_Position.w);
    vec2 pane=over.xy*vec2(panel.x,panel.z);
    behind=vec2((dot(grain[3].xyz,normalize(axis))*over.z+pane.x*length(axis))*${facets.toFixed(1)},pane.y*slope.x-slope.z*over.z);
    facing=front;
  }`;

const offTheRim=name=>`vec2 point=over.xy/over.z*vec2(panel.x,panel.z),q=abs(point)-rim.xz+rim.w;
    float ${name}=length(max(q,0.))+min(max(q.x,q.y),0.)-rim.w;`;

const onTheFrame=wallFoot=>`
  uniform vec4 rim,panel;
  uniform mat4 projectionMatrix;
  varying vec3 over;
  void main() {
    ${offTheRim('off')}
    vec2 arc=sign(point)*(min(q.x,q.y)>0. ? normalize(q) : step(q.yx,q));
    point-=arc*off;
    float d;
      ${wallFoot()}
    if(off<d+.5*fwidth(off)) discard;
    gl_FragDepth=0.;
    gl_FragColor=vec4(0.);
  }`;

const fragmentShader=(uniforms,frameInk)=>`
  uniform vec4 form,bed,rim,panel;
  uniform vec3 colors[4];
  uniform float time;
  uniform ${uniforms};
  varying vec4 cut;
  varying vec3 place,over;
  varying vec2 behind;
  varying float facing;
  ${frameInk}
  float hash(float n) { return fract(sin(n*127.1)*4375.85); }
  float waver(float x) {
    float i=floor(x),f=fract(x);
    return mix(hash(i),hash(i+1.),f*f*(3.-2.*f));
  }
  float mottle(vec2 p) {
    float row=floor(p.y),f=fract(p.y);
    return mix(waver(p.x+37.*row),waver(p.x+37.*row+37.),f*f*(3.-2.*f));
  }
  vec3 ground(float along,float deep,float high) {
    float level=high*bed.x+1.5*waver(.09*along)+.5*waver(.53*along+7.),layer=floor(level),within=fract(level),kind=hash(layer+3.7);
    vec3 earth=mix(colors[1],colors[2],smoothstep(0.,16.,deep+3.*waver(.21*along)));
    earth=mix(earth,mix(colors[0],colors[3],kind),step(.62,kind)*(.16+.5*step(.8,bed.x)));
    earth*=.78+.4*mottle(vec2(1.3*along,2.6*high))+.22*mottle(vec2(4.7*along,5.3*high));
    earth*=1.-.38*smoothstep(.7,1.,within)*step(.01,bed.x);
    vec2 grid=vec2(along/3.1+.5*hash(floor(high/2.1)),high/2.1),cell=floor(grid),off=fract(grid)-.5;
    float pick=hash(cell.x*1.7+cell.y*9.2);
    off-=.3*vec2(hash(cell.x+17.*cell.y)-.5,hash(3.*cell.x+5.*cell.y)-.5);
    float stone=length(off*vec2(1.+pick,1.5+pick));
    earth*=1.-.45*(1.-smoothstep(.3,.42,length((off+vec2(0.,.07))*vec2(1.+pick,1.5+pick))))*step(pick,bed.y);
    return mix(earth,colors[3]*(.55+1.3*off.y+.25*pick),(1.-smoothstep(.27,.32,stone))*step(pick,bed.y));
  }
  vec3 masonry(float along,float high) {
    float row=floor(high/bed.z),x=along/(2.3*bed.z)+.5*row+.3*hash(row),block=floor(x)+31.*row;
    vec2 edge=vec2(.5-abs(fract(x)-.5),.5-abs(fract(high/bed.z)-.5))*vec2(2.3*bed.z,bed.z);
    float gap=min(edge.x,edge.y);
    vec3 stone=mix(colors[1],colors[0],hash(block))*(.7+.45*mottle(vec2(1.9*along,2.7*high)));
    stone*=.86+.34*smoothstep(.55,.95,fract(high/bed.z));
    return mix(colors[2],stone,smoothstep(.1,.32,gap));
  }
  vec3 water(float along,float deep,float under) {
    float ripple=waver(.55*along+2.2*sin(.5*under+.35*time)+.3*time),glint=pow(ripple,4.);
    return mix(colors[1],colors[2],smoothstep(0.,7.,deep))*(.85+.6*ripple)+colors[3]*(.5*glint*(1.-smoothstep(0.,5.,deep)));
  }
  void main() {
    float along=cut.x,deep=cut.y,row=cut.z,high=cut.w;
    ${offTheRim('d')}
    float shade=(.6+.4*facing)*(.42+.58*smoothstep(0.,.6*form.x,high)),below=smoothstep(2.-clamp(1.5*fwidth(row),.025,1.),2.,row),turned=smoothstep(0.,.3,facing),lip=max(turned,1.-smoothstep(-.3,0.,d)),lamp=1.,under=deep;
    vec3 stands=place;
    if(row>1.+step(.001,facing)) {
      stands=vec3(point,0.);
      along=behind.x/over.z;
      high=behind.y/over.z;
      under=form.x-high;
      deep=max(0.,under)/${inside.depths.toFixed(1)};
      shade=${inside.light.toFixed(2)};
      lamp=${inside.lamps.toFixed(2)};
      below=smoothstep(-.3,0.,d);
    }
    vec3 shine,graze;
    lampLight(stands.xy,stands.z,shine,graze);
    float cap=form.y*(.72+.56*mix(.5,waver(.37*along),step(.01,form.z)));
    vec3 face=bed.w>.5 ? water(along,deep,under) : bed.z>0. ? masonry(along,high) : ground(along,deep,high);
    face*=1.-.4*exp(-1.1*max(0.,deep-cap))*(1.-bed.w);
    vec3 crust=colors[0]*(1.-.3*deep/max(.01,cap))*(.86+.28*waver(2.3*along));
    face=mix(crust,face,smoothstep(cap-.14,cap+.14,deep+1e3*step(cap,.01)));
    face*=shade*(1.-.6*smoothstep(form.x,3.*form.x,deep));
    face*=.86+.3*bounce.rgb+.9*graze/(1.+graze);
    if(form.w>0.) {
      float bay=floor(along/form.w),x=(fract(along/form.w)-.5)*form.w,storey=form.x+1.,y=fract(high/storey)*storey-.7;
      float arch=max(abs(x)-3.,length(vec2(x,max(0.,y-.4))/vec2(3.,2.4))*3.-3.);
      vec3 glow=mix(vec3(1.,.56,.17),vec3(.2,.72,.95),step(.76,hash(bay)))*(.5+.5*exp(-.32*x*x))*(1.-.18*y)*lamp;
      glow*=1.-.75*(1.-smoothstep(.08,.2,abs(abs(x)-1.05)));
      face=mix(face,glow,(1.-smoothstep(-.14,.1,arch))*smoothstep(-.05,.1,y));
      face+=glow*(.16*exp(-1.1*max(0.,arch)));
    }
    vec3 lit=mix(vec3(.5),colors[0],turned)*(1.05+.3*bounce.rgb+.5*graze/(1.+graze));
    vec3 dark=frameInk(point,d)*mix(.12,1.,smoothstep(-.25,.2,d));
    float edge=mix(row*row*(3.-2.*row),row*mix(.3,.8,turned),lip);
    gl_FragColor=row<1. ? vec4(mix(dark,lit,lip),edge) : vec4(mix(face,dark,below),1.);
  }`;

function ribbon(covers,{firm=1,lift=0}={}) {
  const {side,corner,front}=spans,position=[],spot=[],backToFront={left:[],right:[]};
  for (let i=0;i<=finer*(crests-1);i++) {
    const at=i/finer,left=at<(crests-1)/2,from=left ? at : crests-1-at,piece=[];
    const angle=Math.min(1,max(0,(from-side)/corner))*PI/2,face=Number(from>side),past=face || firm*smoothstep(from-side,-3.5,-1.5);
    const grips=[0,min(1,max(0,(from-side)/2))**3,face,face,face,past,past,past],rows=grips.length;
    for (let row=0;row<rows;row++) {
      const v=position.length/3,quad=[v-rows-1,v-1,v-rows,v];
      position.push(row,grips[row]+lift,0);
      spot.push(at,sin(angle),(left ? -1 : 1)*cos(angle));
      if (i && row && covers(row,quad.some(k=>position[3*k+1]>lift))) piece.unshift(...quad.slice(0,3),v-rows,v-1,v);
    }
    if (left) backToFront.left.push(...piece); else backToFront.right.unshift(...piece);
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  geometry.setAttribute('spot',new THREE.Float32BufferAttribute(spot,3));
  geometry.setIndex(Object.values(backToFront).flat());
  return geometry;
}

const raw=hex=>[16,8,0].map(shift=>(hex>>shift & 255)/255);

export function frontEdge({uniforms:shared,names,frameInk,wallFoot}) {
  const crest=new Float32Array(3*crests),grain=new THREE.Matrix4();
  const uniforms={...shared,glass:{value:new THREE.Matrix4()},grain:{value:grain},crest:{value:crest},slope:{value:new THREE.Vector4()},
    form:{value:new THREE.Vector4()},bed:{value:new THREE.Vector4()},colors:{value:Array.from({length:4},()=>new THREE.Vector3())},time:{value:0},depthShift:{value:0}};
  const band=ribbon((row,holds)=>holds,{firm:skirt.hold});
  function strip(name,renderOrder,geometry,material) {
    const sheet=new THREE.Mesh(geometry,new THREE.ShaderMaterial({transparent:true,depthFunc:THREE.AlwaysDepth,side:THREE.DoubleSide,forceSinglePass:true,...material}));
    return Object.assign(sheet,{name,renderOrder,frustumCulled:false,raycast(){}});
  }
  const gate=(name,order,grip)=>strip(name,order,band,{uniforms:{...uniforms,grip:{value:grip}},vertexShader:vertexShader('grip','\n  uniform float grip;'),fragmentShader:'void main() { gl_FragColor=vec4(0.); }'});
  const looks={uniforms,vertexShader:vertexShader(hold.toFixed(2)),fragmentShader:fragmentShader(names,frameInk)},cut=ribbon((row,holds)=>holds || row>1);
  const mesh=strip('Glass shoreline',layers.shoreline,cut,{...looks,depthFunc:THREE.NotEqualDepth});
  const lip=strip('Glass shoreline lip',layers.lip,ribbon((row,holds)=>!holds && row===1,{lift:.02}),{...looks,depthFunc:THREE.LessEqualDepth,depthWrite:false});
  mesh.visible=lip.visible=false;
  mesh.add(gate('Glass shoreline released',layers.released,0),gate('Glass shoreline held again',layers.heldAgain,hold),
    strip('Glass shoreline in the scene',layers.foreland,cut,looks),strip('Glass shoreline cleared',layers.cleared,cut,{...looks,fragmentShader:onTheFrame(wallFoot)}));
  const up=new THREE.Vector3(),turn=new THREE.Quaternion(),spot=new THREE.Vector3(),traced=[];
  let front,lands,owner;
  function update(pass,glass,rig) {
    const {depth,cap,wave,beds,stones,course,wet,vault,colors}=cuts[rig.kind] ?? cuts.columns,{relief}=rig.phase ?? {};
    up.set(0,1,0).applyQuaternion(turn.copy(pass.camera.quaternion).invert());
    grain.copy(rig.root.matrixWorld).invert().multiply(glass);
    uniforms.glass.value.copy(glass);
    uniforms.time.value=rig.phase?.time?.value ?? 0;
    uniforms.depthShift.value=rig.phase?.depthShift ?? 0;
    const {x:halfWidth,z:halfHeight}=shared.rim.value,{shore}=pass,seat=(pass.seatDepth ?? pass.glassDistance)/pass.unitsPerMm;
    if (owner!==rig) {
      owner=rig;
      lands=[];
      rig.root.traverse(node=>{ if (node.isMesh && node.userData.bluff) lands.push(landform(node,rig.root)); });
    }
    const state=[rig,relief,up.y,up.z,shore,seat,halfWidth,halfHeight,...[grain,...lands.map(({node})=>node.matrixWorld)].flatMap(({elements})=>elements)];
    if (state.every((value,i)=>value===traced[i])) return front;
    traced.splice(0,traced.length,...state);
    const scale=spot.setFromMatrixColumn(grain,0).length();
    for (const land of lands) land.face(glass,up);
    const at=(a,b)=>[a,shore-b*up.z,b*up.y],counts=apart=>smoothstep(apart*scale,...unlike);
    const ground=(a,b)=>{
      if (!relief) return 0;
      const {x,y,z}=spot.set(...at(a,b)).applyMatrix4(grain);
      return (relief(x,z)-y)/scale;
    };
    const height=(a,b,inland=0)=>{
      const known=ground(a,b),found=lands.map(land=>land.heights(...at(a,b)));
      const top=max(relief ? -Infinity : known,...found.map(([own])=>own)),crown=max(...found.map(([,wide])=>wide));
      const own=top>-Infinity ? lerp(known,top,counts(abs(top-known))) : known;
      return own+max(0,crown-own)*counts(crown-known)*smoothstep(inland,0,reach.merge);
    };
    const {mean,lowest,front:stands}=landCrest({rise:[up.y,up.z],shore,seat,halfWidth,halfHeight,ceiling:pass.farMm,ground,height},crest);
    uniforms.slope.value.set(up.y,up.z,shore*up.y+min(mean-depth,lowest-.4*depth),seat);
    uniforms.form.value.set(depth,cap,wave,vault);
    uniforms.bed.value.set(beds,stones,course,wet);
    colors.forEach((hex,i)=>uniforms.colors.value[i].set(...raw(hex)));
    return front=stands;
  }
  return {mesh,lip,update};
}
