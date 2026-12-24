import * as THREE from 'three';
import { displayWindow } from '../../web-dashboard/hologram/eye.js';
import { layers, ownMaterial } from '../../web-dashboard/hologram/worlds/crossing.js';
import { floorLayer, marginInset, windowOpening } from '../../web-dashboard/hologram/projection.js';
import { frontEdge } from './front-edge.js';
import { nearAir } from './near-air.js';
import { smallStorm, smallStormOver } from './volume.js';
import { addsCover } from '../../web-dashboard/hologram/worlds/squall-volume.js';
import { ruled } from '../../web-dashboard/hologram/depth-grid.js';
import { roleOf } from '../../web-dashboard/hologram/looks.js';

const divisions=14;
const sections=4;
const bevelStart=.65;
const bevelEnd=7.5;
const slope=17;
const crown=2.4;
const hold=2000;
const sill=-40;
const stacking=.0001;
const lipDepth=7;
const proud=1;
const fade={folded:.36,window:.62,shelf:.42,solid:.0625};
const apron={reach:9.4,shoulder:26};
const wallLayer=3;
const footing={line:11,near:-4,far:-40,dusk:5,post:15,top:26,lean:.3,swells:[1.3,.9],waves:[[.29,.155],[.53,-.51]]};
const always=-1e4;
const lampCount=8;
const border=[0,bevelStart,1.1,1.6,2,2.7,3.4,4.2,5,6,bevelEnd,90];
const post=[...border.slice(0,-1),9,10.5,12,14,90];

export function readingWidthMm({widthMm,reference}) {
  return reference==='margin'?widthMm*(1-2*marginInset):widthMm;
}

const tint={
  skyline:[.23,.43,.72],heat:[.14,.36,.65],columns:[.86,.45,.16],stack:[1.,.49,.22],
  beams:[.32,.57,.7],ribbon:[.52,.76,1],deck:[1,.32,.065],ring:[.27,.64,.65],
};
const frameInset=(half,back,floor,port)=>[Math.min(port?3.2:7.2,half*.132),Math.min(port?3.3:6,back*.106),Math.min(port?2.25:8,floor*.12)];
const dotRadius=.11;
const looks=new Map([
  ['rim',{kept:true,gain:7,stroke:.17,brass:true,columns:0,inset:(half,back,floor)=>frameInset(half,back,floor,false)}],
  ['lattice',{kept:false,gain:1,stroke:0,brass:true,columns:16,inset:(half,back,floor)=>frameInset(half,back,floor,false)}],
  ['margin',{kept:true,gain:0,stroke:0,brass:false,columns:0,inset:half=>Array(3).fill(2*half*marginInset)}],
]);

const stageVertex=(uniforms,bevel,place,settle,mitred='',uneven='')=>`
  uniform vec4 ${uniforms};
  uniform vec2 aacProjectionOffset;
  attribute vec2 arc;
  varying vec2 point;
  varying float rimDistance,incidence;
  void main() {
    float d=position.z;
    point=position.xy*(rim.xz-rim.w)+arc*(rim.w+d)+vec2(0.,rim.y);
    if(abs(position.y)>1.1) point=vec2(position.x*(rim.x+arc.x),position.y*.5*d);${place}
    vec2 clip=vec2(point.x/panel.x,2.*(point.y-panel.y)/(panel.z-panel.y)-1.);
    float extent=-viewMatrix[3].z;
    vec2 delta=-viewMatrix[3].xy-point;
    incidence=dot(arc,delta)*inversesqrt(extent*extent+dot(delta,delta));
    float lift=panel.w${uneven}+${bevel}${slope}.0*(clamp(d,${bevelStart},${bevelEnd})-${bevelStart});${mitred}
    float rise=extent*lift/(extent+lift);
    if(abs(position.y)>1.1) rise=-.05;
    vec4 plane=projectionMatrix*vec4(0.,0.,rise-extent,1.);
    gl_Position=vec4(clip+aacProjectionOffset,plane.z/plane.w,1.);
    rimDistance=abs(position.y)>1.1?1.75-d:d;${settle}
  }
`;

const wallFoot=(deep='')=>`float sunk=${lipDepth}.${deep};
      vec2 seat=vec2(-panel.x*projectionMatrix[2][0],.5*(panel.y+panel.z-(panel.z-panel.y)*projectionMatrix[2][1]));
      vec2 reach=max(vec2(0.),arc*(point-seat));
      d=-(reach.x+reach.y)*sunk/(sunk+panel.x*projectionMatrix[0][0]);`;
const referencePlace=`
    bool atFold=abs(position.y)<1.;
    vec4 section;
    if(atFold) {
      section=mitre[int((.5+position.y)*${sections}.)];
      point.x+=(point.x+viewMatrix[3].x)*section.y;
      point.y=section.x;
    }
    if(look.y==0. && d==0.) {
      ${wallFoot('*(atFold ? section.z : 1.)')}
      point+=arc*d;
    }
    vec2 cell=arc*look.z,offset=position.xy*${dotRadius}*look.z;
    if(look.y>0. && d<0.) point=cell+offset;
    point.y=max(point.y,foot);`;
const referenceMitre=`
    if(atFold) lift=section.z*lift+section.w;`;
