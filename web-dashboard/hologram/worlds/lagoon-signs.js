import { faceWindow, prepareLayout, windowBand } from './scene-view.js';
import { signFade } from './sign-fade.js';
import { glassAt, legible, lettersOf } from './lettering.js';
import { readingText } from '../guides.js';
import * as THREE from 'three';

const amount=(item,unit)=>readingText(item.text+(unit==='tokens'?' tokens':''),item);

export function centralSigns(current,unit,print) {
  print(current.share,17.6,3.87,.03,{size:.96,weight:755});
  print(current.label,20.8,2.2,2.97,{size:.94,weight:700});
  print(amount(current,unit),16.2,1.83,-2.72,
    {size:.91,color:'#e2fcff',weight:620});
}

export function outerSigns(item,base,print) {
  const color='#'+base.clone().lerp(new THREE.Color(0xffffff),.61).getHexString();
  const share=readingText(item.share,item);
  const width=Math.min(17.8,Math.max(9.1,item.label.length*1.33+1.2,share.length*1.84+1));
  print(item.label,width,2.39,1.34,{size:.9,weight:680});
  print(share,width,2.84,-1.19,{size:.94,weight:740,color});
  return width;
}

export function otherSectors(arcs,current) {
  return arcs.filter(s=>s.lane===0 && s.item!==current && s.item.share && s.width>=.68)
    .sort((a,b)=>b.width-a.width).slice(0,2);
}

export function singleSign(item) {
  const text=readingText(item.text,item);
  return [text,Math.min(17,Math.max(6,text.length*1.31+1)),2.78,{size:.85,shadow:true,fit:true}];
}

export const calloutMargin=1.1;
const rimSlide=.02,spacing=.48;

export function signFrame(normal,right,up,orbit) {
  right.set(normal.z,0,-normal.x).normalize();
  up.crossVectors(normal,right);
  return orbit.set(29.2,Math.max(13.1,normal.y*21.7+3.8));
}

const nearness=(a,b)=>Math.max(Math.abs(a.x-b.x)/(a.z+b.z+spacing),Math.abs(a.y-b.y)/(a.w+b.w+spacing));

export function separate(a,b) {
  const need=nearness(a,b);
  if (need && need<1) {
    const dx=a.x-b.x,dy=a.y-b.y,gap=.5/need-.5;
    a.x+=dx*gap;
    b.x-=dx*gap;
    a.y+=dy*gap;
    b.y-=dy*gap;
  }
}

function clearOf(placed,plate,{x:low,y:high}) {
  plate.x=THREE.MathUtils.clamp(plate.x,low,high);
  const need=nearness(plate,placed),dy=plate.y-placed.y,outward=Math.sign(plate.y) || 1;
  if (need>=1) return;
  const x=placed.x+(plate.x-placed.x)/need;
  if (dy*outward>=0 && x>=low && x<=high) {
    plate.x=x;
    plate.y=placed.y+dy/need;
  } else plate.y=placed.y+outward*(placed.w+plate.w+spacing);
}

