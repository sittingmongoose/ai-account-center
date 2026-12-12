import * as THREE from 'three';

import { prism,glass } from './hour-crystal.js';

const spans={map:.26,city:12.5,day:10,dial:5.4};
const shapes={map:[2.49,2.17],city:[2.24,1.91],day:[1.84,1.94],dial:[2.18,2.18]};
export function hourPosition(mode,col,row) {
  if(mode==='dial') {
    const phase=col*Math.PI/12;
    return [26*Math.sin(phase),12.8-10.4*Math.cos(phase)];
  }
  return mode==='day' ? [(col-11.5)*2.78,15.6] : [1.92+(col-11.5)*2.71,4.14+2.52*row];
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
  const readings=new THREE.InstancedBufferAttribute(new Float32Array(limit*4),4);
  shape.setAttribute('reading',readings);
  const field=new THREE.InstancedMesh(shape,glass(kit,mode,light),limit);
  field.name={day:'Hourly totals',map:'Weekly totals',city:'City blocks',dial:'Day clock'}[mode];
  field.userData.unlit=true;
  field.renderOrder=8;
  const cells=[];
  const draw=[];
  const transform=new THREE.Matrix4();
  let previous=-1;
  let direction=NaN;
  function matrices() {
    const t=previous;
    let count=0;
    for (const cell of draw) {
      if(t<=cell.delay) continue;
      const fill=cell.height*THREE.MathUtils.smootherstep(t,cell.delay,cell.delay+.42);
      transform.makeScale(width,.215+fill,depth).setPosition(cell.x,one?1.32:.66,cell.z);
      field.setMatrixAt(count,transform);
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
      const ratio=known(i)?i.value/(maximum||1):-1;
      const state={projected:1,partial:2,over:3}[i.state] ?? 0;
      const delay=.53*(i.col+(one?0:i.row*.5))/(one?23:26);
      cells.push({item:i,x,z,delay,ratio,state,height:Math.max(0,ratio)*spans[mode],
        focus:Number(i.id===item.id),cached:Number(Boolean(i.cached||i.state==='cached'))});
    }
    draw.splice(0,draw.length,...cells);
    direction=NaN;
    matrices();
  }
  kit.prepareView(eye=>{
    if(mode==='map'||mode==='day') return;
    const heading=Math.atan2(eye.x,eye.z-11.);
    if(Math.abs(heading-direction)<.015) return;
    direction=heading;
    const x=Math.sin(heading),z=Math.cos(heading);
    draw.sort((a,b)=>(a.x-b.x)*x+(a.z-b.z)*z);
    matrices();
  });
  kit.animate(t=>{
    if(t===previous) return;
    previous=t;
    matrices();
  });
  update(first);
  root.add(field);
  kit.pick(field,hit=>field.userData.cells[hit.instanceId]);
  return {field,update,cells};
}