const referenceSettle=`
    if(ground!=vec4(0.)) {
      vec3 up=mat3(viewMatrix)*ground.xyz;
      vec3 ray=vec3((clip+projectionMatrix[2].xy)/vec2(projectionMatrix[0][0],projectionMatrix[1][1]),-1.);
      gl_Position.z=min(1.,projectionMatrix[3][2]*dot(up,ray)/(ground.w+dot(up,viewMatrix[3].xyz))-projectionMatrix[2][2]);
    }
    gl_Position.z=mix(gl_Position.z,gl_Position.w,depthShift);
    if(look.y==0. && abs(position.y)>1.1) gl_Position=vec4(2.,2.,2.,1.);
    if(look.y>0. && d<0.) {
      vec2 q=abs(cell-vec2(0.,rim.y))-rim.xz+rim.w;
      if(length(max(q,0.))+min(max(q.x,q.y),0.)-rim.w>-${dotRadius}*look.z-.5) gl_Position=vec4(2.,2.,2.,1.);
      point=offset;
    }`;
const dotInk=`
    if(d<0.) {
      float radius=${dotRadius}*look.z,r=length(point);
      if(r>radius) discard;
      gl_FragColor=vec4(mix(vec3(.62,.78,.92),vec3(.012,.016,.022),smoothstep(.55*radius-pixel.x,.55*radius+pixel.x,r)),1.);
      return;
    }`;
const duskInk=`
    float dark=smoothstep(mix(dusk.z,dusk.x,smoothstep(0.,7.,d)),dusk.y,point.y);
    gl_FragColor=vec4(ink*smoothstep(.7,1.,dark),opacity*dark);`;
const stageFragment=(uniforms,inner,gain,stroke)=>`
  uniform vec2 grid;
  uniform vec4 ${uniforms};
  varying vec2 point;
  varying float rimDistance,incidence;
  float etch(vec2 p,vec2 pixel) {
    vec2 h=abs(fract(p+.5)-.5)/pixel;
    float d=grid.y>1.5?length(h)*.47:min(h.x,h.y);
    return 1.-smoothstep(.26,.87,d);
  }
  void main() {
    float d=rimDistance;
    float edge=max(.032,fwidth(d));
    vec2 pixel=max(fwidth(point),vec2(.001));${inner}
    float glint=.5+.5*sin(.067*point.x+.035*point.y+1.27*incidence);
    float grain=sin(dot(point,vec2(26.3,-21.8)));
    vec3 light=bounce.rgb;
    if(bounce.w>0.) {
      vec2 r=point-beam.xy,axis=beam.zw-beam.xy;
      float s=clamp(dot(r,axis)/max(.001,dot(axis,axis)),0.,1.);
      vec2 offset=r-axis*s;
      float lamp=bounce.w*exp(-dot(offset,offset)*.019)*smoothstep(0.,.65,s);
      light+=vec3(.99,.87,.63)*(lamp*3.4);
    }
    vec3 gold=mix(vec3(.25,.104,.034),vec3(.81,.47,.17),glint*glint)+light*vec3(.24,.15,.075);
    float top=.29+.12*incidence;
    float lip=1.-smoothstep(.034,.107+edge,abs(d-top));
    float wire=1.-smoothstep(.013,.048+edge,abs(d-1.09));
    float facet=1.-smoothstep(.03,.25+edge,abs(d-.39));
    vec3 ink=vec3(.018,.025,.035)*exp(-d*.68);
    ink+=gold*(lip*.78+.31*wire+.18*facet+.15*exp(-4.*d)+.028*exp(-.49*d))*(.985+.015*grain);
    ink+=light*(.096*exp(-.48*d)+.215*exp(-10.*abs(d-.73+.1*incidence))*(.37+.63*glint));
    ink*=.64+.36*smoothstep(.026,.16,abs(d-.59));
    if (grid.y>.5) {
      vec2 uv=point/grid.x;
      ink+=${gain}vec3(.023,.044,.061)*(.53*etch(uv,${stroke}/grid.x)+.75*etch(uv*.25,${stroke}/(grid.x*4.)))*smoothstep(1.,1.6,d);
    }
    float fold=1.-smoothstep(.025,.06+pixel.y,abs(point.y));
    ink+=vec3(.11,.40,.57)*fold*.24;
    gl_FragColor=vec4(ink*(1.-smoothstep(2.5,7.,d)),1.);
  }
`;

const vertexShader=stageVertex('panel,rim','','','');
const fragmentShader=stageFragment('bounce,beam','','','pixel');
const borderVertex=(more='',settle='')=>stageVertex(`panel,rim,look,mitre[${sections+1}],ground,swell; uniform float depthShift,foot,lean${more}`,'look.y*',referencePlace,referenceSettle+settle,referenceMitre,`+${footing.swells[0]}*sin(swell.x*point.x+swell.y)+${footing.swells[1]}*sin(swell.z*point.x+swell.w)+lean*max(0.,point.y-${footing.line}.)`);
const referenceVertex=borderVertex();
const bodyVertex=borderVertex('; uniform mat4 sight; varying vec3 entry',`
    entry=(sight*vec4((clip+projectionMatrix[2].xy)/vec2(projectionMatrix[0][0],projectionMatrix[1][1])*extent,-extent,1.)).xyz;`);
