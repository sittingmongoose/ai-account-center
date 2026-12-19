import * as THREE from 'three';
import { lanternYaw, surveyTurn } from './choreography.js';

const views = {
  skyline: [28,11,5.6,.69,.138,8.2],
  columns: [25,-7.1,2.65,.25,.228,14],
  ribbon: [11.87,19.4,5.2,-.34,.197,11.2],
  ring: [-2,-86,1.38,.178,.127,47],
  stack: [-8,6,1.519,-.27,.177,17],
  beams: [-24,27,5.72,.48,.25,10.5],
  deck: [0,0,2.42,.095,.22,28],
  heat: [-5,-9,1.75,.23,.125,33],
};

const chaletTurn=-.78;

function chaletPitch(angle,close) {
  const ridge=THREE.MathUtils.smoothstep(-Math.cos(angle),-.34-.64*close,.35-.32*close);
  const station=THREE.MathUtils.smoothstep(Math.sin(angle+.75),-.012-.68*close*close,0.628-.598*close);
  return .51+(.68+.19*close)*ridge+(.511+.245*close*close)*station*(1-ridge);
}

function harborPitch(angle,close) {
  const lane=THREE.MathUtils.smoothstep(-Math.sin(angle),.08,.71);
  const port=THREE.MathUtils.lerp(.27*THREE.MathUtils.smoothstep(Math.sin(angle),.48,.85),.5,THREE.MathUtils.smoothstep(close,.22,1));
  return .42+.1*THREE.MathUtils.smoothstep(-Math.cos(angle),-.08,.63)+port+(.38+.16*close-port)*lane;
}

function coastPitch(lean,panel) {
  return .52+.76*THREE.MathUtils.smoothstep(lean-panel,.64,1.37);
}

export function lighthouseScale(config,size,lift,inset) {
  const y=config.seat?.y??config.eyeY??260,z=config.seat?.z??config.eyeZ??350;
  const lean=Math.atan2(y,z);
  const panel=((config.angle??105)-90)*Math.PI/180;
  const distance=Math.hypot(y,z);
  const depth=y*Math.sin(panel)+z*Math.cos(panel);
  const half=(config.widthMm??110.93)*.48;
  const room=(config.heightMm??157.72)*((config.hinge??.5)-(size.top||0)/size.height)-1.5;
  const pitch=inset===undefined ? coastPitch(lean,panel) : lean;
  const center=26-(inset??0);
  const c=Math.cos(panel-lean+pitch),s=Math.sin(panel-lean+pitch);
  function limit(h,r) {
    const top=h+10.2*lift;
    const reach=top*s+center*c;
    const rise=distance*(top*Math.cos(pitch)-(center-r)*Math.sin(pitch))/Math.max(15,room);
    const spread=depth*r/half+115*(Math.abs(reach)+r*Math.abs(c))/half;
    return depth/Math.max(1,reach+r*Math.abs(c)+Math.max(rise,spread));
  }
  if(inset!==undefined) return Math.min(limit(69.4,10.4),limit(65.7,15));
  function ceiling(eyeY,eyeZ) {
    const eye=Math.atan2(eyeY,eyeZ);
    const incline=THREE.MathUtils.clamp(lean-pitch,eye-1.38,eye-.21);
    const a=eyeZ+room*Math.sin(panel),b=room*Math.cos(panel)-eyeY;
    const gain=a*Math.cos(incline)-b*Math.sin(incline);
    const along=a*Math.sin(incline)+b*Math.cos(incline);
    const edge=Math.max(89*gain+2.3*Math.abs(along),87*gain+7.9*Math.abs(along));
    return room*(eyeY*Math.sin(panel)+eyeZ*Math.cos(panel))/Math.max(1,edge+10.2*lift*gain+center*along);
  }
  const low=Math.max(80,y-40),near=Math.max(120,z-32);
  return Math.min(limit(89,1),limit(84,9),limit(76,10.4),
    ceiling(low,near),ceiling(low,z+32),ceiling(y+40,near),ceiling(y+40,z+32));
}

