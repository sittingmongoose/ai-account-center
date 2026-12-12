import * as THREE from 'three';

export function centralSigns(current,unit,print) {
  print(current.share,17.6,3.87,.03,{size:.96,weight:755});
  print(current.label,20.8,2.2,2.97,{size:.94,weight:700});
  print(current.text+(unit==='tokens'?' tokens':''),16.2,1.83,-2.72,
    {size:.91,color:'#e2fcff',weight:620});
}

export function outerSigns(item,base,print) {
  const color='#'+base.clone().lerp(new THREE.Color(0xffffff),.61).getHexString();
  const width=Math.min(17.8,Math.max(9.1,item.label.length*1.33+1.2,item.share.length*1.84+1));
  print(item.label,width,2.39,1.34,{size:.9,weight:680});
  print(item.share,width,2.84,-1.19,{size:.94,weight:740,color});
  return width;
}

export function otherSectors(arcs,current) {
  return arcs.filter(s=>s.lane===0 && s.item!==current && s.item.share && s.width>=.68)
    .sort((a,b)=>b.width-a.width).slice(0,2);
}

export function singleSign(item) {
  return [item.text,Math.min(17,Math.max(6,item.text.length*1.31+1)),2.78,{size:.85,shadow:true}];
}

export function lagoonSigns(kit,arcs) {
  const {exhibit,selected}=kit;
  const current=exhibit.items.find(item=>item.id===selected);
  if (!current) return;
  if (!current.share) {
    const caption=kit.label(...singleSign(current));
    caption.position.y=4.5;
    caption.rotation.x=-.74;
    caption.material.side=THREE.DoubleSide;
    kit.root.add(caption);
    kit.pick(caption,current);
    const sight=new THREE.Vector3();
    kit.prepareView(eye=>caption.lookAt(sight.copy(eye).applyMatrix4(kit.root.matrixWorld)));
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
    card.add(label);
  }
  const face=new THREE.Group();
  face.name='Lagoon readout';
  face.position.y=2.65;
  kit.root.add(face);
  centralSigns(current,exhibit.unit,print.bind(null,face,current));
  const active=arcs.find(arc=>arc.item===current);
  const halfWidth=Math.min(10.75,Math.max(6.45,current.label.length*.68,current.share.length*1.22,
    (current.text.length+(exhibit.unit==='tokens'?7:0))*.47));
  const others=otherSectors(arcs,current);
  for (const arc of others) {
    const card=new THREE.Group();
    card.name='Model share';
    const item=arc.item;
    const width=outerSigns(item,arc.color,print.bind(null,card,item));
    groups.push({card,arc,width,angle:arc.start+arc.width*.5});
    kit.root.add(card);
  }
  const guides=callouts(kit,active,others);
  const normal=new THREE.Vector3(),right=new THREE.Vector3(),up=new THREE.Vector3(),orientation=new THREE.Matrix4();
  const point=new THREE.Vector3();
  let revealed=1;
  kit.animate(t=>{
    revealed=THREE.MathUtils.smoothstep(t,.57,.94);
    for (const label of labels) label.material.opacity=revealed;
    for (const {card} of groups) card.visible=revealed>0;
    guides.opacity.value=revealed;
    guides.mesh.visible=face.visible=revealed>0;
  });
  kit.prepareView(eye=>{
    normal.copy(eye).sub(face.position);
    const distance=normal.length();
    normal.normalize();
    right.set(normal.z,0,-normal.x).normalize();
    up.crossVectors(normal,right);
    orientation.makeBasis(right,up,normal);
    face.quaternion.setFromRotationMatrix(orientation);
    face.scale.set(kit.phase.folded ? 1.29 : 1,kit.phase.folded ? .97 : 1,1);
    guides.mesh.position.copy(face.position);
    guides.mesh.quaternion.copy(face.quaternion);
    guides.mesh.visible=face.visible=revealed>0 && !kit.phase.expanded;
    const heading=Math.atan2(normal.x,normal.z);
    function project(index,arc,angle,fraction) {
      const radius=arc.inner+(arc.outer-arc.inner)*fraction;
      point.set(radius*Math.sin(angle),4.15,-radius*Math.cos(angle)).sub(face.position);
      const scale=distance/Math.max(1,distance-point.dot(normal));
      return guides.pins[index].set(point.dot(right)*scale,point.dot(up)*scale);
    }
    guides.panels[0].set(0,0,halfWidth*face.scale.x,4.42*face.scale.y);
    if (active) project(0,active,active.start+active.width*.5,.23);
    const left=groups.length===2 && Math.sin(groups[0].angle+heading)>Math.sin(groups[1].angle+heading)?1:0;
    for (let i=0;i<groups.length;i++) {
      const {card,arc,angle,width}=groups[i];
      card.visible=face.visible && normal.y>.21;
      const panel=guides.panels[i+1];
      if (!card.visible) {
        panel.set(0,0,0,0);
        continue;
      }
      const lateral=Math.sin(angle+heading);
      const reachesBoth=Math.abs(lateral)<Math.sin(Math.min(Math.PI*.5,arc.width*.26));
      const side=groups.length===2 && reachesBoth ? (i===left?-1:1) : (lateral<0?-1:1);
      const turn=side*Math.PI*.5-heading-angle;
      const inset=THREE.MathUtils.clamp(Math.atan2(Math.sin(turn),Math.cos(turn)),-arc.width*.34,arc.width*.34);
      const pin=project(i+1,arc,angle+inset,.63);
      card.scale.set(kit.phase.folded ? Math.min(1.18,17.8/width) : 1,kit.phase.folded ? .94 : 1,1);
      const half=width*card.scale.x*.5;
      const x=side*Math.min(37.8-half,23.4+half);
      const y=THREE.MathUtils.clamp(pin.y*1.22,-11.8,8.5);
      panel.set(x,y,half+.29,2.99*card.scale.y);
      card.quaternion.copy(face.quaternion);
    }
    if (groups.length===2) {
      const [,a,b]=guides.panels;
      if (a.x*b.x>0 && Math.abs(a.y-b.y)<6.7) {
        const middle=THREE.MathUtils.clamp((a.y+b.y)*.5,-8.45,5.15);
        const offset=guides.pins[1].y>guides.pins[2].y?3.35:-3.35;
        a.y=middle+offset;
        b.y=middle-offset;
      }
    }
    for (let i=0;i<groups.length;i++) {
      const {x,y}=guides.panels[i+1];
      groups[i].card.position.copy(face.position).addScaledVector(right,x).addScaledVector(up,y);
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
        offset=position.xy*(extent+vec2(1.1));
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
            alpha=.82*(1.-smoothstep(.66,1.56,length(offset/extent)))*shade;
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