const atItsFront=(fragmentShader,entersAt)=>`${fragmentShader.replace('void main()','void body()')}
  uniform mat4 projectionMatrix;
  uniform vec3 viewer;${entersAt}
  void main() {
    body();
    float reach=max(1e-4,entersAt(viewer,entry-viewer));
    gl_FragDepth=min(gl_FragCoord.z,.5-.5*projectionMatrix[2][2]-.5*projectionMatrix[3][2]/(viewMatrix[3].z*reach));
  }
`;
const etchedFragment=stageFragment('bounce,beam,look',dotInk,'look.x*','max(pixel,vec2(look.w))');
const lampLight=`
  void lampLight(vec2 at,float proud,out vec3 shine,out vec3 graze) {
    shine=graze=vec3(0.);
    for(int i=0;i<${lampCount};i++) {
      vec3 away=lamps[2*i].xyz-vec3(at,proud);
      float near=1./(dot(away,away)+196.);
      vec3 light=lamps[2*i+1].rgb*(2500.*near);
      shine+=light*(max(0.,away.z)*sqrt(near));
      graze+=light;
    }
  }`;
const frameInk=`${lampLight}
  vec3 frameInk(vec2 point,float d) {
    float edge=max(.032,fwidth(d));
    vec3 glow=bounce.rgb;
    float arris=1.-smoothstep(.05,.13+edge,abs(d-.12));
    float face=1.-smoothstep(.12,.12+edge,d);
    float spill=1.-smoothstep(0.,3.6,d);
    vec3 shine,graze;
    lampLight(point,0.,shine,graze);
    vec3 board=vec3(.0032,.0036,.0042)+(vec3(.009,.0096,.0108)+glow*.011)*spill*spill+shine*.1;
    vec3 wall=vec3(.012,.013,.015)+glow*(.02+.075*smoothstep(0.,.9,-d))+graze*.05;
    vec3 ink=mix(board,wall,face)+(vec3(.075,.079,.084)+glow*.05+graze*.16)*arris;
    return ink;
  }`;
const lighting=`vec4 bounce,lamps[${2*lampCount}]`;
const borderFragment=(uniforms,finish)=>`
  uniform ${lighting}; uniform ${uniforms};
  varying vec2 point;
  varying float rimDistance;
  ${frameInk}
  void main() {
    float d=rimDistance;
    vec3 ink=frameInk(point,d);${finish}
  }
`;
const darkFragment=borderFragment('float opacity; uniform vec3 dusk',duskInk);
const fadeVertex=`
  uniform vec4 panel,rim;
  uniform vec3 ends;
  uniform float softness;
  varying float cover,strength;
  void main() {
    float inset=softness*(panel.x-rim.x)*position.z;
    float end=position.y>0. ? ends.y : ends.x;
    vec2 reach=vec2(inset/panel.x,2.*inset*end/(panel.z-panel.y));
    gl_Position=vec4(position.xy*(1.-reach),0.,1.);
    cover=1.+${fade.solid}-position.z;
    strength=position.y>0. ? max(1.,panel.z/${footing.top}.) : ends.z;
  }
`;
const fadeFragment=`
  varying float cover,strength;
  void main() { gl_FragColor=vec4(0.,0.,0.,smoothstep(0.,1.,cover)*clamp(strength,0.,1.)); }
`;

function rimFade() {
  const position=[],index=[],corners=[[-1,-1],[1,-1],[1,1],[-1,1]];
  for (const [i,[x,y]] of corners.entries()) {
    position.push(x,y,0,x,y,1);
    const a=2*i,b=2*((i+1)%4);
    index.push(a,b,b+1,b+1,a+1,a);
  }
  const g=new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  g.setIndex(index);
  return g;
}

function band(reaches) {
  const position=[],arc=[],index=[];
  function row(x,y,nx,ny,first=!position.length) {
    for (const [i,d] of reaches.entries()) {
      const v=position.length/3,b=v-reaches.length;
      position.push(x,y,d);
      arc.push(nx,ny);
      if (first||!i) continue;
      if (x<0 && Math.abs(y)<1) index.push(b-1,b,v-1,b,v,v-1);
      else index.push(b-1,b,v,v,v-1,b-1);
    }
  }
  function geometry() {
    const g=new THREE.BufferGeometry();
    g.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
    g.setAttribute('arc',new THREE.Float32BufferAttribute(arc,2));
    g.setIndex(index);
    return g;
  }
  return {position,arc,index,row,geometry};
}

function posts(arched) {
  const {row,geometry}=band(post),last=2*divisions+1;
  const pole=side=>{ for (let i=0;i<=sections;i++) row(side,side*(i/sections-.5),side,0); };
  pole(1);
  for (let step=0;step<=last;step++) {
    const left=step>divisions,angle=(Number(left)+(step-(left ? divisions+1 : 0))/divisions)*Math.PI*.5;
    if (arched || step===0 || step===last) row(left ? -1 : 1,1,Math.cos(angle),Math.sin(angle),!arched && left);
  }
  pole(-1);
  return geometry();
}

