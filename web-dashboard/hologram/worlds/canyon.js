import { prepareLayout } from './scene-view.js';
import { surveyTurn } from '../choreography.js';
import { selectionLayer } from '../selection.js';
import { readingState, readingText } from '../guides.js';
import * as THREE from 'three';
import { butte } from './canyon-rock.js';
import { desert, contactGrain } from './canyon-floor.js';
import { optionalScenery } from './scenery.js';

function grainMap() {
  const size=256, count=size*size;
  let state=731;
  const draw=()=>(state=Math.imul(1664525,state)+1013904223 >>> 0)/4294967296;
  const samples=optionalScenery('basin/grain',()=>{
    const data=new Uint8Array(count+4);
    for (let i=0;i<count;i++) data[i]=Math.floor(draw()*256);
    new DataView(data.buffer).setUint32(count,state);
    return data;
  });
  state=new DataView(samples.buffer,samples.byteOffset,samples.byteLength).getUint32(count);
  const texture = new THREE.DataTexture(samples.subarray(0,count),size,size,THREE.RedFormat);
  texture.wrapS = texture.wrapT = THREE.RepeatWrapping;
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  texture.generateMipmaps = true;
  texture.needsUpdate = true;
  return {grain:texture,draw};
}

const surveyDepth = -1.84;

function plateScale(row,eye) {
  const {width,count,yaw,pitch,y,center,spacing,shift,paired,plates}=row;
  const s=Math.sin(yaw),c=Math.cos(yaw),w=Math.cos(pitch),v=Math.sin(pitch);
  const axis=eye.y-y;
  const bottom=paired ? 2.09 : 1.09;
  const step=spacing*(1-shift);
  let scale=1;
  for (let i=0;i<count;i++) {
    const p=plates[i];
    const dx=eye.x-(center+step*(i-(count-1)*.5)+row.across(i)),dz=eye.z-row.depth(i);
    const along=s*dx+c*dz;
    p.z=1/Math.max(1,w*along-v*axis);
    p.x=(s*dz-c*dx)*p.z;
    p.y=-(axis*w+along*v)*p.z;
    const top=p.pins ? bottom+2.52 : bottom;
    for (let j=0;j<i;j++) {
      const q=plates[j];
      const x=Math.abs(p.x-q.x)*2/(width*(p.z+q.z));
      const above=q.pins ? bottom+2.52 : bottom;
      const h=p.y>q.y ? (p.y-q.y)/(bottom*p.z+above*q.z) : (q.y-p.y)/(top*p.z+bottom*q.z);
      scale=Math.min(scale,.93*Math.max(x,h));
    }
  }
  return scale;
}

function survey(kit, spacing, paired, count) {
  const height=paired ? 4.18 : 2.18;
  const base=paired ? 1.91 : 1.02;
  const elevation = (folded,bypass) => base+(folded ? .48+5.68*bypass : 13.5*bypass);
  const width=.862*spacing;
  const row = {paired,revision:0,yaw:0,pitch:-.63,z:12,y:elevation(kit.phase.folded,0),shift:0,scale:1,center:0,spacing,width,count,tall:0};
  row.plates=Array.from({length:count},()=>({x:0,y:0,z:0,pins:false}));
  row.swing=row.splay=0;
  row.across=i=>i%2 ? -row.splay : row.splay;
  row.depth=i=>row.z+(i%2 ? -row.swing : row.swing);
  const reference=new THREE.Vector3();
  prepareLayout(kit,eye=>{
    const {folded,config,captions}=kit.phase;
    const size=captions || 1;
    const seat=folded && config?.tabletop && config.seat;
    if (seat) eye=kit.root.worldToLocal(reference.set(seat.x??0,seat.y,seat.z));
    const turn=kit.root.rotation.y;
    const extent=kit.phase.floorExtent;
    if (row.turn===turn && row.folded===kit.phase.folded && row.extent===extent && row.size===size && row.eye.equals(eye)) return;
    row.size=size;
    row.extent=extent;
    row.eye ??= new THREE.Vector3();
    row.eye.copy(eye);
    row.turn=turn;
    row.folded=kit.phase.folded;
    row.revision++;
    const yaw=kit.phase.folded ? -turn : Math.atan2(eye.x,eye.z);
    const bypass=surveyTurn(yaw);
    let z=-14+26*THREE.MathUtils.smoothstep(Math.cos(yaw),-.33,.33);
    const opening=count>1 ? Math.min(7,.8*width)*(1-THREE.MathUtils.smootherstep(Math.abs(Math.cos(yaw)),.28,.52)) : 0;
    const y=elevation(kit.phase.folded,bypass);
    const pitch=kit.phase.folded ? -.98 : -.63;
    const c=Math.cos(yaw), s=Math.sin(yaw);
    const swing=s*s*opening,splay=-s*c*opening;
    const v=Math.sin(pitch), w=Math.cos(pitch);
    const cosine=Math.abs(eye.z)/Math.max(1,Math.hypot(eye.x,eye.z));
    let shift=THREE.MathUtils.smoothstep(cosine,.67,.95)*(z-surveyDepth)/(eye.z-surveyDepth || 1);
    const sign=Math.sign(s);
    const ratio=kit.phase.folded ? .50 : .265;
    let center=eye.x*shift*(1-bypass)+sign*bypass*(41.2+(count-1)*spacing*ratio*.5);
    shift+=bypass*(1-ratio-shift);
    const offset=height*.5+1.46;
    if (extent>0) {
      const size=kit.root.scale.x;
      const upper=kit.root.position.y/size;
      const far=(extent-kit.root.position.z-.75)/size;
      const near=(3.6/kit.phase.scale.value-kit.root.position.z)/size;
      const depth=s*eye.x+c*eye.z;
      const pitchAt=d=>(depth-d)/(eye.y+upper);
      const start=height*.5+2.52;
      const end=-height*.5;
      const from=near+pitchAt(near)*(y+upper+w*start)-v*start;
      const to=far+pitchAt(far)*(y+upper+w*end)-v*end;
      let edge=spacing*(count-1)*.5*(1-shift)*Math.abs(s);
      if (edge*2>to-from && edge>.01) {
        const fit=Math.max(.28,(to-from)/(edge*2));
        edge*=fit;
        shift=1-(1-shift)*fit;
      }
      const position=s*center+c*z;
      const slide=THREE.MathUtils.clamp(position,from+edge,to-edge)-position;
      center+=s*slide;
      z+=c*slide;
    }
    Object.assign(row,{yaw,pitch,z,y,shift,swing,splay,offset,center});
    row.scale=size*plateScale(row,eye);
  });
  return row;
}