export function lagoonSigns(kit,arcs) {
  const {exhibit,selected}=kit;
  const current=exhibit.items.find(item=>item.id===selected);
  if (!current) return;
  if (!current.share) {
    const sign=singleSign(current),[text,width,height,{size}]=sign,letters=lettersOf(text,width,height,size,'shadow');
    const caption=kit.label(...sign);
    caption.position.y=4.5;
    caption.rotation.x=-.74;
    caption.material.side=THREE.DoubleSide;
    kit.root.add(caption);
    kit.pick(caption,current);
    const sight=new THREE.Vector3();
    kit.prepareView(eye=>{
      if (!faceWindow(kit,caption)) caption.lookAt(sight.copy(eye).applyMatrix4(kit.root.matrixWorld));
      caption.scale.setScalar(legible(kit,caption.position,letters));
    });
    return;
  }
  const labels=[],groups=[];
  function print(card,item,text,width,height,y,options) {
    const label=kit.label(text,width,height,{color:'#ffffff',fit:true,...options});
    label.position.set(0,y,.02);
    label.material.depthTest=false;
    label.material.depthWrite=false;
    label.material.side=THREE.DoubleSide;
    label.material.forceSinglePass=true;
    label.renderOrder=49;
    label.userData.light=label.userData.overlay=true;
    kit.pick(label,item);
    labels.push(label);
    card.userData.letters=Math.min(card.userData.letters ?? Infinity,lettersOf(text,width,height,options.size));
    card.add(label);
  }
  const face=new THREE.Group();
  face.name='Lagoon readout';
  face.position.y=2.65;
  kit.root.add(face);
  centralSigns(current,exhibit.unit,print.bind(null,face,current));
  const active=arcs.find(arc=>arc.item===current);
  const halfWidth=Math.min(10.75,Math.max(6.45,current.label.length*.68,current.share.length*1.22,
    amount(current,exhibit.unit).length*.47));
  const others=otherSectors(arcs,current);
  for (const arc of others) {
    const card=new THREE.Group();
    card.name='Model share';
    const item=arc.item;
    const width=outerSigns(item,arc.color,print.bind(null,card,item));
    groups.push({card,arc,width,angle:arc.start+arc.width*.5,settle:signFade(kit.phase),share:1,room:new THREE.Vector2()});
    kit.root.add(card);
  }
  const guides=callouts(kit,active,others),[centre]=guides.panels;
  groups.forEach((group,i)=>{ group.plate=guides.panels[i+1]; });
  const inwards=[...groups];
  const layout={
    angles:groups.map(group=>group.angle),face:face.position,faceScale:new THREE.Vector2(),
    cardScales:groups.map(()=>new THREE.Vector2()),extents:new Array(2+2*groups.length).fill(0),
    frame:signFrame,separate,margin:calloutMargin,
    measure(folded) {
      layout.faceScale.set(folded ? 1.29 : 1,folded ? .97 : 1);
      layout.extents[0]=halfWidth*layout.faceScale.x;
      layout.extents[1]=4.42*layout.faceScale.y;
      groups.forEach(({width},i)=>{
        const scale=layout.cardScales[i].set(folded ? Math.min(1.18,17.8/width) : 1,folded ? .94 : 1);
        layout.extents[2+2*i]=width*scale.x*.5+.29;
        layout.extents[3+2*i]=2.99*scale.y;
      });
      return layout.extents;
    },
  };
  kit.phase.signLayout=layout;
  const inverse=new THREE.Matrix4();
  function hitPanel(card,item,panel) {
    card.userData.overlay=true;
    card.pickInputs=[panel];
    kit.pick(card,item);
    card.raycast=({ray,near,far},hits)=>{
      if (!guides.mesh.visible || !card.visible || panel.z<=0) return;
      const local=ray.clone().applyMatrix4(inverse.copy(guides.mesh.matrixWorld).invert());
      if (!local.direction.z) return;
      const t=-local.origin.z/local.direction.z;
      if (t<0) return;
      const hit=local.at(t,new THREE.Vector3());
      const x=Math.max(0,Math.abs(hit.x-panel.x)-panel.z+.77);
      const y=Math.max(0,Math.abs(hit.y-panel.y)-panel.w+.77);
      if (x*x+y*y>.77*.77) return;
      hit.applyMatrix4(guides.mesh.matrixWorld);
      const distance=hit.distanceTo(ray.origin);
      if (distance>=near && distance<=far) hits.push({object:card,point:hit,distance});
    };
  }
  hitPanel(face,current,guides.panels[0]);
  groups.forEach(({card,arc},i)=>hitPanel(card,arc.item,guides.panels[i+1]));
  const normal=new THREE.Vector3(),right=new THREE.Vector3(),up=new THREE.Vector3(),orientation=new THREE.Matrix4();
  const point=new THREE.Vector3(),viewer=new THREE.Vector3(),orbit=new THREE.Vector2();
  const onPanes=({folded,config})=>folded && config?.tabletop;
  function size(group,i,x,y) {
    const {card,room}=group,{x:stretch,y:height}=layout.cardScales[i];
    point.copy(face.position).addScaledVector(right,x).addScaledVector(up,y);
    const grown=legible(kit,point,card.userData.letters*height,up);
    const {left:before=Infinity,right:after=Infinity}=!onPanes(kit.phase) && glassAt(kit,point,up) || {};
    group.wide=layout.extents[2+2*i]*grown;
    group.tall=layout.extents[3+2*i]*grown;
    room.set(x-before+group.wide+calloutMargin,x+after-group.wide-calloutMargin);
    card.scale.set(stretch,height,1).multiplyScalar(grown);
  }
  function spread() {
    if (groups.length===2) separate(groups[0].plate,groups[1].plate);
    inwards.sort((one,other)=>Math.abs(one.plate.y)-Math.abs(other.plate.y)).forEach(({plate,room},i)=>{
      if (!plate.z) return;
      clearOf(centre,plate,room);
      if (i) clearOf(inwards[0].plate,plate,room);
    });
  }
  let revealed=1;
  function ink() {
    guides.opacity.value=revealed*(kit.phase.captions ?? 1);
    for (const label of labels) label.material.opacity=guides.opacity.value;
  }
  kit.animate(t=>{
    revealed=THREE.MathUtils.smoothstep(t,.57,.94);
    ink();
    for (const {card} of groups) card.visible=revealed>0;
    guides.mesh.visible=face.visible=revealed>0;
  });
  prepareLayout(kit,(seat,eye)=>{
    ink();
    viewer.copy(eye).sub(face.position);
    if (onPanes(kit.phase)) {
      const {config}=kit.phase;
      normal.set(0,config.seat?.y??config.eyeY,config.seat?.z??config.eyeZ);
      kit.root.worldToLocal(normal).sub(face.position);
    } else normal.copy(seat).sub(face.position);
    normal.normalize();
    const elevation=normal.y;
    if (faceWindow(kit,face)) normal.set(0,0,1).applyQuaternion(face.quaternion);
    const distance=viewer.dot(normal);
    signFrame(normal,right,up,orbit);
    orientation.makeBasis(right,up,normal);
    face.quaternion.setFromRotationMatrix(orientation);
    const extents=layout.measure(kit.phase.folded);
    const enlarged=legible(kit,face.position,face.userData.letters*layout.faceScale.y,up);
    face.scale.set(layout.faceScale.x,layout.faceScale.y,1).multiplyScalar(enlarged);
    guides.mesh.position.copy(face.position);
    guides.mesh.quaternion.copy(face.quaternion);
    guides.mesh.visible=face.visible=revealed>0 && !kit.phase.expanded;
    const heading=Math.atan2(normal.x,normal.z);
    function project(index,arc,angle,fraction) {
      const radius=arc.inner+(arc.outer-arc.inner)*fraction;
      point.set(radius*Math.sin(angle),4.15,-radius*Math.cos(angle)).sub(face.position);
      const scale=distance/Math.max(1,distance-point.dot(normal));
      point.sub(viewer).multiplyScalar(scale).add(viewer);
      return guides.pins[index].set(point.dot(right),point.dot(up));
    }
    point.copy(face.position).applyMatrix4(kit.root.matrixWorld);
    const sill=(windowBand(kit.phase,point)?.low ?? -Infinity)+calloutMargin;
    centre.set(0,0,extents[0]*enlarged,extents[1]*enlarged);
    if (active) project(0,active,active.start+active.width*.5,.23);
    for (let i=0;i<groups.length;i++) {
      const group=groups[i], {card,arc,angle,plate,room}=group;
      const x=orbit.x*Math.sin(angle+heading);
      const y=orbit.y*Math.cos(angle+heading);
      size(group,i,x,y);
      const lowest=sill+group.tall+rimSlide*(y+orbit.y);
      const low=y<lowest,passes=!low && Math.abs(x<0 ? room.x : room.y)<centre.z+group.wide+spacing;
      const {share,place}=group.settle(elevation>.21 && (Math.sign(passes ? y : x) || 1),low || passes);
      group.share=share;
      card.visible=face.visible && share>0;
      if (!card.visible) {
        plate.set(0,0,0,0);
        continue;
      }
      project(i+1,arc,angle,.63);
      const across=low ? orbit.x*Math.sqrt(1-(lowest/orbit.y)**2) : Math.abs(x);
      plate.set(passes ? x : place*across,passes ? place*Math.abs(y) : Math.max(y,lowest),group.wide*share,group.tall*share);
      card.quaternion.copy(face.quaternion);
    }
    spread();
    groups.forEach((group,i)=>{
      const {card,plate,share}=group;
      if (!card.visible) return;
      size(group,i,plate.x,plate.y);
      card.scale.multiplyScalar(share);
      plate.z=group.wide*share;
      plate.w=group.tall*share;
    });
    spread();
    if (groups.length===2) {
      const [{plate:a},{plate:b}]=groups,lift=Math.max(0,sill+a.w-a.y,sill+b.w-b.y);
      a.y+=lift;
      b.y+=lift;
    }
    const fit=kit.phase.fitSigns?.(face.position,right,up,guides.panels)??1;
    if (fit<1) {
      for(const panel of guides.panels) panel.multiplyScalar(fit);
      face.scale.multiplyScalar(fit);
    }
    for (let i=0;i<groups.length;i++) {
      if (fit<1) groups[i].card.scale.multiplyScalar(fit);
      const {plate,card,share}=groups[i];
      card.position.copy(face.position).addScaledVector(right,plate.x).addScaledVector(up,plate.y);
      guides.pins[i+1].lerp(plate,1-share);
    }
  });
}