function bezel(columns=0,rows=0,curve=false) {
  const {position,arc,index,row,geometry}=band(border);
  const n=divisions;
  for (let step=0;step<=4*(n+1);step++) {
    const corner=Math.floor(step/(n+1))%4;
    const angle=(corner+step%(n+1)/n)*Math.PI*.5;
    const side=corner===0||corner===3?1:-1;
    if (curve && step>0 && step%(2*(n+1))===0) {
      for (let i=0;i<=sections;i++) row(side,side*(i/sections-.5),side,0);
    }
    row(side,corner<=1?1:-1,Math.cos(angle),Math.sin(angle));
  }
  for (const side of [-1,1]) for (const y of [-2,2]) for(const d of [0,1.75]) for(const x of [-1.4,1.9]) {
    const i=position.length/3;
    position.push(side,y,d);arc.push(x,0);
    if (d>0&&x>0) index.push(i-3,i-2,i,i,i-1,i-3);
  }
  for (let j=-rows;j<rows;j++) for (let i=0;i<columns;i++) {
    const v=position.length/3;
    for (const [x,y] of [[-1,-1],[1,-1],[-1,1],[1,1]]) {
      position.push(x,y,-1);
      arc.push(i-columns/2+.5,j+.5);
    }
    index.push(v,v+1,v+2,v+2,v+1,v+3);
  }
  const g=geometry();
  if (!columns) g.setDrawRange(0,index.length);
  return g;
}

function joint(pass,out,sign,rim,halfAngle,meanDepth) {
  const {arc,nearMm,camera,unitsPerMm}=pass;
  const view=camera.matrixWorldInverse.elements;
  const extent=-view[14]/unitsPerMm,lateral=-sign*view[13]/unitsPerMm;
  const edge=Math.min(rim.w,rim.z-rim.w+sign*rim.y);
  for (let i=0;i<=sections;i++) {
    const t=i/sections,j=4*(sign>0?i:sections-i);
    if (arc) {
      const angle=arc[1]*(1-t)/arc[0];
      const sin=Math.sin(angle),cos=Math.cos(angle);
      const along=nearMm-arc[3]+arc[1]-arc[0]*sin;
      const sag=arc[0]*(1-cos),shift=sag/(extent-sag);
      const normal=extent*cos+lateral*sin;
      const tangent=along*sin+sag*cos;
      const ratio=(1+shift)*(1-tangent/normal);
      out[j]=sign*(along+(along-lateral)*shift);
      out[j+1]=shift;
      const mitreScale=Math.cos(halfAngle-angle)/Math.cos(halfAngle);
      out[j+2]=extent*ratio*mitreScale/normal;
      out[j+3]=extent*(ratio-1)*unitsPerMm;
    } else {
      out[j]=sign*edge*t;
      out[j+1]=0;
      out[j+2]=THREE.MathUtils.lerp(extent/meanDepth,1,t);
      out[j+3]=0;
    }
  }
  return out;
}

function bevelLift(distance,height,brass) {
  return height+(brass?slope*(THREE.MathUtils.clamp(distance,bevelStart,bevelEnd)-bevelStart):0);
}

function paneCrown({glassDistance,unitsPerMm,camera},height) {
  if (!glassDistance) return height;
  const extent=-camera.matrixWorldInverse.elements[14];
  const {elements}=camera.projectionMatrix;
  const nearest=elements[14]/(elements[10]-1);
  const face=Math.max(nearest*1.02,glassDistance*glassDistance/(glassDistance+height*unitsPerMm));
  return extent*(extent-face)/face;
}

function jointDepth(pass,x,vertical,extent) {
  const {mitre,rim}=pass;
  let j=4;
  while (j<sections*4 && mitre[j]<vertical) j+=4;
  const t=(vertical-mitre[j-4])/(mitre[j]-mitre[j-4]);
  const lower=1+mitre[j-3],upper=1+mitre[j+1];
  const width=(1-t)*lower+t*upper;
  const horizontal=x*pass.halfWidthMm-(width-1)*pass.camera.matrixWorldInverse.elements[12];
  const distance=Math.abs(horizontal)/width-rim.x;
  if (distance<0) return Infinity;
  const lift=pass.crown*((1-t)*mitre[j-2]+t*mitre[j+2])+(1-t)*mitre[j-1]+t*mitre[j+3];
  return extent*extent/(extent+lift);
}