export function locationView(rig) {
  const [x,z,zoom,turn,pitch,level]=views[rig.kind];
  const boat=rig.kind==='beams' && rig.root.getObjectByName('Harbor tug');
  const overlays=[];
  const lanterns=[];
  rig.root.traverse(n=>{
    if (n.userData.overlay || n.isLine || n.userData.text !== undefined && rig.kind!=='deck' && !n.userData.inscription) overlays.push(n);
    if (n.userData.motionId && rig.kind==='deck') lanterns.push(n);
  });
  const alpine=rig.kind==='ribbon', coast=rig.kind==='heat', grain=rig.kind==='columns';
  let showing=true, tilt=0, close=0;
  return {
    pitch,level,
    incline(passes,amount) {
      if (!tilt || passes.length!==2) return;
      const {y,z}=passes[0].camera.position;
      const pitch=grain ? .97 : coast ? coastPitch(tilt,((rig.phase.config.angle??105)-90)*Math.PI/180)
        : boat ? harborPitch(rig.root.rotation.y,close)
        : chaletPitch(rig.root.rotation.y+(1-amount)*chaletTurn,close);
      const elevation=Math.atan2(y,z);
      const angle=amount*THREE.MathUtils.clamp(tilt-pitch,elevation-1.38,elevation-.21);
      const c=Math.cos(angle),s=Math.sin(angle);
      for (const {camera} of passes) {
        camera.position.y=y*c-z*s;
        camera.position.z=z*c+y*s;
        camera.rotation.x+=angle;
        camera.updateMatrixWorld();
      }
    },
    place(amount,folded) {
      if (showing !== (amount<.08)) {
        showing=amount<.08;
        for (const node of overlays) {
          if (showing) node.layers.enable(0);
          else node.layers.disable(0);
        }
      }
      const root=rig.root;
      rig.phase.closeup=amount;
      const main=lanterns.length && lanterns.reduce((a,b)=>a.scale.x>b.scale.x?a:b);
      const config=rig.phase.config;
      const tabletop=folded && config?.tabletop;
      const farm=tabletop && grain;
      const inspect=tabletop && (boat || alpine || coast || grain);
      let clearance=0;
      tilt=0;
      if (inspect) {
        const y=config.seat?.y??config.eyeY??260,z=config.seat?.z??config.eyeZ??350;
        tilt=Math.atan2(y,z);
        const distance=Math.hypot(y,z);
        close=THREE.MathUtils.smoothstep(443-distance,0,249);
        if (alpine) clearance=8.02*THREE.MathUtils.smoothstep(266-distance,0,74);
      }
      const lead=tabletop && boat ? .82 : 0;
      const focusX=farm ? -1.1 : boat ? boat.position.x+lead*Math.cos(boat.rotation.y) : main ? main.position.x : x;
      const volcano=rig.kind==='ring';
      const focusZ=farm ? .6 : volcano && folded ? -30.6 : boat ? boat.position.z-lead*Math.sin(boat.rotation.y) : main ? main.position.z : z+(rig.orbit?.position.z??0);
      const height=farm ? Math.min(2.24,2.36*root.scale.x) : inspect ? (boat ? 6.22 : coast ? 1.72 : 5.6) : folded && rig.kind==='deck' ? 1.55 : folded && volcano ? 1.29 : zoom;
      const scale=root.scale.x*Math.exp(amount*Math.log(inspect ? height/root.scale.x : height));
      root.scale.setScalar(scale);
      root.rotation.y+=amount*(alpine&&inspect ? chaletTurn : farm ? .788 : boat && tabletop ? .29 : turn);
      const yaw=main && folded && rig.phase.floorExtent ? lanternYaw(root.rotation.y,rig.phase.config) : root.rotation.y;
      const c=volcano ? 1 : Math.cos(yaw),s=volcano ? 0 : Math.sin(yaw);
      root.position.x=-scale*amount*(c*focusX+s*(focusZ+clearance));
      root.position.z=26-scale*amount*(c*focusZ-s*focusX);
      if (rig.kind==='stack' && folded) root.position.z-=14*(1-amount)*surveyTurn(yaw);
      if (boat && tabletop) root.position.z+=19*amount;
      if (alpine && inspect) root.position.z-=(11-4.8*close)*amount;
    },
  };
}

export function inspection() {
  let amount=0, progress=0, target=0;
  let location, current;
  function reset() {
    if (current && amount) {
      location.place(0,false);
      current.root.position.set(0,0,26);
      current.root.scale.setScalar(current.stance?.width ?? 1);
      current.root.rotation.y=current.stance?.turn ?? 0;
    }
    current=location=undefined;
    target=amount=progress=0;
  }
  return {
    get changing() { return progress !== target; },
    get progress() { return amount; },
    get view() { return location; },
    advance(rig,on,delta) {
      if (current!==rig) {
        if (!rig) return reset();
        current=rig;
        location=locationView(rig);
      }
      target=Number(Boolean(on));
      const distance=target-progress;
      const step=delta>=500 ? 1 : Math.min(70,delta)/(on?1360:940);
      progress+=Math.sign(distance)*Math.min(Math.abs(distance),step);
      amount=THREE.MathUtils.smootherstep(progress,0,1);
      return amount;
    },
    reset,
  };
}
