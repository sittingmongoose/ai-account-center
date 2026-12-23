import { keepInWindow, prepareLayout, viewLocal } from './scene-view.js';
import * as THREE from 'three';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';
import { layers } from './crossing.js';
import { selectionLayer } from '../selection.js';
import { readingText } from '../guides.js';
import { legible, lettersOf } from './lettering.js';

const summit = 1.67;
const summitReach = Math.SQRT2*summit;
const foreground = new THREE.Vector3(-12,1,52);
const captionOrder = { below:35, above:40 };
const sample = 1.12;
const stroke = .397;

function glow(kit,lane,ink,dominant,growth,eye) {
  return new THREE.ShaderMaterial({
    transparent: true, depthWrite: false, depthTest: false, side: THREE.DoubleSide,
    forceSinglePass: true,
    uniforms: {
      overlook: { value: 1 }, dominant, growth,
      vertexMotion: { value: Number(!!kit.vertexMotion) }, viewer: { value: eye },
      density: { value: THREE.MathUtils.smoothstep(lane.points.length, 18, 76) },
      seconds: kit.phase.time, limit: { value: lane.limit },
      color: { value: lane.count === 1 ? new THREE.Color(.88,.94,1) : new THREE.Color(ink) },
    },
    vertexShader: `
      ${artwork.alps.ridgeRise}
      attribute vec3 mark, riser;
      uniform vec3 viewer;
      uniform float vertexMotion;
      uniform float limit;
      varying vec2 st;
      varying vec3 type;
      varying float excess, stepFace;
      void main() {
        st = uv;
        type = mark;
        stepFace = riser.x;
        vec3 p = position;
        excess = mark.z-limit;
        if (vertexMotion>0.) {
          vec3 a = vec3(p.x,p.y*elevationAt(p.x),p.z);
          vec3 b = vec3(riser.y,riser.z*elevationAt(riser.y),p.z);
          vec3 sight = viewer-a;
          p = mark.z==0. ? a : b;
          type.z = p.y;
          excess = p.y-limit;
          if (a.y==0. && b.y==0.) {
            p = a;
          } else if (mark.x>0.) {
            float size = mark.x==2. ? ${summit} : ${sample};
            vec3 right = vec3(sight.z,0.,-sight.x)*size/max(length(sight.xz),.000001);
            vec3 up = cross(sight,right)/max(length(sight),.000001);
            p += right*uv.x+up*uv.y;
          } else {
            vec3 side = cross(sight,b-a);
            p += side*(${stroke}*uv.y/max(length(side),.000001));
          }
        }
        gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.);
      }
    `,
    fragmentShader: `
      varying vec2 st;
      varying vec3 type;
      varying float excess, stepFace;
      uniform float seconds, overlook, dominant, density;
      uniform vec3 color;
      void main() {
        float bead = floor(type.x+.5), state = floor(type.y+.5);
        float d = bead > 0. ? length(st) : abs(st.y);
        float aa = clamp(fwidth(d),.02,.48);
        float radius = mix(.28+.119*dominant,.183-.035*density+.052*dominant,stepFace);
        if (bead > 0.) radius=bead == 2. ? .31 : mix(.232,.14,density);
        float core = 1.-smoothstep(radius-aa*.5,radius+aa*.5,d);
        float halo = exp(-d*d*mix(4.6,6.2,stepFace));
        vec3 ink = color*mix(1.29+dominant*1.05,1.16,stepFace);
        if (bead==0. && stepFace<.5 && dominant>.5) ink += vec3(.21,.23,.26);
        if (state == 1.) {
          ink = vec3(3.,1.26,.26);
          if (bead == 0.) core *= .15+.85*step(.29,fract(st.x*.73+.32));
        }
        if (state == 2. && bead == 0.) core *= .45+.55*step(.15,fract(st.x*2.));
        if (excess > 0.) ink = vec3(3.2,.08,.045)*(.9+.1*sin(seconds*3.));
        if (bead == 2.) {
          float band = abs(d-.57);
          float rim = 1.-smoothstep(.05,.068+aa*.63,band);
          vec3 center = excess > 0. || state == 1. ? ink : mix(ink,vec3(2.6,1.84,.78),.8);
          ink = mix(center,vec3(1.78,1.96,2.21),rim);
          core = max(core,rim);
          halo = 1.-smoothstep(.71,.83+aa*.25,d);
        }
        float emphasis = mix(.56,1.,dominant);
        if (state==1. || excess>0.) emphasis=max(emphasis,.87);
        float contrast = bead == 2. ? 1. : mix(.86,.4,stepFace);
        float coverage = (1.-stepFace*mix(.36,.66,density)*(1.-.43*dominant))*emphasis;
        float keyline = 1.-smoothstep(radius+.07,radius+.31,d);
        float edge = max(core+halo*contrast,keyline*.91);
        gl_FragColor = vec4(mix(vec3(.004,.008,.019),ink,core),overlook*coverage*min(1.,edge)*smoothstep(.001,.076,type.z));
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}

export function alpineLabel(exhibit, item, ink) {
  const value = item.text ?? (item.value === null ? 'Unavailable' : String(item.value));
  const reading = readingText(value,item);
  const text = item.series && exhibit.items.some(row => row.series !== item.series) ? item.series+' · '+reading : reading;
  const secondary = item.label && item.label!==item.series && item.label!==value ? item.label : '';
  const w = THREE.MathUtils.clamp(1.73*Math.max(text.length,secondary.length)+2.2,8.6,29);
  return [text,w,secondary?6.45:3.72,{
    size:secondary?.81:.7, fit:true, color:'#ffffff', weight:700, shadow:true, background:'transparent',
    secondary, secondaryColor:ink,
  }];
}

function caption(kit, point, ink) {
  const { item,x,y,z } = point;
  const spec = alpineLabel(kit.exhibit,item,ink);
  const [text,w,h,{ size,secondary }] = spec;
  const letters = lettersOf(text,w,h,size,'plate',secondary);
  const label = kit.label(...spec);
  const plate = new THREE.Mesh(new THREE.PlaneGeometry(w,h),artwork.night.nameplate(architecture,w/h));
  plate.name = 'Summit enamel';
  plate.userData.overlay = plate.userData.light = true;
  plate.raycast = ()=>{};
  plate.position.z = -.04;
  label.add(plate);
  label.userData.overlay = true;
  label.userData.light = true;
  label.material.depthTest = false;
  label.material.depthWrite = false;
  kit.pick(label,item);
  kit.overlays.add(label);
  const anchor = new THREE.Vector3();
  const eye = new THREE.Vector3(0,28,100), target = new THREE.Vector3();
  const layout=artwork.alps.pinSummit({Vector3:THREE.Vector3,Line:THREE.Line,BufferGeometry:THREE.BufferGeometry,LineBasicMaterial:THREE.LineBasicMaterial},kit,label,anchor,w,h,summitReach,-plate.position.z);
  let altitude = 0;
  function atSummit(phase,root,magnify,correct) {
    label.position.copy(anchor);
    const seat=phase.folded && phase.config?.seat;
    if (seat) target.set(seat.x ?? 0,seat.y,seat.z);
    else root.localToWorld(target.copy(eye));
    if (correct && phase.folded && phase.config?.tabletop) label.up.set(0,target.z,-target.y).normalize();
    else label.up.set(0,1,0);
    label.lookAt(target);
    label.translateY(h*.5*magnify+1.72);
    label.position.x+=THREE.MathUtils.clamp(anchor.x,-35+w*magnify/2,35-w*magnify/2)-anchor.x;
  }
  function slope(y,frame,view) {
    const p=target.set(0,y,0).applyQuaternion(label.quaternion).add(label.position).applyMatrix4(frame).applyMatrix4(view);
    return p.y/p.z;
  }
  function atCrest(phase,pass,magnify) {
    const {root,terrain}=kit;
    const {camera,seat,seatDepth}=pass;
    const frame=root.matrixWorld,view=camera.matrixWorldInverse;
    const e=frame.elements;
    const dx=e[12]-seat.x,dz=seat.z-e[14];
    const distance=Math.hypot(dx,dz);
    const scale=root.scale.x;
    let high=-Infinity,reach=0;
    for (const peak of kit.envelope.roof) {
      const p=target.copy(peak).applyMatrix4(terrain.matrix).applyMatrix4(frame);
      high=Math.max(high,p.y);
      reach=Math.max(reach,Math.hypot(e[12]-p.x,e[14]-p.z));
    }
    if (seatDepth) {
      const clearance=scale*(summitReach+h);
      const rise=reach*(seat.y-high+clearance)/distance;
      label.position.set(e[12],high+clearance+rise,e[14]);
    } else {
      atSummit(phase,root,magnify,true);
      const half=h*.5*magnify;
      const span=Math.abs(slope(half,frame,view)-slope(-half,frame,view));
      const clearance=scale*(summitReach+h*.5);
      const diameter=scale*Math.hypot(w,h,2*plate.position.z);
      const setback=Math.max(0,e[14]-diameter);
      const rise=(reach/distance-setback/dz)*(seat.y-high);
      label.position.set(e[12]+reach*dx/distance,high+clearance+rise,e[14]-setback);
      const depth=-target.copy(label.position).applyMatrix4(view).z;
      label.scale.setScalar(Math.max(1,span*depth/(scale*h)));
    }
    viewLocal(kit,label.position);
    root.getWorldQuaternion(label.quaternion).invert().multiply(camera.quaternion);
  }
  function beforeIce() {
    viewLocal(kit,label.position.copy(foreground));
    keepInWindow(kit,label,label.geometry.parameters);
  }
  function orient(correct) {
    anchor.set(x,altitude,z).applyMatrix4(kit.terrain.matrix);
    label.material.opacity = kit.phase.captions ?? 1;
    plate.material.uniforms.opacity.value = plate.material.opacity = .84*label.material.opacity;
    const {phase,root}=kit;
    const pass=phase.passes?.[0];
    label.renderOrder = pass?.opening ? captionOrder.below : captionOrder.above;
    plate.renderOrder = label.renderOrder-1;
    let magnify=phase.captionScale ?? 1;
    for (let round=0;round<3;round++) {
      label.scale.setScalar(magnify);
      if (correct && pass?.opening) beforeIce();
      else if (correct && !phase.folded && pass?.seat) atCrest(phase,pass,magnify);
      else atSummit(phase,root,magnify,correct);
      if (correct) layout(target);
      const missing=legible(kit,label.position,letters)/label.scale.x;
      if (missing<=1) break;
      magnify*=missing;
    }
  }
  prepareLayout(kit,view => { eye.copy(view); orient(true); });
  return rise => {
    label.visible = rise(x) > .01;
    altitude = y*rise(x);
    orient();
  };
}

export function illuminate(kit,lane,lines,ink,dominant,growth) {
  const { points,z,index } = lane;
  const byId = new Map(points.map(p=>[p.item.id,p]));
  const updateCaption = selectionLayer(kit,part=>{
    const point = byId.get(part.selected);
    return point ? caption(part,point,ink) : () => {};
  },(id,old)=>byId.has(id)||byId.has(old),kit.overlays);
  const quads = [...lines];
  const markers = new Map();
  let dense = false;
  for (let i=0;i<points.length;i++) {
    const p = points[i];
    if (p.item.value === null) continue;
    const space = Math.min(p.x-(points[i-1]?.x ?? -100),(points[i+1]?.x ?? 100)-p.x);
    const isolated = p.item.end == null && points[i-1]?.item.value == null && points[i+1]?.item.value == null;
    if (space < .96 && !isolated) {
      dense = true;
      continue;
    }
    markers.set(p.item.id,quads.length);
    quads.push({ a:p.x,b:p.x,low:p.y,high:p.y,item:p.item,bead:1 });
  }
  const extra = quads.length;
  if (dense) quads.push({ a:0,b:0,low:0,high:0,item:points[0].item,bead:1 });
  const geometry = new THREE.BufferGeometry();
  const position = new THREE.BufferAttribute(new Float32Array(quads.length*12),3).setUsage(THREE.DynamicDrawUsage);
  const mark = new THREE.BufferAttribute(new Float32Array(quads.length*12),3).setUsage(THREE.DynamicDrawUsage);
  const indices = [], uv = [];
  const risers = new THREE.BufferAttribute(new Float32Array(quads.length*12),3);
  const endpoints = kit.vertexMotion ? new THREE.BufferAttribute(new Float32Array(quads.length*12),3) : position;
  function upload(i) {
    const q = quads[i], vertical = +(!q.bead && q.a===q.b);
    for (let k=0;k<4;k++) {
      const j = i*4+k;
      risers.setXYZ(j,vertical,q.b,q.high);
      if (kit.vertexMotion) {
        endpoints.setXYZ(j,q.a,q.low,z);
        mark.setZ(j,k<2 ? 0 : 1);
      }
    }
  }
  for (const [i,q] of quads.entries()) {
    const k = i*4;
    indices.push(k,k+1,k+2,k+2,k+1,k+3);
    const start = q.bead ? -1 : q.a === q.b ? q.low : q.a;
    const end = q.bead ? 1 : q.a === q.b ? q.high : q.b;
    uv.push(start,-1,start,1,end,-1,end,1);
    const state = q.forecast || q.item.state === 'projected' ? 1 : q.item.state === 'partial' ? 2 : 0;
    for (let j=k; j<k+4; j++) mark.setXYZ(j,q.bead ?? 0,state,0);
    upload(i);
  }
  const footprint = new THREE.Box3();
  const point = new THREE.Vector3();
  for (const q of quads) {
    footprint.expandByPoint(point.set(q.a,q.low,z));
    footprint.expandByPoint(point.set(q.b,q.high,z));
  }
  for (const p of points) footprint.expandByPoint(point.set(p.x,p.y,z));
  footprint.min.y = 0;
  geometry.boundingSphere = footprint.getBoundingSphere(new THREE.Sphere());
  geometry.boundingSphere.radius += summitReach;
  geometry.setIndex(indices);
  geometry.setAttribute('uv',new THREE.Float32BufferAttribute(uv,2));
  geometry.setAttribute('mark',mark);
  geometry.setAttribute('riser',risers);
  geometry.setAttribute('position',endpoints);
  const eye = new THREE.Vector3(0,28,100);
  const mesh = new THREE.Mesh(geometry,glow(kit,lane,ink,dominant,growth,eye));
  if (kit.vertexMotion) {
    mesh.getVertexPosition = (i,target) => target.fromBufferAttribute(position,i);
    mesh.pickInputs=[eye,mesh.material.uniforms.overlook];
    mesh.invalidatePick=()=>{ pending=scale; };
  }
  mesh.name = 'Summit trace';
  mesh.matrixAutoUpdate = false;
  kit.detail?.(()=>{
    const zoom = kit.phase.closeup ?? 0;
    mesh.material.depthTest=zoom>.08;
    mesh.material.uniforms.overlook.value=1-THREE.MathUtils.smoothstep(zoom,.09,.84);
  });
  mesh.userData.light = true;
  let chosen, renewed = true;
  function updateMarker(i,bead) {
    const q = quads[i];
    q.bead = bead;
    const state = q.item.state === 'projected' ? 1 : q.item.state === 'partial' ? 2 : 0;
    for (let k=i*4;k<i*4+4;k++) mark.setX(k,bead).setY(k,state);
    if (kit.vertexMotion && i===extra) {
      upload(i);
      endpoints.needsUpdate = risers.needsUpdate = true;
    }
    mark.needsUpdate = true;
  }
  function select(id) {
    const focus = byId.get(id);
    const active = lane.count === 1 || !!focus || !id && index === 0;
    mesh.material.uniforms.dominant.value = Number(active);
    mesh.renderOrder = layers.held+.01*(index+(active ? 10 : 0));
    if (chosen !== undefined) {
      if (chosen === extra) quads[extra].low=quads[extra].high=0;
      updateMarker(chosen,1);
      renewed = true;
      chosen = undefined;
    }
    if (focus && focus.item.value !== null) {
      chosen = markers.get(id) ?? extra;
      if (chosen === extra) {
        const q = quads[extra];
        q.a=q.b=focus.x;
        q.low=q.high=focus.y;
        q.item=focus.item;
      }
      updateMarker(chosen,2);
      renewed = true;
    }
  }
  select(kit.selected);
  kit.onSelection?.(select);
  mesh.frustumCulled = false;
  kit.overlays.add(mesh);
  const quad = hit => quads[Math.floor(hit.faceIndex/2)];
  kit.pick(mesh,hit => quad(hit).item);
  mesh.raycast = (caster,hits) => {
    if (!mesh.visible || mesh.material.uniforms.overlook.value < .1) return;
    if (kit.vertexMotion && pending) project(pending);
    const candidates = [];
    THREE.Mesh.prototype.raycast.call(mesh,caster,candidates);
    let bead, segment;
    for (const hit of candidates) {
      const { x,y } = hit.uv;
      if (quad(hit).bead) {
        if (Math.hypot(x,y) < (quad(hit).bead === 2 ? .64 : .57) && (!bead || quad(hit).bead > quad(bead).bead
          || (quad(hit).bead === quad(bead).bead && hit.distance < bead.distance))) bead = hit;
      } else if (Math.abs(y) < .57 && (!segment || hit.distance < segment.distance)) segment = hit;
    }
    if (bead || segment) hits.push(bead ?? segment);
  };
  const vertices = position.array, attributes = kit.vertexMotion ? new Float32Array(mark.array.length) : mark.array;
  function orient() {
    const dz = eye.z-z;
    for (let i=0;i<quads.length;i++) {
      const q = quads[i], k = i*12;
      let x0=q.a, x1=q.b, y0=attributes[k+2], y1=attributes[k+8], z0=z, z1=z;
      let ex=0, ey=0, ez=0;
      if (y0===0 && y1===0) {
        x1=x0;
      } else {
        const dx=eye.x-x0, dy=eye.y-y0;
        if (q.bead) {
          const r=q.bead===2 ? summit : sample;
          const planar=Math.sqrt(dx*dx+dz*dz);
          const scale=planar>0 ? r/planar : 0;
          const ax=dz*scale, az=-dx*scale;
          x0-=ax;
          x1+=ax;
          z0-=az;
          z1+=az;
          const norm=1/(Math.sqrt(planar*planar+dy*dy)||1);
          ex=dy*az*norm;
          ey=(dz*ax-dx*az)*norm;
          ez=-dy*ax*norm;
        } else {
          const u=x1-x0, v=y1-y0;
          ex=-dz*v;
          ey=dz*u;
          ez=dx*v-dy*u;
          const scale=stroke/(Math.sqrt(ex*ex+ey*ey+ez*ez)||1);
          ex*=scale;
          ey*=scale;
          ez*=scale;
        }
      }
      vertices[k]=x0-ex;
      vertices[k+1]=y0-ey;
      vertices[k+2]=z0-ez;
      vertices[k+3]=x0+ex;
      vertices[k+4]=y0+ey;
      vertices[k+5]=z0+ez;
      vertices[k+6]=x1-ex;
      vertices[k+7]=y1-ey;
      vertices[k+8]=z1-ez;
      vertices[k+9]=x1+ex;
      vertices[k+10]=y1+ey;
      vertices[k+11]=z1+ez;
    }
    position.needsUpdate = true;
  }
  kit.prepareView(() => {
    mesh.matrix.copy(kit.terrain.matrix);
    mesh.matrixWorldNeedsUpdate = true;
    const local = kit.terrainEye;
    if (eye.distanceToSquared(local) < .0001) return;
    eye.copy(local);
    if (!kit.vertexMotion) orient();
    else pending = scale;
  });
  let last, pending, scale;
  return (rise,replay) => {
    updateCaption(rise);
    if (!renewed && replay !== undefined && last === replay) return;
    mesh.visible = rise(-35.38) > 0;
    renewed=false;
    last=replay;
    if (kit.vertexMotion) pending = scale = rise;
    else project(rise);
  };
  function project(rise) {
    pending = null;
    for (let i=0;i<quads.length;i++) {
      const q=quads[i],k=i*12;
      const y0=q.low*rise(q.a), y1=q.high*rise(q.b);
      attributes[k+2]=attributes[k+5]=y0;
      attributes[k+8]=attributes[k+11]=y1;
    }
    if (!kit.vertexMotion) mark.needsUpdate = true;
    orient();
  }
}