function callouts(kit,active,others) {
  const panels=Array.from({length:3},()=>new THREE.Vector4(0,0,0,0));
  const pins=Array.from({length:3},()=>new THREE.Vector2());
  const tint=[active,...others].map(arc=>arc?.color ?? new THREE.Color(0xffffff));
  while (tint.length<3) tint.push(new THREE.Color(0xffffff));
  const opacity={value:1};
  const positions=[],indices=[];
  for (let i=0;i<=others.length;i++) {
    for (const layer of [0,1]) {
      if (!i && !active && layer) continue;
      const k=positions.length/3;
      for (const y of [-1,1]) for (const x of [-1,1]) positions.push(x,y,i+3*layer);
      indices.push(k,k+1,k+2,k+2,k+1,k+3);
    }
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setIndex(indices);
  const mesh=new THREE.Mesh(geometry,new THREE.ShaderMaterial({
    depthWrite:false,depthTest:false,transparent:true,toneMapped:false,
    uniforms:{panels:{value:panels},pins:{value:pins},tint:{value:tint},opacity},
    vertexShader:`
      uniform vec4 panels[3];
      uniform vec2 pins[3];
      uniform vec3 tint[3];
      varying vec2 offset,extent;
      varying vec3 ink;
      varying float kind;
      void main(){
        int i=int(mod(position.z,3.));
        vec4 panel=panels[i];
        ink=tint[i];
        kind=i==0?0.:1.;
        extent=panel.zw;
        offset=position.xy*(extent+vec2(${calloutMargin}));
        vec2 p=panel.xy+offset;
        if(position.z>=3.) {
          kind=2.;
          vec2 delta=pins[i]-panel.xy;
          float d=max(.001,length(delta));
          vec2 axis=delta/d;
          float inset=1./max(.001,max(abs(axis.x)/max(.01,extent.x),abs(axis.y)/max(.01,extent.y)));
          extent=vec2(max(.0,d-inset),.59);
          offset=vec2(mix(-extent.x,.73,.5+.5*position.x),position.y*.73);
          p=pins[i]+axis*offset.x+vec2(-axis.y,axis.x)*offset.y;
          if(d<inset+.38) p=vec2(0.);
        }
        if(panel.z==0.) p=vec2(0.);
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,0.,1.);
      }`,
    fragmentShader:`
      uniform float opacity;
      varying vec2 offset,extent;
      varying vec3 ink;
      varying float kind;
      void main(){
        vec3 color=vec3(.001,.009,.017);
        float alpha;
        if(kind>1.5) {
          float r=length(offset);
          float line=max(abs(offset.y),offset.x);
          float halo=min(line-.15,r-.47);
          alpha=.96*(1.-smoothstep(-.06,.09,halo));
          float light=min(line-.064,abs(r-.295)-.058);
          color=mix(color,mix(ink,vec3(1.),.67),1.-smoothstep(-.052,.056,light));
          color=mix(color,ink,1.-smoothstep(.1,.22,r));
        } else {
          vec2 q=abs(offset)-extent+.77;
          float d=length(max(q,vec2(0.)))+min(max(q.x,q.y),0.)-.77;
          float shade=1.-smoothstep(-1.21,1.,d);
          if(kind<.5) {
            alpha=.94*(1.-smoothstep(-.14,.18,d))+.055*shade;
            color+=vec3(.22,.105,.019)*(1.-smoothstep(.03,.16,abs(d+.16)));
            color+=.042*ink*smoothstep(-.55,.61,offset.y/extent.y);
          } else {
            alpha=.82*(1.-smoothstep(-.14,.14,d))+.13*shade;
            color+=ink*(.017+.19*(1.-smoothstep(0.,.115,abs(d+.095))));
          }
        }
        gl_FragColor=vec4(color,alpha*opacity);
        #include <colorspace_fragment>
      }`,
  }));
  mesh.name='Lagoon callouts';
  mesh.frustumCulled=false;
  mesh.raycast=()=>{};
  mesh.renderOrder=48;
  mesh.userData.light=mesh.userData.overlay=true;
  kit.root.add(mesh);
  return {mesh,panels,pins,opacity};
}
