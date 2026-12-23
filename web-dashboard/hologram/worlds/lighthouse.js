import { shineOnFrame } from './frame-flight.js';
import { faceWindow } from './scene-view.js';
import { skerries } from './skerries.js';
import { frameGulls } from './port-gulls.js';
import { whaleBreach } from './whale-breach.js';
import * as THREE from 'three';
import { defaultEye } from '../eye.js';
import { hourTick } from '../guides.js';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';
import { carvedGeometry,finishMaterial,sculpture } from './sculpture.js';
import { coastGlow,coastLight,rotatingOptic,seascape,shaft } from './coast-light.js';
import { headland } from './headland.js';
import { breakers } from './breakers.js';
import { seawall } from './seawall.js';
import { reflections } from './mirror.js';
import { atlantic } from './atlantic.js';
import { mariner } from './mariner.js';
import { dayChart,hourGlass,hourPosition } from './hour-glass.js';
import { legible,lettersOf } from './lettering.js';

const fallback=defaultEye();
const week=['Mo','Tu','We','Th','Fr','Sa','Su'];

function subtitles(kit,mode,field) {
  const frames=[];
  const front=mode==='day'?20.4:23.82;
  const row=mode==='day' ? dayChart(kit,front,fallback) : null;
  const orientation=new THREE.Matrix4();
  const center=new THREE.Vector3(0,mode==='dial'?11.5:13,0);
  const up=new THREE.Vector3(0,1,0);
  const viewUp=new THREE.Vector3();
  const readingSeat=new THREE.Vector3();
  function text(word,w,h,x,y,z,room,rows=1,col) {
    const height=rows>1?h*1.6:h, letters=lettersOf(word,w,height,.84,mode==='dial' ? 'plate' : 'readout');
    const mesh=kit.label(word,w,height,{color:'#f5fdff',background:mode==='dial'?'rgba(5,17,26,.7)':undefined,weight:710,size:.84,shadow:true,readout:true,fit:true});
    mesh.userData.light=true;
    if ((mode==='dial'||mode==='day') && col!=null) {
      const raycast=mesh.raycast;
      function marker(ray,hits) {
        if (field.visible && field.userData.cells.some(item=>item.col===col)) raycast.call(mesh,ray,hits);
      }
      mesh.userData.touchCenter=0;
      if (mode==='dial') {
        mesh.userData.overlay=true;
        mesh.raycast=marker;
      } else {
        mesh.raycast=()=>{};
        mesh.touchRaycast=marker;
      }
      kit.pick(mesh,()=>field.userData.cells.find(item=>item.col===col));
    } else mesh.raycast=()=>{};
    mesh.position.set(x,y,z);
    mesh.renderOrder=18;
    if(mesh.material) mesh.material.depthTest=false;
    kit.root.add(mesh);
    frames.push({mesh,anchor:mesh.position.clone(),h,letters,room});
  }
  if(mode==='map'||mode==='city') {
    week.forEach((word,i)=>text(word,3.94,2.48,-33.1,.9,hourPosition(mode,0,i)[1],1/.84));
  }
  for (let i=0;i<4;i++) {
    const col=i*6;
    const word=hourTick(kit.exhibit.items,col);
    const [x,z]=hourPosition(mode,col,0);
    const dial=mode==='dial';
    const anchor=dial? [x*1.224,i===0?8.76:i===2?1.04:2.41,i===0?2.74:i===2?26.63:z] :
      [x+(i===0?1.44:0),.91,front];
    const height=dial ? [2.42,1.79,1.22,1.79][i] : 1.98;
    const aspect=dial ? [2.52,2.4,3.51,2.4][i] : 3.51;
    const lines=word.split('\n');
    const width=dial ? aspect : Math.max(aspect,...lines.map(line=>line.length*.48));
    text(word,height*width,height,...anchor,Infinity,lines.length,col);
  }
  kit.prepareView(eye=>{
    viewUp.setFromMatrixColumn(orientation.lookAt(eye,center,up),1);
    const c=kit.phase.config;
    const day=row && kit.phase.folded && c?.tabletop;
    if(day) {
      kit.root.worldToLocal(readingSeat.copy(c.seat??fallback));
    }
    for(const {mesh,anchor,h,letters,room} of frames) {
      const scale=kit.phase.folded && mode==='dial' ? 1.27 : 1;
      mesh.position.copy(anchor);
      if(day) mesh.position.z=row.markerDepth(readingSeat,anchor.y);
      mesh.scale.setScalar(kit.period?.(mesh.position,viewUp,h)??Math.max(scale,Math.min(room,legible(kit,mesh.position,letters))));
      if (mesh.material) mesh.material.opacity=kit.phase.captions??1;
      if (!faceWindow(kit,mesh)) mesh.quaternion.setFromRotationMatrix(orientation.lookAt(eye,mesh.position,viewUp));
    }
  });
  kit.animate(t=>{
    for(const {mesh} of frames) mesh.visible=t>.32;
  });
  return frames.map(({mesh})=>mesh);
}