function markers(kit, pins, row) {
  if (!pins.length) return;
  const geometry = new THREE.PlaneGeometry(2.12,2.12);
  const states = pins.flatMap(({item}) => [+(item.state==='unavailable'),+(item.id===kit.selected)]);
  geometry.setAttribute('status', new THREE.InstancedBufferAttribute(new Float32Array(states),2));
  const material = new THREE.ShaderMaterial({
    depthTest:false,depthWrite:false,transparent:true,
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
  mesh.userData.overlay=true;
  mesh.renderOrder=1;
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
  const point=new THREE.Vector3(), slot=new THREE.Matrix4();
  const tilt=new THREE.Euler(-.61,0,0,'YXZ');
  const level=row.paired ? 3.52 : 1.24;
  let revision=0;
  slot.makeRotationFromEuler(tilt);
  pins.forEach(({x},i)=>mesh.setMatrixAt(i,slot.setPosition(x,level,7.75)));
  kit.prepareView?.(()=>{
    if (revision===row.revision) return;
    revision=row.revision;
    const {yaw,pitch,z,y,shift,scale,offset,center}=row;
    tilt.set(pitch,yaw,0);
    const spacing=1-shift;
    slot.makeRotationFromEuler(tilt);
    point.set(0,offset*scale,0).applyMatrix4(slot);
    mesh.scale.x=spacing;
    mesh.position.set(center+point.x,y+point.y-level,z+point.z-7.75);
    slot.scale(point.setScalar(scale));
    const values=slot.elements;
    values[0]/=spacing;
    values[4]/=spacing;
    values[8]/=spacing;
    pins.forEach(({anchor,x,column},i)=>{
      const along=x-anchor;
      point.set(along,0,0).applyMatrix4(slot.setPosition(0,0,0));
      mesh.setMatrixAt(i,slot.setPosition(anchor+point.x+row.across(column)/spacing,level+point.y,7.75+point.z+row.depth(column)-z));
    });
    mesh.instanceMatrix.needsUpdate=true;
    mesh.boundingSphere=null;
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
    transparent:true,depthTest:false,depthWrite:false,toneMapped:false,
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
        vec3 edgeColor = mix(vec3(.562,.333,.156)*(.24+.76*coord.y),vec3(.073,.029,.046)-pearl,chosen);
        ink += bevel*edgeColor;
        vec4 text = texture2D(letters,coord);
        gl_FragColor = vec4(mix(ink,text.rgb,text.a),fill*mix(.917,1.,max(chosen,text.a)));
        #include <colorspace_fragment>
      }
    `,
  });
  plate.material.map = map;
}

function legend(kit, {items,secondary}, x, spacing, delay, row, column) {
  const chosen = items.some(item => item.id===kit.selected);
  let label = items[0].label;
  if (kit.exhibit.id==='daily') {
    const [day, hour] = label.split(' · ');
    const shortDate = day.replace(/^.*(?:WEEK OF |WEEKS FROM )/, '')
      .replace(/^[A-Z]{3}, /, '').replace(/, [0-9]{4}$/, '');
    label = hour && items[0].end-items[0].at<=3600000 && !hour.includes(' TO ')
      ? hour : shortDate;
  }
  const width = spacing*.862;
  const height = secondary ? 4.18 : 2.18;
  const plate = kit.label(label,width,height,{
    background:'#00000000',color:chosen ? '#462135' : '#ffe3c4',weight:694,size:.799,fit:true,
    secondary, secondaryColor:chosen ? '#32172b' : readingState(...items) ? '#ffd486' : '#ffffff',
  });
  enamel(plate,chosen,width,height);
  plate.name = 'Survey label';
  plate.position.set(x,row.y,row.z);
  plate.rotation.set(-.63,0,0,'YXZ');
  kit.prepareView?.(()=>{
    const {yaw,pitch,shift,center,scale}=row;
    plate.position.x=center+x*(1-shift)+row.across(column);
    plate.position.y=row.y;
    plate.position.z=row.depth(column);
    plate.rotation.set(pitch,yaw,0);
    plate.scale.setScalar(scale);
  });
  plate.userData.overlay=true;
  plate.raycast=(ray,hits)=>{
    if (!row.revision) return;
    const candidates=[];
    THREE.Mesh.prototype.raycast.call(plate,ray,candidates);
    for (const hit of candidates) {
      const dx=Math.max(0,(Math.abs(hit.uv.x-.5)-.5)*width/height+.175);
      const dy=Math.max(0,Math.abs(hit.uv.y-.5)-.325);
      if (dx*dx+dy*dy<=.175*.175) hits.push(hit);
    }
  };
  kit.pick(plate,()=>items.find(item=>item.row===row.provider)??items[0]);
  kit.root.add(plate);
  kit.animate(t => { plate.visible=t>delay; });
}

export function canyon(kit) {
  const {grain,draw} = grainMap();
  kit.release(() => grain.dispose());
  const sand = contactGrain(grain);
  kit.release(()=>sand.texture.dispose());
  const grouped = new Map();
  const daily = kit.exhibit.id==='daily';
  for (const item of kit.exhibit.items) {
    const key = daily ? item.at : item.id;
    if (!grouped.has(key)) grouped.set(key,[]);
    grouped.get(key).push(item);
  }
  const stacks = [...grouped.values()].map(items=>({items,secondary:readingText(items[0].stackTotal,...items)}));
  const spacing = Math.min(16,72/stacks.length);
  const radius = spacing*.46;
  const mesas = Array.from({length:9},()=>new THREE.Vector4(0,0,0,0));
  const pins = [];
  const site = new THREE.Vector3();
  const sites = new Map();
  const row = survey(kit,spacing,stacks.some(stack=>stack.secondary),stacks.length);
  const provider=id=>{row.provider=kit.exhibit.items.find(item=>item.id===id)?.row;};
  provider(kit.selected);
  kit.onSelection?.(provider);
  for (const [i,stack] of stacks.entries()) {
    const {items} = stack;
    const x = (i-(stacks.length-1)/2)*spacing;
    const slot = i+(kit.exhibit.start || 0);
    const seed = 1.78+slot*3.71;
    const z = surveyDepth+1.49*Math.sin(seed);
    const delay = .19*i/Math.max(1,stacks.length-1);
    const layers = [];
    let height = 0, total = 0;
    for (const [j,item] of items.entries()) {
      if (item.state==='unavailable' || item.value===0) {
        row.plates[i].pins=true;
        pins.push({item,anchor:x,column:i,x:x+(j-(items.length-1)/2)*2.37});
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
      const footprint = (points,start,count,peak)=>sand.trace(x,z,points,start,count,peak);
      const mesa = butte(kit,{x,z,radius,seed,height,layers,footprint},grain);
      for (const {item} of layers) sites.set(item.id,mesas[i]);
      kit.animate(t => {
        const reveal = THREE.MathUtils.smootherstep(t,delay,.81+delay);
        mesa.visible = reveal>0;
        mesa.scale.y = reveal;
        mesas[i].set(x,z,height*reveal,Math.min(1,reveal*6));
      });
    }
    if (stack.secondary) row.tall|=1<<i;
    const contains = id=>items.some(item=>item.id===id);
    selectionLayer(kit,part=>legend(part,stack,x,spacing,.15+delay,row,i),(id,old)=>contains(id)!==contains(old));
  }
  markers(kit,pins,row);
  kit.animate(()=>{
    const mesa = sites.get(kit.selected);
    if (mesa) site.set(mesa.x,mesa.y,mesa.w);
    else site.z=0;
  });
  desert(kit,grain,mesas,radius,draw,site,row,sand.texture);
}
