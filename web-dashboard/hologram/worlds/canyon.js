import { selectionLayer } from '../selection.js';
import * as THREE from 'three';
import { butte } from './canyon-rock.js';
import { desert } from './canyon-floor.js';

function grainMap(draw) {
  const data = new Uint8Array(256*256);
  for (let i=0; i<data.length; i++) data[i] = Math.floor(draw()*256);
  const texture = new THREE.DataTexture(data,256,256,THREE.RedFormat);
  texture.wrapS = texture.wrapT = THREE.RepeatWrapping;
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  texture.generateMipmaps = true;
  texture.needsUpdate = true;
  return texture;
}

const surveyDepth = -1.84;

function alignment(eye,z,angle) {
  const facing = 1-THREE.MathUtils.smoothstep(Math.abs(angle),.31,.84);
  return facing*(z-surveyDepth)/Math.max(70,eye.z-surveyDepth);
}

function markers(kit, pins) {
  if (!pins.length) return;
  const geometry = new THREE.PlaneGeometry(2.12,2.12);
  const states = pins.flatMap(({item}) => [+(item.state==='unavailable'),+(item.id===kit.selected)]);
  geometry.setAttribute('status', new THREE.InstancedBufferAttribute(new Float32Array(states),2));
  const material = new THREE.ShaderMaterial({
    vertexShader:`
      attribute vec2 status;
      varying vec2 state, coord;
      void main() {
        state = status;
        coord = uv*2.-1.;
        gl_Position = projectionMatrix * modelViewMatrix * instanceMatrix * vec4(position,1.);
      }
    `,
    fragmentShader:`
      varying vec2 state, coord;
      void main() {
        vec2 q = abs(coord);
        float border = mix(length(q),max(q.x,q.y),state.x);
        float aa = max(.01,fwidth(border));
        if (border>1.) discard;
        vec3 accent = mix(vec3(1.4,.74,.21),vec3(.53,.78,1.),state.x);
        float mark = mix(abs(length(q*vec2(1.28,1.))-.46),max(q.x-.36,q.y),state.x);
        vec3 ink = mix(vec3(.053,.017,.018),accent,1.-smoothstep(.095,.095+aa,mark));
        ink += smoothstep(.76,.83,border)*(accent*.31+state.y*vec3(3.,2.5,1.7));
        gl_FragColor = vec4(ink,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh = new THREE.InstancedMesh(geometry,material,pins.length);
  mesh.name = 'Survey markers';
  kit.onSelection?.(id=>{
    const status = geometry.attributes.status;
    pins.forEach(({item},i)=>status.setY(i,+(id===item.id)));
    status.needsUpdate=true;
  });
  mesh.raycast = (ray, hits) => {
    const candidates = [];
    THREE.InstancedMesh.prototype.raycast.call(mesh, ray, candidates);
    for (const hit of candidates) {
      if (states[hit.instanceId*2] || Math.hypot(hit.uv.x-.5,hit.uv.y-.5) <= .5) hits.push(hit);
    }
  };
  mesh.userData.unlit = true;
  pins.forEach(({x,item},i) => {
    const y = item.stackTotal ? 3.52 : 1.24;
    mesh.setMatrixAt(i,new THREE.Matrix4().makeRotationX(-.61).setPosition(x,y,7.75));
  });
  kit.prepareView?.(eye=>{
    const parallax = alignment(eye,7.75,Math.atan2(eye.x,eye.z));
    mesh.position.x = eye.x*parallax;
    mesh.scale.x = 1-parallax;
  });
  kit.root.add(mesh);
  kit.pick(mesh, hit => pins[hit.instanceId].item);
  kit.animate(t => { mesh.visible = t>.25; });
}

function enamel(plate,chosen,width,height) {
  const {map} = plate.material;
  plate.material.dispose();
  plate.material = new THREE.ShaderMaterial({
    uniforms:{letters:{value:map},chosen:{value:+chosen},aspect:{value:width/height}},
    transparent:true,depthWrite:false,toneMapped:false,
    vertexShader:`
      varying vec2 coord;
      void main() {
        coord = uv;
        gl_Position = projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader:`
      uniform sampler2D letters;
      uniform float chosen,aspect;
      varying vec2 coord;
      void main() {
        vec2 delta = (abs(coord-.5)-.5)*vec2(aspect,1.)+.175;
        float edge = length(max(delta,0.))+min(max(delta.x,delta.y),0.)-.175;
        float aa = max(.002,fwidth(edge));
        float fill = 1.-smoothstep(-aa,0.,edge);
        float bevel = smoothstep(-.026-aa,-.012,edge);
        vec3 glaze = mix(vec3(.032,.021,.056),vec3(.083,.068,.114),coord.y);
        vec3 pearl = mix(vec3(1.,.548,.199),vec3(1.29,.93,.586),coord.y);
        vec3 ink = mix(glaze,pearl,chosen);
        ink += bevel*vec3(.562,.333,.156)*(.24+.76*coord.y);
        vec4 text = texture2D(letters,coord);
        gl_FragColor = vec4(mix(ink,text.rgb,text.a),fill*mix(.917,1.,max(chosen,text.a)));
        #include <colorspace_fragment>
      }
    `,
  });
  plate.material.map = map;
}

function legend(kit, items, x, spacing, delay) {
  const chosen = items.some(item => item.id===kit.selected);
  let label = items[0].label;
  if (kit.exhibit.id==='daily') {
    const [day, hour] = label.split(' · ');
    const shortDate = day.replace(/^.*(?:WEEK OF |WEEKS FROM )/, '')
      .replace(/^[A-Z]{3}, /, '').replace(/, [0-9]{4}$/, '');
    label = hour && items[0].end-items[0].at<=3600000 && !hour.includes(' TO ')
      ? hour : shortDate;
  }
  const total=items[0].stackTotal;
  const partial=items.some(item=>item.state==='partial');
  const secondary=total && (partial ? 'Partial ' : '')+total;
  const width = spacing*.862;
  const height = total ? 4.18 : 2.18;
  const plate = kit.label(label,width,height,{
    background:'#00000000',color:chosen ? '#462135' : '#ffe3c4',weight:635,size:.734,fit:true,
    secondary, secondaryColor:chosen ? '#32172b' : partial ? '#ffd486' : '#ffffff',
  });
  enamel(plate,chosen,width,height);
  plate.name = 'Survey label';
  plate.position.set(x,total ? 1.91 : 1.02,12);
  plate.rotation.set(-.63,0,0,'YXZ');
  kit.prepareView?.(eye=>{
    const angle = Math.atan2(eye.x,eye.z);
    const parallax = alignment(eye,plate.position.z,angle);
    plate.position.x = x+(eye.x-x)*parallax;
    plate.rotation.y = kit.phase.folded ? 0 : THREE.MathUtils.clamp(angle,-.28,.28);
    plate.rotation.x = kit.phase.folded ? -.98 : -.63;
    plate.scale.x = 1-parallax;
  });
  plate.raycast = () => {};
  kit.root.add(plate);
  kit.animate(t => { plate.visible=t>delay; });
}

export function canyon(kit) {
  let state = 731;
  const draw = () => (state = Math.imul(1664525,state)+1013904223 >>> 0)/4294967296;
  const grain = grainMap(draw);
  kit.release(() => grain.dispose());
  const grouped = new Map();
  const daily = kit.exhibit.id==='daily';
  for (const item of kit.exhibit.items) {
    const key = daily ? item.at : item.id;
    if (!grouped.has(key)) grouped.set(key,[]);
    grouped.get(key).push(item);
  }
  const spacing = Math.min(16,72/grouped.size);
  const radius = spacing*.46;
  const mesas = Array.from({length:9},()=>new THREE.Vector4(0,0,0,0));
  const pins = [];
  for (const [i,items] of [...grouped.values()].entries()) {
    const x = (i-(grouped.size-1)/2)*spacing;
    const slot = i+(kit.exhibit.start || 0);
    const seed = 1.78+slot*3.71;
    const z = surveyDepth+1.49*Math.sin(seed);
    const delay = .19*i/Math.max(1,grouped.size-1);
    const layers = [];
    let height = 0, total = 0;
    for (const [j,item] of items.entries()) {
      if (item.state==='unavailable' || item.value===0) {
        pins.push({item,x:x+(j-(items.length-1)/2)*2.37});
        continue;
      }
      total += item.value;
      const top = 35*(total/kit.exhibit.max);
      const index = daily ? item.row : slot;
      layers.push({
        item, base:height, top, selected:item.id===kit.selected,
        mineral:index%3, color:new THREE.Color(kit.color(item,index)),
      });
      height = top;
    }
    if (layers.length) {
      const mesa = butte(kit,{x,z,radius,seed,height,layers},grain);
      kit.animate(t => {
        const reveal = THREE.MathUtils.smootherstep(t,delay,.81+delay);
        mesa.visible = reveal>0;
        mesa.scale.y = reveal;
        mesas[i].set(x,z,height*reveal,Math.min(1,reveal*6));
      });
    }
    const contains = id=>items.some(item=>item.id===id);
    selectionLayer(kit,part=>legend(part,items,x,spacing,.15+delay),(id,old)=>contains(id)!==contains(old));
  }
  markers(kit,pins);
  desert(kit,grain,mesas,radius,draw);
}