export function lighthouse(kit) {
  const {root,exhibit,selected}=kit;
  const items=exhibit.items;
  const first=items.find(i=>i.id===selected) ?? items[0];
  if (!first) return;
  const sunlight=coastLight(kit,first.col);
  const {light}=sunlight;
  seascape(kit,light);
  const details=carvedGeometry(kit,'Lighthouse',artwork.beacon);
  const steel=finishMaterial(kit,'COAST',{
    ...light,sky:light.trade,coastSun:light.towerSun,
    stoneColor:{value:kit.textures?.acquire?.('lime') ?? null},
    stoneRelief:{value:kit.textures?.acquire?.('lime-relief') ?? null},
  });
  rotatingOptic(steel);
  const building=sculpture(kit,details,steel,'Lighthouse');
  details.boundingSphere=new THREE.Sphere(new THREE.Vector3(0,3.8,0),7.35);
  building.position.set(-5,9.52,-9);
  building.userData.crosses=true;
  const land=new THREE.Group();
  land.name='Cape';
  land.position.set(1.35,0,2.43);
  land.scale.set(1.27,1.36,1.27);
  root.add(land);
  building.scale.setScalar(4.35);
  headland({...kit,root:land},light);
  root.traverse(node=>{
    if (node.isMesh && !node.material.transparent) node.layers.enable(reflections);
  });
  kit.animate(t=>{
    const rise=THREE.MathUtils.smootherstep(t,.03,.52);
    building.visible=rise>0;
    const scale=4.35*Math.max(.002,rise);
    building.scale.set(scale*1.27,scale,scale*1.27);
    building.position.y=9.52*rise;
  });
  const mode=exhibit.heatView ?? 'day';
  if (mode==='day'||mode==='dial') {
    seawall(kit,light,mode);
    for (const name of ['Basalt seawall','Hour vents']) root.getObjectByName(name).userData.crosses=true;
  }
  const bars=hourGlass(kit,light,first);
  const lift=mode==='dial' ? artwork.tideClock({
    ...architecture,Group:THREE.Group,MathUtils:THREE.MathUtils,
  },kit,light,reflections,bars.field,bars.sort) : kit;
  bars.field.layers.enable(reflections);
  const ticks=subtitles(lift,mode,bars.field);
  const indicate=mode==='dial' ? mariner(lift,light,first,ticks) : null;
  const skerryScale=skerries(kit,light,reflections);
  const convoy=artwork.coast.convoy({Vector3:THREE.Vector3,Vector4:THREE.Vector4},kit);
  atlantic(kit,light,convoy.wakes,skerryScale);
  artwork.cutters(architecture,kit,light,reflections,convoy);
  const surf=new THREE.Group();
  surf.name='Western reef';
  surf.position.set(-.3,0,1.35);
  surf.scale.set(1.34,1.91,1.27);
  root.add(surf);
  breakers({...kit,root:surf},light);
  const {sun,daylight,twilight}=light;
  whaleBreach(kit,light);
  frameGulls(kit,{uniforms:{sun,daylight,twilight},light:coastGlow});
  const beam=shaft(kit,light,building);
  beam.layers.enable(reflections);
  const lens={node:beam,color:[1,.86,.6],level:0};
  Object.assign(kit.phase,{beam,ground:0});
  shineOnFrame(kit.phase,lens);
  kit.prepareView(eye=>{
    const {daylight,sweepAngle}=light,x=eye.x-beam.position.x,z=eye.z-beam.position.z;
    const facing=Math.max(0,(x*Math.cos(sweepAngle.value)+z*Math.sin(sweepAngle.value))/Math.hypot(x,z));
    lens.level=Number(beam.visible)*(1-daylight.value)*(.4+1.5*facing**24);
  });
  kit.hours={
    get changing(){return sunlight.changing;},
    advance(delta) {
      if (!sunlight.changing) return false;
      const active=sunlight.advance(delta);
      indicate?.pointHand();
      return active;
    },
    select(chart,id) {
      if(chart.items!==items || chart.heatView!==exhibit.heatView) return false;
      const hour=items.find(i=>i.id===id);
      if (!hour) return false;
      bars.update(hour);
      indicate?.select(hour);
      sunlight.set(hour.col);
      return true;
    },
  };
}
