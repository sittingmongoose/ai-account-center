import { faceWindow, keepInWindow } from './scene-view.js';
import * as THREE from 'three';
import { hourMark, readingText } from '../guides.js';
import { hourPosition } from './hour-glass.js';
import { legible, lettersOf } from './lettering.js';

const days=['Mon','Tue','Wed','Thu','Fri','Sat','Sun'];

function inscription(exhibit,item) {
  const time=days[item.row]+' '+hourMark(item);
  const unavailable=item.state==='unavailable'||!Number.isFinite(item.value)||item.value<0;
  const amount=unavailable ? (item.value==null && item.text || 'Unavailable') :
    item.text+(exhibit.unit==='tokens'?' tokens':'');
  const qualifier=item.state==='projected'?'Projected ':item.state==='over'?'Over ':'';
  return time+'  ·  '+readingText(qualifier+amount,item);
}

export function dialLabel(exhibit,item) {
  const word=inscription(exhibit,item);
  return [word,Math.min(17.6,Math.max(11.5,word.length*.68)),1.53,
    {size:.86,fit:true,weight:690,color:'#ffebbe',background:'rgba(4,17,30,.88)',shadow:true,readout:true}];
}

function needle(light,reach) {
  const position=[], facets=[], index=[];
  function section(x,h,w,tone) {
    const i=position.length/3;
    position.push(x,0,-w,x,h,0,x,0,w,x,-h,0);
    for(let j=0;j<4;j++) facets.push(tone);
    if (!i) return;
    for(let j=0;j<4;j++){
      const a=i+j,b=i+(j+1)%4;
      index.push(a-4,b-4,b,b,a,a-4);
    }
  }
  section(-.06,0,0,.4);
  section(.04,.17,.53,.67);
  section(.13,.16,.29,.99);
  section(.72,.14,.21,.83);
  section(.78,.16,.27,.38);
  section(.79,.16,.54,.58);
  section(.83,.17,.51,.98);
  section(1,0,0,.94);
  const hub=position.length/3;
  for(const [radius,y,tone] of [[1.32,-3.8,.04],[1.32,-.54,.2],[1.54,-.49,.67],[1.54,-.34,.24],
    [1.26,-.25,.78],[1.04,-.18,.04],[1.04,.22,.06],[.93,.32,.71],[.68,.345,.36],[.57,.33,.12],[.49,.48,.96],[0,.56,1.34]]) {
    const start=position.length/3;
    for(let j=0;j<32;j++) {
      const a=j*Math.PI/16;
      position.push(radius*Math.cos(a),y,radius*Math.sin(a));
      facets.push(-tone);
      if(start===hub) continue;
      const v=start+j,w=start+(j+1)%32;
      index.push(v-32,v,w-32);
      if(radius>0) index.push(w-32,v,w);
    }
  }
  const shape=new THREE.BufferGeometry();
  shape.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  shape.setAttribute('brass',new THREE.Float32BufferAttribute(facets,1));
  shape.setIndex(index);
  shape.computeVertexNormals();
  const mesh=new THREE.Mesh(shape,new THREE.ShaderMaterial({
    side: THREE.FrontSide, uniforms:{day:light.daylight,clock:light.seconds,reach},
    vertexShader: `
      varying vec3 facet; varying vec2 finish;
      attribute float brass;
      uniform float reach;
      void main() {
        vec3 p=position;
        float extension=brass>0.?max(.001,reach):1.;
        p.x*=extension;
        facet=normalMatrix*(normal/vec3(extension,1.,1.));
        finish=vec2(position.x,brass);
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
      }
    `,
    fragmentShader: `
      varying vec3 facet; varying vec2 finish;
      uniform float day, clock;
      void main() {
        float sweep=fract(clock*.48);
        vec3 n=normalize(facet);
        float sheen=pow(max(0.,dot(n,normalize(vec3(.34,.86,.41)))),8.);
        float flash=1.-smoothstep(.0,.18,abs(sweep-finish.x));
        float tone=min(1.,abs(finish.y));
        float gleam=finish.y<0.?.31*sheen:2.28*flash+.47;
        vec3 c=vec3(.044,.021,.007)+vec3(1.,.47,.114)*(tone*(1.75+day+gleam)+.54*sheen);
        c+=vec3(.96,.71,.34)*pow(tone,5.);
        gl_FragColor=vec4(c,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  mesh.name='Hour hand';
  mesh.raycast=()=>{};
  mesh.userData.light=true;
  mesh.frustumCulled=false;
  mesh.position.set(0,3.28,12.8);
  return mesh;
}

const facing=new THREE.Quaternion(), toTick=new THREE.Vector3(), toSign=new THREE.Vector3();

function clearance(eye,tick,sign) {
  facing.copy(sign.quaternion).invert();
  toTick.copy(tick.position).sub(eye).applyQuaternion(facing);
  toSign.copy(sign.position).sub(eye).applyQuaternion(facing);
  const near=toSign.z/toTick.z, a=tick.geometry.parameters, b=sign.geometry.parameters;
  const across=Math.abs(toTick.x*near-toSign.x)-(a.width*tick.scale.x*near+b.width*sign.scale.x)/2;
  const along=Math.abs(toTick.y*near-toSign.y)-(a.height*tick.scale.x*near+b.height*sign.scale.x)/2;
  return Math.max(across,along)/(a.height*tick.scale.x*near);
}

export function mariner(kit,light,first,ticks=[]) {
  const reach={value:0};
  const hand=needle(light,reach);
  kit.root.add(hand);
  const point=new THREE.Vector3(0,1.06,30.9);
  const pose=new THREE.Matrix4();
  const up=new THREE.Vector3(0,1,0);
  let sign,selected,letters,progress=1;
  let range;
  function pointHand() {
    const [x,z]=hourPosition('dial',light.hour.value*24-.5);
    range=Math.hypot(x,z-12.8)-1.18;
    hand.rotation.y=-Math.atan2(z-12.8,x);
    place();
  }
  function place() {
    hand.visible=progress>.22 && !kit.phase.expanded;
    reach.value=range*THREE.MathUtils.smootherstep(progress,.22,.56);
    if(sign) sign.visible=progress>.56 && !kit.phase.expanded;
  }
  function select(item) {
    if(item===selected) return;
    selected=item;
    if (sign) {
      kit.retire(sign);
      sign=undefined;
    }
    if (typeof item.text==='string' && item.text) {
      const [words,width,height,look]=dialLabel(kit.exhibit,item);
      letters=lettersOf(words,width,height,look.size,'plate');
      sign=kit.label(words,width,height,look);
      sign.userData.light=true;
      sign.name='Selected local hour';
      sign.renderOrder=19;
      sign.position.copy(point);
      sign.material.depthWrite=false;
      sign.material.depthTest=false;
      sign.raycast=()=>{};
      kit.root.add(sign);
    }
    place();
  }
  kit.prepareView(eye=>{
    place();
    const seen=kit.phase.captions ?? 1;
    if (sign) {
      sign.material.opacity=seen;
      kit.readout?.(point,up);
      sign.position.copy(point);
      sign.scale.setScalar(Math.max(kit.phase.folded ? 1.45 : 1,legible(kit,point,letters)));
      if (!keepInWindow(kit,sign,sign.geometry.parameters) && !faceWindow(kit,sign)) sign.quaternion.setFromRotationMatrix(pose.lookAt(eye,point,up));
    }
    for (const tick of ticks) {
      tick.material.opacity=seen*(sign?.visible ? THREE.MathUtils.smoothstep(clearance(eye,tick,sign),0,.3) : 1);
    }
  });
  kit.animate(t=>{ progress=t; place(); });
  pointHand();
  select(first);
  return {select,pointHand};
}