export function tabletop() {
  const wallJoint=new Float32Array(4*(sections+1)),floorJoint=new Float32Array(wallJoint.length);
  const panel=new THREE.Vector4(),rim=new THREE.Vector4(),grid=new THREE.Vector2(),style=new THREE.Vector4();
  const bounce=new THREE.Vector4(),beam=new THREE.Vector4(),start=new THREE.Vector3(),end=new THREE.Vector3();
  const a=new THREE.Vector3(),b=new THREE.Vector3(),across=new THREE.Vector3(),upward=new THREE.Vector3(),outward=new THREE.Vector3();
  const inverse=new THREE.Matrix4(),glass=new THREE.Matrix4(),lamps=new Float32Array(8*lampCount);
  const along=v=>panel.y+(panel.z-panel.y)*.5*(1+v);
  const mat=new THREE.ShaderMaterial({vertexShader,fragmentShader,side:THREE.DoubleSide,
    uniforms:{panel:{value:panel},rim:{value:rim},grid:{value:grid},bounce:{value:bounce},beam:{value:beam}}});
  const mesh=new THREE.Mesh(bezel(),mat);
  mesh.frustumCulled=false;
  mesh.name='Folded stage';
  mesh.userData.frames=true;
  mesh.renderOrder=-100;
  mesh.raycast=()=>{};
  mesh.visible=false;
  const mitre={value:wallJoint};
  const coat=(settings,uniforms)=>new THREE.ShaderMaterial({vertexShader:referenceVertex,fragmentShader:darkFragment,side:THREE.DoubleSide,...settings,
    uniforms:{...mat.uniforms,look:{value:style},mitre,lamps:{value:lamps},ground:{value:new THREE.Vector4(0,0,0,0)},depthShift:{value:0},opacity:{value:1},foot:{value:always},swell:{value:new THREE.Vector4(0,0,0,0)},lean:{value:0},dusk:{value:new THREE.Vector3(2*always,always,2*always)},...uniforms}});
  function sheet(name,order,settings,uniforms,shape=mesh.geometry) {
    const node=new THREE.Mesh(shape,coat(settings,uniforms));
    node.frustumCulled=false;
    node.name=name;
    node.userData.frames=true;
    node.renderOrder=order;
    node.raycast=()=>{};
    node.visible=false;
    return node;
  }
  const threshold=new THREE.Vector4(),base=new THREE.Vector4(),wallPanel=new THREE.Vector4(),swell=new THREE.Vector4(),ends=new THREE.Vector3(0,1,1);
  const foot={value:always},poles=posts(false),arch=posts(true);
  const standsAt={panel:{value:wallPanel},swell:{value:swell},lean:{value:footing.lean},depthShift:{value:0}};
  const reference=sheet('Glass reference',-100,{},{foot});
  const dark=reference.material,etched=coat({fragmentShader:etchedFragment},{foot});
  const gate=sheet('Glass opening',layers.opening,
    {transparent:true,blending:THREE.NoBlending,forceSinglePass:true,depthFunc:THREE.AlwaysDepth},{panel:{value:threshold},ground:{value:base},foot});
  const wall=sheet('Glass wall',layers.wall,
    {transparent:true,forceSinglePass:true,depthFunc:THREE.LessDepth,depthWrite:false},standsAt,poles);
  const dusk=sheet('Glass dusk',layers.dusk,
    {transparent:true,forceSinglePass:true,depthFunc:THREE.GreaterDepth,depthWrite:false},
    {...standsAt,dusk:{value:new THREE.Vector3(footing.dusk,footing.top,footing.post)}},poles);
  const edge=frontEdge({uniforms:{rim:{value:rim},panel:{value:panel},bounce:{value:bounce},lamps:{value:lamps}},names:lighting,frameInk,wallFoot}),{mesh:shoreline,lip}=edge;
  for (const strip of [shoreline,lip]) strip.traverse(({userData})=>{ userData.role='air'; });
  const airspace=sheet('Glass airspace',layers.airspace,
    {transparent:true,forceSinglePass:true,depthFunc:THREE.LessDepth},{panel:{value:threshold},opacity:{value:0}});
  const softening=sheet('Glass fade',layers.glass,
    {vertexShader:fadeVertex,fragmentShader:fadeFragment,transparent:true,forceSinglePass:true,depthTest:false,depthWrite:false},{ends:{value:ends},softness:{value:fade.folded}},rimFade());
  const overlays=[gate,wall,dusk,shoreline,lip,airspace,softening],air=nearAir(apron);
  const raised=new Map(),copies=[];
  let raisedRoot=null,raisedCount=0,raisedUpright=false,raisedGridded=false,covered=false,flowing=false,bufferHeight=0;
  let upper,topWidth,floorWidth,back,floor,gap,front;
  let curved=false,columns=0,rows=0,height=crown,opening=sill,standing=sill,whole=false,shownRig=null;
  function outline(curve,count,lines) {
    if (curve===curved && count===columns && lines===rows) return;
    if (reference.geometry!==mesh.geometry) reference.geometry.dispose();
    if (curve!==curved) {
      mesh.geometry.dispose();
      mesh.geometry=bezel(0,0,curve);
    }
    curved=curve;
    columns=count;
    rows=lines;
    reference.geometry=columns?bezel(columns,rows):mesh.geometry;
    for (const node of [gate,airspace]) node.geometry=mesh.geometry;
  }
  function lowestFilm(root) {
    let lowest=Infinity;
    root?.traverse(({material,renderOrder,userData:{floods}})=>{
      if (floods && material.transparent) lowest=Math.min(lowest,renderOrder);
    });
    return lowest;
  }
  const solid=({material,renderOrder})=>!!material?.depthWrite && !(material.transparent && renderOrder>=layers.opening);
  function raise(root,upright,gridded,settle) {
    const count=root?.children.length??0;
    if (root===raisedRoot && count===raisedCount && upright===raisedUpright && gridded===raisedGridded) return;
    raisedRoot=root;
    raisedCount=count;
    raisedUpright=upright;
    raisedGridded=gridded;
    settle?.();
    for (const [owner,state] of raised) Object.assign(owner,state);
    raised.clear();
    for (const copy of copies.splice(0)) {
      for (const material of copy.userData.own ?? []) material.dispose();
      copy.removeFromParent();
    }
    const film=upright ? lowestFilm(root) : Infinity;
    covered=flowing=false;
    const pierced=[];
    root?.traverse(node=>{
      const {material,renderOrder,userData:{crosses,covers,floods,pierces,wades,roams,billows,beneath}}=node,level=upright && roams ? (roams==='air' ? layers.roaming : layers.passing) : layers.crossing;
      if (!crosses && !(gridded && beneath) && material?.transparent && material.depthTest && renderOrder<layers.opening && (billows || renderOrder>=film)) {
        flowing||=upright;
        raised.set(node,{renderOrder});
        node.renderOrder=layers.growth+renderOrder*stacking;
        return;
      }
      if (covers && !upright) covered=true;
      const runsOut=upright && (covers || floods);
      if (runsOut) {
        flowing=true;
        copyOver(node,material.transparent ? layers.growth+renderOrder*stacking : layers.ground);
      } else if (upright && !crosses && solid(node)) copyOver(node,roams || material.transparent ? level : layers.standing);
      if (pierces) pierced.push(node);
      if (!crosses || runsOut) return;
      if (wades) return copyOver(node,level);
      const {transparent,blending,forceSinglePass}=raised.get(material)??material;
      raised.set(node,{renderOrder}).set(material,{transparent,blending,forceSinglePass});
      if (!transparent) Object.assign(material,{transparent:true,blending:THREE.NoBlending,forceSinglePass:true});
      node.renderOrder=transparent ? Math.max(renderOrder,level) : level;
    });
    for (const node of pierced) {
      bodyOver(node,upright);
      if (covered) sortOver(node);
    }
  }
  function twin(node,material) {
    const {geometry,isInstancedMesh,instanceMatrix,instanceColor}=node;
    const copy=isInstancedMesh ? new THREE.InstancedMesh(geometry,material,0) : new THREE.Mesh(geometry,material);
    if (isInstancedMesh) Object.defineProperty(Object.assign(copy,{instanceMatrix,instanceColor}),'count',{get:()=>node.count});
    Object.defineProperty(copy.layers,'mask',{get:()=>node.layers.mask & 1});
    copy.userData.twin=true;
    return copy;
  }
  function copyOver(node,order) {
    const copy=twin(node,ownMaterial(node.material));
    copy.userData.own=[copy.material];
    const {transparent,blending}=node.material;
    Object.assign(copy.material,{transparent:true,blending:transparent ? blending : THREE.NoBlending,forceSinglePass:true,depthFunc:THREE.LessDepth});
    copy.frustumCulled=false;
    copy.name=node.name+' over the border';
    copy.renderOrder=order;
    copy.onBeforeRender=node.onBeforeRender;
    copy.raycast=()=>{};
    attach(node,copy);
  }
  function bodyOver(node,upright) {
    const {material:{uniforms},userData:{pierces,entersAt}}=node,sight=new THREE.Matrix4(),{follow,...small}=smallStormOver();
    const stands={vertexShader:bodyVertex,transparent:true,forceSinglePass:true,depthFunc:THREE.LessDepth,depthWrite:false,...addsCover};
    const placed={...standsAt,sight:{value:sight},viewer:uniforms.eye},placing=shader=>upright ? atItsFront(shader,entersAt) : shader;
    const copy=sheet(node.name+' over the border',layers.body,{...stands,fragmentShader:placing(pierces)},{...uniforms,...placed});
    const marched=copy.material,enlarged=coat({...stands,...small,fragmentShader:placing(small.fragmentShader)},{...placed,...small.uniforms});
    copy.userData.own=[marched,enlarged];
    Object.defineProperty(copy,'material',{get:()=>smallStorm.drawn ? enlarged : marched});
    Object.defineProperty(copy,'geometry',{get:()=>covered ? arch : gate.geometry});
    copy.visible=true;
    if (covered) copy.layers.set(wallLayer);
    copy.onBeforeRender=(renderer,scene,camera)=>{
      dress(camera);
      sight.copy(node.matrixWorld).invert().multiply(camera.matrixWorld);
      if (smallStorm.drawn) follow(renderer,bufferHeight);
    };
    attach(node,copy);
  }
  function sortOver(node) {
    const copy=new THREE.Mesh(node.geometry,node.material);
    const {name,frustumCulled,onBeforeRender}=node;
    Object.assign(copy,{name,frustumCulled,onBeforeRender,renderOrder:layers.volume,raycast(){}});
    copy.layers.set(floorLayer);
    raised.set(node.layers,{mask:node.layers.mask});
    node.layers.set(wallLayer);
    attach(node,copy);
  }
  function attach(node,copy) {
    copy.userData.role=roleOf(node);
    copies.push(copy);
    node.add(copy);
    copy.updateWorldMatrix(false,false);
  }
  function stand({root,phase}) {
    if (phase?.ground===undefined) return base.set(0,0,0,1);
    a.setFromMatrixColumn(root.matrixWorld,1).normalize();
    b.set(0,phase.ground,0).applyMatrix4(root.matrixWorld);
    base.set(a.x,a.y,a.z,a.dot(b));
  }
  function plant({root},{camera,unitsPerMm},{seat,angle,eyeY,eyeZ}) {
    const tilt=THREE.MathUtils.degToRad(angle-90),c=Math.cos(tilt),s=Math.sin(tilt);
    const y=seat?.y??eyeY,z=seat?.z??eyeZ,along=y*c-z*s,away=y*s+z*c;
    camera.matrixWorld.extractBasis(across,upward,outward);
    a.setFromMatrixColumn(root.matrixWorld,1).normalize();
    const level=a.dot(b.setFromMatrixPosition(root.matrixWorld)),rise=a.dot(upward),out=a.dot(outward);
    const reach=(level-rise*along-out*away)/(rise*(footing.line-along)-out*away);
    const depth=THREE.MathUtils.clamp(reach>1 ? away*(1-reach) : footing.near,footing.far,footing.near);
    const view=camera.matrixWorldInverse.elements,extent=-view[14],spread=1-depth/extent;
    standing=extent*depth/(extent-depth);
    inverse.copy(root.matrixWorld).invert();
    b.copy(upward).multiplyScalar((level-out*depth)/rise).addScaledVector(outward,depth).addScaledVector(across,view[12]*(spread-1));
    a.copy(b).addScaledVector(across,spread*unitsPerMm).applyMatrix4(inverse).sub(b.applyMatrix4(inverse));
    standsAt.lean.value=footing.lean*unitsPerMm;
    const [[x1,z1],[x2,z2]]=footing.waves;
    swell.set(x1*a.x+z1*a.z,x1*b.x+z1*b.z,x2*a.x+z2*a.z,x2*b.x+z2*b.z);
  }
  function dress(camera) {
    if (camera===upper) panel.set(topWidth,gap,back,height);
    else panel.set(floorWidth,-floor,-front,height);
    mitre.value=camera===upper?wallJoint:floorJoint;
    threshold.copy(panel).setW(opening);
    wallPanel.copy(panel).setW(standing);
    foot.value=covered ? footing.top : always;
    ends.set(whole ? fade.shelf : Number(camera!==upper),Number(whole || camera===upper),Number(!covered));
    if (whole) base.set(0,0,0,0);
    else if (gate.visible) stand(shownRig);
    if (bounce.w>0) {
      a.copy(start).project(camera);
      b.copy(end).project(camera);
      beam.set(a.x*panel.x,along(a.y),b.x*panel.x,along(b.y));
    }
  }
  for (const node of [mesh,reference,...overlays,...shoreline.children]) node.onBeforeRender=(_,scene,camera)=>dress(camera);
  function frameDepth(pass,x,y,brass=true) {
    const {rim,nearMm,farMm,halfWidthMm}=pass;
    const vertical=pass.y>0?nearMm+(farMm-nearMm)*(y+1)*.5:-farMm+(farMm-nearMm)*(y+1)*.5;
    const extent=-pass.camera.matrixWorldInverse.elements[14];
    if (pass.mitre && (pass.y>0?vertical<pass.mitre[4*sections]:vertical>pass.mitre[0])) return jointDepth(pass,x,vertical,extent);
    const dx=Math.abs(x)*halfWidthMm-rim.x+rim.w;
    const dy=Math.abs(vertical-rim.y)-rim.z+rim.w;
    let distance=Math.max(dx,dy);
    if(dx>0 && dy>0) {
      const step=Math.PI/(2*divisions);
      const angle=(Math.floor(Math.atan2(dy,dx)/step)+.5)*step;
      distance=(dx*Math.cos(angle)+dy*Math.sin(angle))/Math.cos(.5*step);
    }
    if(distance<rim.w) return brass && dx>=rim.w-1.4 && Math.abs(vertical)<=1.75 ? extent+.05 : Infinity;
    const lift=bevelLift(distance-rim.w,pass.crown,brass);
    return extent*extent/(extent+lift);
  }
  const marginDepth=(pass,x,y)=>frameDepth(pass,x,y,false);
  function illuminate(phase,kind) {
    const sky=tint[kind]??tint.skyline;
    bounce.set(sky[0],sky[1],sky[2],0);
    beam.set(0,0,0,0);
    if(phase?.beam) {
      const shaft=phase.beam,light=shaft.material.uniforms;
      bounce.lerp(day,light.daylight.value);
      bounce.x+=.65*light.twilight.value;
      if(shaft.visible) {
        bounce.w=light.intensity.value*(1-light.daylight.value);
        start.setFromMatrixPosition(shaft.matrixWorld);
        end.set(52,0,0).applyMatrix4(shaft.matrixWorld);
      }
    } else if(phase?.eruption) {
      const {flash,flare,reveal}=phase.eruption;
      bounce.x+=(.28+.48*flare.value)*reveal.value;
      bounce.y+=.11*flare.value;
      bounce.addScaledVector(charge,flash.value);
    }
  }
  function shine(sources=[]) {
    inverse.copy(glass).invert();
    for (const [i,{node,color,level}] of sources.slice(0,lampCount).entries()) {
      a.setFromMatrixPosition(node.matrixWorld).applyMatrix4(inverse);
      lamps.set([a.x,a.y,a.z,0,color[0]*level,color[1]*level,color[2]*level,0],8*i);
    }
  }
  function plane({camera,glassDistance,unitsPerMm}) {
    const {elements}=camera.projectionMatrix;
    a.set(elements[8]*glassDistance/elements[0],elements[9]*glassDistance/elements[5],-glassDistance).applyMatrix4(camera.matrixWorld);
    return glass.compose(a,camera.quaternion,b.setScalar(unitsPerMm));
  }
  const day=new THREE.Vector4(.75,.87,.97,0),charge=new THREE.Vector4(.63,.87,1.5,0);
  function update(scene,passes,config,size,rig,detail,spread,settle) {
    ({bufferHeight}=size);
    const look=looks.get(config.reference);
    const leave=Math.max(detail,spread);
    const pane=displayWindow(config)&&passes.length===1&&look&&!look.brass?passes[0]:null;
    const shown=!!rig&&!!config.tabletop&&(passes.length===2||!!pane);
    mesh.visible=shown&&!look&&leave<1;
    reference.visible=shown&&!!look;
    for (const node of overlays) node.visible=reference.visible&&!look.brass;
    for (const node of air.meshes) node.visible=false;
    shownRig=rig;
    raise(gate.visible?rig.root:null,!!pane,ruled(config),settle);
    wall.visible&&=covered;
    dusk.visible&&=covered;
    lip.visible=shoreline.visible&&=flowing;
    for (const node of [reference,...overlays]) node.layers.set(covered ? wallLayer : 0);
    if (covered) {
      passes[0].camera.layers.enable(wallLayer);
      plant(rig,passes[0],config);
    }
    const surface=look?reference:mesh;
    const brass=look?.brass??true;
    reference.material=brass?etched:dark;
    height=brass?crown:hold;
    whole=!!pane;
    softening.material.uniforms.softness.value=whole?fade.window:fade.folded;
    for (const pass of passes) {
      pass.frameDepth=surface.visible?(brass?frameDepth:marginDepth):null;
      pass.rim=rim;
      pass.crown=opening=brass?crown:paneCrown(pass,whole?0:sill);
      pass.mitre=null;
    }
    if (!surface.visible) return;
    if (covered) passes[1].frameDepth=null;
    if (!surface.parent) scene.add(surface,...air.meshes);
    if (gate.visible && !gate.parent) scene.add(...overlays);
    for (const {material} of [gate,wall,airspace]) material.uniforms.depthShift.value=rig.phase?.depthShift??0;
    illuminate(rig.phase,rig.kind);
    lamps.fill(0);
    const half=config.widthMm/2;
    if (pane) {
      const {halfWidth,halfHeight}=windowOpening(config);
      upper=undefined;
      height=paneCrown(pane,hold);
      standing=paneCrown(pane,proud);
      standsAt.lean.value=0;
      swell.set(0,0,0,0);
      floorWidth=pane.halfWidthMm;
      floor=pane.farMm;
      front=pane.nearMm;
      rim.set(halfWidth,0,halfHeight,Math.min(6,half*.11));
      grid.set(config.widthMm/26,0);
      style.set(0,0,0,0);
      outline(false,0,0);
      plane(pane);
      const shelf=flowing ? edge.update(pane,glass,rig) : null;
      air.update(pane,glass,rig,rim,flowing ? pane.shore : always,1-spread,shelf);
      shine(rig.phase?.lamps);
      return;
    }
    upper=passes[0].camera;
    topWidth=passes[0].halfWidthMm ?? half;
    floorWidth=passes[1].halfWidthMm ?? half;
    back=passes[0].farMm ?? config.heightMm*config.hinge;
    floor=passes[1].farMm ?? config.heightMm-back;
    gap=passes[0].nearMm ?? (config.stripMm||0)/2;
    front=passes[1].nearMm ?? gap;
    const [side,inner,outer]=look?look.inset(half,back,floor):frameInset(half,back,floor,rig.kind==='beams');
    const top=back-inner;
    const bottom=floor-outer;
    const expand=look?.kept?0:leave*22;
    rim.set(half-side+expand,(top-bottom)/2,(top+bottom)/2+expand,Math.min(6,half*.11));
    if (!brass) {
      const meanDepth=-(upper.matrixWorldInverse.elements[14]+passes[1].camera.matrixWorldInverse.elements[14])*.5/passes[0].unitsPerMm;
      const halfAngle=(upper.rotation.x-passes[1].camera.rotation.x)*.5;
      passes[0].mitre=joint(passes[0],wallJoint,1,rim,halfAngle,meanDepth);
      passes[1].mitre=joint(passes[1],floorJoint,-1,rim,halfAngle,meanDepth);
    }
    const etching=config.grid==='off'?0:config.grid==='dots'?2:1;
    if (!look) {
      outline(false,0,0);
      grid.set(24*config.widthMm/size.width,etching);
      return;
    }
    grid.set(config.widthMm/26,look.gain?etching:0);
    const pitch=look.columns&&config.widthMm/look.columns;
    style.set(look.gain,Number(brass),pitch,look.stroke);
    outline(!brass,look.columns,pitch&&Math.ceil(Math.max(back,floor)/pitch));
  }
  return {mesh,reference,finishes:[dark,etched],overlays,foreground:air.meshes,raise,update};
}
