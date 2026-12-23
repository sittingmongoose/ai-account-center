import * as THREE from 'three';

import { prism,glass } from './hour-crystal.js';

const singleBase=1.32, minimum=.215;
const spans={map:.26,city:12.5,day:10,dial:5.4};
const shapes={map:[2.49,2.17],city:[2.24,1.91],day:[1.84,1.94],dial:[2.18,2.18]};
export function hourPosition(mode,col,row) {
  if(mode==='dial') {
    const phase=col*Math.PI/12;
    return [26*Math.sin(phase),12.8-10.4*Math.cos(phase)];
  }
  return mode==='day' ? [(col-11.5)*2.78,15.6] : [1.92+(col-11.5)*2.71,4.14+2.52*row];
}

export function seawardRadius(mode) {
  const [width,depth]=shapes[mode];
  let radius=0;
  for(let i=0;i<24;i++){
    const [x,z]=hourPosition(mode,i,6);
    radius=Math.max(radius,Math.hypot(Math.abs(x)+width*.5,z+depth*.5));
  }
  return radius;
}

export function seawardEdge(mode) {
  return hourPosition(mode,0,6)[1]+shapes[mode][1]*.5;
}

export function dayChart({phase,root},front,fallback) {
  const [x,z]=hourPosition('day',23,0);
  const [width,depth]=shapes.day;
  const edge=seawardEdge('day');
  const top=singleBase+minimum+spans.day;
  function markerDepth(seat,y) {
    if(seat.y<=top || seat.z>=edge) return front;
    const slope=(edge-seat.z)/(seat.y-top);
    return edge+(top-y)*slope+(front-edge)*Math.hypot(1,slope);
  }
  phase.fitHours=(folded,sine,cosine)=>{
    root.position.z=26;
    const {config,scale,floorExtent}=phase;
    const halfStrip=config?.stripMm*.5;
    if (!folded || !floorExtent || !(halfStrip>0) || !(scale.value>0)) return;
    const seat=config.seat??fallback;
    const slope=(seat.z-halfStrip)/seat.y;
    const side=(x+width*.5)*sine;
    const rim=depth*.5*Math.abs(cosine);
    const rear=side+rim-z*cosine+top*slope;
    const lip=side+Math.max(z*cosine+rim,front*cosine);
    const axis=.5*front*cosine;
    const turn=Math.hypot(axis,.5*edge*sine)-axis;
    const crease=(halfStrip-root.parent.position.z)/scale.value+root.position.y*slope;
    const dock=floorExtent-depth-root.parent.position.z/scale.value;
    const size=Math.min(root.scale.x,(dock-crease)/(rear+lip),(dock-26)/(lip+turn));
    if (size>0) {
      root.scale.setScalar(size);
      root.position.z=Math.max(26+turn*size,crease+rear*size);
    }
  };
  return {markerDepth};
}

function roofs(tops,width,depth) {
  const corners=tops.flatMap(([x,z,y])=>[[-1,-1],[-1,1],[1,1],[1,1],[1,-1],[-1,-1]].flatMap(([u,v])=>[x+u*width/2,y,z+v*depth/2]));
  return new THREE.BufferGeometry().setAttribute('position',new THREE.Float32BufferAttribute(corners,3));
}

export function hourGlass(kit,light,first) {
  const {exhibit,root}=kit;
  const mode=exhibit.heatView ?? 'day';
  const one=mode==='day'||mode==='dial';
  const [width,depth]=shapes[mode];
  const known=i=>i.state!=='unavailable' && Number.isFinite(i.value) && i.value>=0;
  const maximum=exhibit.items.reduce((m,i)=>known(i)?Math.max(m,i.value):m,exhibit.max||0);
  const shape=prism();
  const limit=one?24:168;
  const base=one?singleBase:.66;
  const ratioOf=i=>known(i)?i.value/(maximum||1):-1;
  const heightOf=i=>Math.max(0,ratioOf(i))*spans[mode];
  const readings=new THREE.InstancedBufferAttribute(new Float32Array(limit*4),4);
  shape.setAttribute('reading',readings);
  const field=new THREE.InstancedMesh(shape,glass(kit,mode,light),limit);
  field.name={day:'Hourly totals',map:'Weekly totals',city:'City blocks',dial:'Day clock'}[mode];
  field.userData.unlit=true;
  field.userData.touchCenter=.5;
  field.userData.track=()=>roofs(exhibit.items.map(i=>[...hourPosition(mode,i.col,i.row),base+minimum+heightOf(i)]),width,depth);
  field.renderOrder=8;
  const cells=[];
  const draw=[];
  const transforms=field.instanceMatrix.array;
  let previous=-1;
  let direction=NaN;
  let span=depth;
  function matrices() {
    const t=previous;
    let count=0;
    for (const cell of draw) {
      if(t<=cell.delay) continue;
      const fill=cell.height*THREE.MathUtils.smootherstep(t,cell.delay,cell.delay+.42);
      const offset=count*16;
      transforms[offset]=width;
      transforms[offset+5]=minimum+fill;
      transforms[offset+10]=span;
      transforms[offset+12]=cell.x;
      transforms[offset+13]=base;
      transforms[offset+14]=cell.z;
      readings.setXYZW(count,cell.ratio,cell.focus,cell.state,cell.cached);
      field.userData.cells[count++]=cell.item;
    }
    field.userData.cells.length=count;
    field.visible=count>0;
    field.count=count;
    field.instanceMatrix.needsUpdate=true;
    readings.needsUpdate=true;
    field.boundingBox=field.boundingSphere=null;
  }
  field.userData.cells=[];
  function update(item) {
    light.litStone.value.set(...hourPosition(mode,item.col,item.row));
    cells.length=0;
    for(const i of exhibit.items) {
      if(one && i.row!==item.row) continue;
      const [x,z]=hourPosition(mode,i.col,i.row);
      const state={projected:1,partial:2,over:3}[i.state] ?? 0;
      const delay=.53*(i.col+(one?0:i.row*.5))/(one?23:26);
      cells.push({item:i,x,z,delay,ratio:ratioOf(i),state,height:heightOf(i),
        focus:Number(i.id===item.id),cached:Number(Boolean(i.cached||i.state==='cached'))});
    }
    draw.splice(0,draw.length,...cells);
    direction=NaN;
    matrices();
  }
  let dx,dz;
  function compare(a,b) {
    return (a.x-b.x)*dx+(a.z-b.z)*dz;
  }
  function sort(eye) {
    const heading=Math.atan2(eye.x,eye.z-11.);
    const range=kit.phase.config?.seat;
    const full=range&&mode==='dial'&&light.lift.value>0
      ? 1.84+.34*THREE.MathUtils.smoothstep(Math.hypot(range.y,range.z),212,300) : depth;
    if(Math.abs(heading-direction)<.015 && span===full) return;
    const resized=full!==span;
    span=full;
    direction=heading;
    dx=Math.sin(heading);
    dz=Math.cos(heading);
    for (let i=1;i<draw.length;i++) {
      if (compare(draw[i-1],draw[i])<=0) continue;
      draw.sort(compare);
      return matrices();
    }
    if (resized) matrices();
  }
  if (mode==='city') kit.prepareView(sort);
  kit.animate(t=>{
    if(t===previous) return;
    previous=t;
    matrices();
  });
  update(first);
  root.add(field);
  kit.pick(field,hit=>field.userData.cells[hit.instanceId]);
  return {field,update,cells,sort};
}
