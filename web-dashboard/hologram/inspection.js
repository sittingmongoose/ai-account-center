import * as THREE from 'three';
import { lanternYaw, rackTurn, surveyTurn } from './choreography.js';
import { defaults, displayWindow, foldedTravel, manualBounds, nearWindowDepth, seatBounds, viewerTravel } from './eye.js';
import { baseLanding, glassLanding, subjectBody, subjectCentre } from './subject.js';
import { tilts } from './projection.js';
import { larger } from './steady-turn.js';

const views = {
  skyline: [28,11,5.6,.69,.39,8.2],
  columns: [25,-7.1,2.65,.25,.228,14],
  ribbon: [11.87,19.4,5.2,-.34,.51,11.2],
  ring: [-2,-86,1.38,.178,.127,47],
  stack: [-8,6,1.519,-.27,.177,17],
  beams: [-24,27,5.72,.48,.25,10.5],
  deck: [0,0,2.42,.095,.22,28],
  heat: [-5,-9,1.75,.23,.125,33],
};

const windowStations = {
  skyline: { turn: -.84, fill: .895, rise: -.05 },
  columns: { turn: -.5, aside: .22, fill: .91, rise: -.055, hero: -.8 },
  ribbon: { turn: -1.04, aside: -.24 },
  ring: { turn: 0, subject: 'Caldera', aside: .03, fill: .82, rise: -.09 },
  stack: { turn: .55, aside: .3 },
  beams: { turn: .48, fill: 1.23 },
  deck: { turn: .8, aside: -.3, fill: 1.2, rise: -.04 },
  heat: { turn: .23 },
};

const captionsGone=.08;

const chaletTurn=-.78;
const manualDescent=Math.atan2(defaults.eyeY,defaults.eyeZ)-Math.atan2(manualBounds.y[0],manualBounds.z[1]);

function overRidge(angle,close) {
  const ridge=THREE.MathUtils.smoothstep(-Math.cos(angle),-.34-.64*close,.35-.32*close);
  const station=THREE.MathUtils.smoothstep(Math.sin(angle+.75),-.012-.68*close*close,0.628-.598*close);
  return (.68+.19*close)*ridge+(.511+.245*close*close)*station*(1-ridge);
}

function chaletPitch(turned,home,close,descent) {
  const within=.8*Math.abs(overRidge(home,close)-descent);
  return views.ribbon[4]+larger(overRidge(turned+home,close),descent,within);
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

export function anchoredSea(rig) {
  return Boolean(rig?.sky?.uniforms?.waterLevel && rig?.sky?.uniforms?.horizonRays);
}

export function seaRate(on,delta) {
  return delta>=500 ? 1 : Math.min(70,delta)/(on?1360:940);
}

const stationLimit=THREE.MathUtils.degToRad(88);

function towerClearance(rig) {
  const towers=[];
  for (const tower of rig.targets.keys()) {
    if (!tower.userData.roofY) continue;
    for (const {geometry} of tower.children) {
      if (!geometry) continue;
      if (!geometry.boundingBox) geometry.computeBoundingBox();
      const box=geometry.boundingBox.clone().translate(tower.position);
      towers.push({box,centre:box.getCenter(new THREE.Vector3())});
    }
  }
  const target=new THREE.Vector3();
  return (bounds,home,pitch,limit,reserve=0)=>{
    if (bounds.isEmpty() || pitch>=limit) return 0;
    bounds.getCenter(target);
    const yaw=rig.root.rotation.y, c=Math.cos(yaw), s=Math.sin(yaw);
    const ch=Math.cos(home), sh=Math.sin(home);
    let clear=1;
    for (const {box,centre} of towers) {
      const x=centre.x-target.x, z=centre.z-target.z;
      const front=c*z-s*x;
      const bearing=Math.atan2(Math.abs(c*x+s*z),front);
      const approach=Math.min(Math.PI/2+reserve,Math.atan2(Math.abs(ch*x+sh*z),ch*z-sh*x));
      if (bearing>=approach) continue;
      const dx=Math.max(0,box.min.x-bounds.max.x,bounds.min.x-box.max.x);
      const dz=Math.max(0,box.min.z-bounds.max.z,bounds.min.z-box.max.z);
      const elevation=Math.atan2(box.max.y-bounds.min.y,Math.hypot(dx,dz));
      const rise=THREE.MathUtils.clamp((elevation-pitch)/(limit-pitch),0,1);
      const span=Math.abs(z)*(box.max.x-box.min.x)+Math.abs(x)*(box.max.z-box.min.z);
      const radius=Math.atan2(span,2*(x*x+z*z));
      const silhouette=Math.min(approach*.7,radius+reserve);
      clear*=1-rise*(1-THREE.MathUtils.smoothstep(bearing,silhouette,approach));
    }
    return 1-clear;
  };
}

export function locationView(rig) {
  const [x,z,zoom,turn,pitch,level]=views[rig.kind];
  const bodies=subjectBody(rig);
  const boat=rig.kind==='beams' && bodies[0];
  const overlays=[];
  const lanterns=[];
  rig.root.traverse(n=>{
    if (n.userData.overlay || n.isLine || n.userData.text !== undefined && rig.kind!=='deck' && !n.userData.inscription) overlays.push(n);
    if (n.userData.motionId && rig.kind==='deck') lanterns.push(n);
  });
  const alpine=rig.kind==='ribbon', coast=rig.kind==='heat', grain=rig.kind==='columns';
  const seaLine=anchoredSea(rig) && Boolean(rig.phase.settledSubject?.length);
  let showing=true, tilt=0, close=0, holding=0;
  const eye=new THREE.Vector3(), point=new THREE.Vector3(), shift=new THREE.Vector3(), centre=new THREE.Vector3(), across=new THREE.Vector3(1,0,0);
  const bounds=new THREE.Box3(), corners=Array.from({length:8},()=>new THREE.Vector3());
  const canopy=rig.kind==='skyline' && rig.root.getObjectByName('West Hall glazing');
  const stationRise=canopy && towerClearance(rig);
  const offset=canopy && new THREE.Vector3();
  let stationTilt=0;
  const candidates=(canopy ? [canopy] : bodies).map(node=>[node]);
  const station=windowStations[rig.kind];
  const staged=station.subject ? rig.root.getObjectsByProperty('name',station.subject).map(node=>[node]) : [];
  const uprightTurn=canopy ? station.turn : turn;
  const levelTurn=alpine ? chaletTurn : uprightTurn;
  const windowFrame={...station,centre,corners,pitch,tilt:tilts.close};
  let windowTurn=levelTurn;
  let framed=false;
  const toWorld=new THREE.Matrix4(), rack=new THREE.Matrix4(), candidateBounds=new THREE.Box3();
  function clearTowers(home,level) {
    return THREE.MathUtils.lerp(level,tilts.steepest,stationRise(bounds,home,level,tilts.steepest));
  }
  function frameWindow(main) {
    const {root}=rig;
    rig.phase.poseSubject?.();
    bounds.makeEmpty();
    windowFrame.swing=rig.phase.swing;
    let transform;
    if (main) {
      const facing=rackTurn(rig.phase.swing,rig.phase.config,rig.phase.closeup);
      transform=rack.makeRotationY(facing);
      windowFrame.swing+=facing;
      const scale=main.scale.x;
      bounds.min.set(-10,-17,-9).multiplyScalar(scale).add(main.position);
      bounds.max.set(10,15,9).multiplyScalar(scale).add(main.position);
    } else if (rig.phase.inspectionBounds && !(staged.length && rig.phase.config.tabletop)) {
      transform=rig.phase.inspectionBounds(bounds);
    } else {
      let nearest=Infinity;
      for (const candidate of staged.length ? staged : candidates) {
        subjectCentre(root,candidate,x,z,Infinity,point,candidateBounds);
        const distance=(point.x-x)**2+(point.z-z)**2;
        if (distance>=nearest || candidateBounds.isEmpty()) continue;
        nearest=distance;
        bounds.copy(candidateBounds);
      }
      if (canopy && !bounds.isEmpty()) {
        bounds.min.y=0;
        bounds.expandByScalar(1);
      }
    }
    if (bounds.isEmpty()) return;
    if (stationRise) {
      windowFrame.pitch=clearTowers(windowTurn,pitch);
      windowFrame.tilt=clearTowers(windowTurn,tilts.close);
    }
    root.position.x=0;
    if (!rig.phase.fitHours) root.position.z=26;
    root.updateWorldMatrix(true,false);
    toWorld.copy(root.matrixWorld);
    if (transform) toWorld.multiply(transform);
    bounds.getCenter(centre).applyMatrix4(toWorld);
    for (let i=0;i<8;i++) {
      corners[i].set(i&1?bounds.max.x:bounds.min.x,i&2?bounds.max.y:bounds.min.y,i&4?bounds.max.z:bounds.min.z).applyMatrix4(toWorld);
    }
    framed=true;
  }
  const rawPos=new THREE.Vector3(), rawScale=new THREE.Vector3();
  const saved=(rig.phase.settledSubject ?? []).map(()=>({
    position:new THREE.Vector3(), scale:new THREE.Vector3(), quaternion:new THREE.Quaternion(),
  }));
  function inclination(amount,y,z) {
    if (!tilt) return 0;
    if (stationRise) return -amount*stationTilt;
    const pitch=grain ? .97 : coast ? coastPitch(tilt,((rig.phase.config.angle??105)-90)*Math.PI/180)
      : boat ? harborPitch(rig.root.rotation.y,close)
      : windowFrame.pitch;
    const elevation=Math.atan2(y,z);
    return amount*THREE.MathUtils.clamp(tilt-pitch,elevation-1.38,elevation-.21);
  }
  function toLanding(v,root,world,angle) {
    v.applyMatrix4(root.matrix);
    if (world) v.applyMatrix4(world.matrix);
    return v.applyAxisAngle(across,-angle);
  }
  function land(amount,config,subject,tiltAmount=amount,box=null) {
    const root=rig.root, world=root.parent;
    eye.set(config.seat?.x??0,config.seat?.y??config.eyeY??260,config.seat?.z??config.eyeZ??350);
    if (stationRise) tilt=Math.atan2(eye.y,eye.z);
    const lift=stationRise ? stationRise(bounds,turn,tilt,stationLimit,
      Math.atan2(seatBounds.x[1],Math.hypot(eye.y,eye.z)*Math.cos((stationLimit+tilt)/2))) : 0;
    stationTilt=lift*(stationLimit-tilt);
    const angle=inclination(tiltAmount,eye.y,eye.z);
    rig.phase.inspectionAngle=angle;
    root.updateMatrix();
    world?.updateMatrix();
    toLanding(point.copy(subject),root,world,angle);
    if (lift) {
      const height=config.heightMm??defaults.heightMm;
      const floor=height*(1-(config.hinge??defaults.hinge));
      const extent=rig.phase.floorExtent*rig.phase.scale.value;
      const reserved=Number.isFinite(extent) ? Math.max(0,floor-extent) : 0;
      const opening=config.angle??defaults.angle;
      const inset=reserved/2+(config.bendRadius??0)*Math.tan((180-opening)*Math.PI/360);
      offset.set(0,0,inset).sub(point).multiplyScalar(lift);
      point.add(offset);
    }
    if (box) {
      for (let i=0;i<8;i++) {
        toLanding(corners[i].set(i&1?box.max.x:box.min.x,i&2?box.max.y:box.min.y,i&4?box.max.z:box.min.z),root,world,angle);
        if (lift) corners[i].add(offset);
      }
      baseLanding(point,corners,eye,config.angle??105,shift);
    } else glassLanding(point,eye,config.angle??105,shift);
    if (lift) shift.add(offset);
    shift.applyAxisAngle(across,angle);
    root.position.addScaledVector(shift,amount/(world?.scale.x||1));
  }
  function applyPose(amount,folded,tiltAmount) {
    const root=rig.root;
    rig.phase.closeup=amount;
    const main=lanterns.length && lanterns.reduce((a,b)=>a.scale.x>b.scale.x?a:b);
    const config=rig.phase.config;
    const tabletop=folded && config?.tabletop;
    const farm=tabletop && grain;
    const inspect=tabletop && (boat || alpine || coast || grain);
    let clearance=0;
    tilt=0;
    framed=false;
    const calibrated=amount && displayWindow(config);
    if (calibrated) windowTurn=config.tabletop ? station.turn : levelTurn;
    if (alpine && !folded) {
      const descent=calibrated ? Math.atan2(viewerTravel.y,nearWindowDepth(config.eyeZ??defaults.eyeZ)) : manualDescent;
      const home=calibrated ? windowTurn : turn;
      windowFrame.pitch=chaletPitch(root.rotation.y,home,0,descent);
      windowFrame.tilt=tilts.close+overRidge(root.rotation.y+home,0);
    }
    if (calibrated) {
      const yaw=root.rotation.y;
      root.rotation.y+=amount*windowTurn;
      frameWindow(main);
      if (framed) return;
      root.rotation.y=yaw;
    }
    if (inspect) {
      const y=config.seat?.y??config.eyeY??260,z=config.seat?.z??config.eyeZ??350;
      tilt=Math.atan2(y,z);
      const distance=Math.hypot(y,z);
      close=THREE.MathUtils.smoothstep(443-distance,0,249);
      if (alpine) {
        const low=Math.max(seatBounds.y[0],y-foldedTravel.y);
        const far=Math.min(seatBounds.z[1],z+foldedTravel.retreat);
        windowFrame.pitch=chaletPitch(root.rotation.y,chaletTurn,close,tilt-Math.atan2(low,far));
        clearance=8.02*THREE.MathUtils.smoothstep(266-distance,0,74);
      }
    }
    const lead=tabletop && boat ? .82 : 0;
    const subject=folded ? rig.phase.inspectionAnchor?.() : null;
    const focusX=farm ? -1.1 : subject ? subject.x : boat ? boat.position.x+lead*Math.cos(boat.rotation.y) : main ? main.position.x : x;
    const volcano=rig.kind==='ring';
    const focusZ=farm ? .6 : subject ? subject.z : volcano && folded ? -30.6 : boat ? boat.position.z-lead*Math.sin(boat.rotation.y) : main ? main.position.z : z+(rig.orbit?.position.z??0);
    const height=farm ? 2.24/larger(1,2.24/(2.36*root.scale.x),.05) : inspect ? (boat ? 6.22 : coast ? 1.72 : 5.6) : folded && rig.kind==='deck' ? 1.55 : folded && volcano ? (subject ? 1.61 : 1.29) : zoom;
    const scale=root.scale.x*Math.exp(amount*Math.log(inspect ? height/root.scale.x : height));
    const closest=inspect || stationRise ? height : root.scale.x*height;
    const reach=(config?.widthMm??110.93)/2/closest;
    const lever=subject ? scale-root.scale.x : scale*amount;
    root.scale.setScalar(scale);
    root.rotation.y+=amount*(alpine&&inspect ? chaletTurn : farm ? .788 : boat && tabletop ? .29 : folded ? turn : uprightTurn);
    if (stationRise && !folded) {
      subjectCentre(root,bodies,x,z,reach,point,bounds);
      windowFrame.pitch=clearTowers(uprightTurn,pitch);
    }
    const yaw=main && folded && rig.phase.floorExtent ? lanternYaw(root.rotation.y,rig.phase.config) : root.rotation.y;
    const c=volcano ? 1 : Math.cos(yaw),s=volcano ? 0 : Math.sin(yaw);
    root.position.x=-lever*(c*focusX+s*(focusZ+clearance));
    const rowOffset=rig.phase.fitHours ? root.position.z-26 : 0;
    root.position.z=26+rowOffset*(1-amount)-lever*(c*focusZ-s*focusX);
    if (rig.kind==='stack' && folded) root.position.z-=14*(1-amount)*surveyTurn(yaw);
    if (boat && tabletop) root.position.z+=19*amount;
    if (alpine && inspect) root.position.z-=(11-4.8*close)*amount;
    if (amount && (inspect || tabletop && bodies.length)) {
      rig.phase.poseSubject?.();
      const standing=!!config.closeupBase;
      land(amount,config,subjectCentre(root,bodies,focusX,focusZ,reach,centre,standing || stationRise ? bounds : undefined),
        tiltAmount,standing && !bounds.isEmpty() ? bounds : null);
    }
  }
  return {
    get pitch() { return windowFrame.pitch; },
    level,
    get windowFrame() { return framed ? windowFrame : null; },
    get holding() { return holding; },
    incline(passes) {
      const effective=Math.max(rig.phase.closeup,holding);
      if (!tilt || !effective || passes.length!==2) return;
      const {y,z}=passes[0].camera.position;
      const angle=inclination(effective,y,z);
      const c=Math.cos(angle),s=Math.sin(angle);
      for (const {camera} of passes) {
        camera.position.y=y*c-z*s;
        camera.position.z=z*c+y*s;
        camera.rotation.x+=angle;
        camera.updateMatrixWorld();
      }
    },
    place(amount,folded,sea=0) {
      const signed=staged.length && displayWindow(rig.phase.config) && rig.phase.config.tabletop;
      rig.phase.captions=signed ? 1 : 1-Math.cbrt(Math.min(1,amount/captionsGone));
      const legible=rig.phase.captions>0;
      if (showing !== legible) {
        showing=legible;
        for (const node of overlays) {
          if (showing) node.layers.enable(0);
          else node.layers.disable(0);
        }
      }
      const hold=sea>0 && seaLine && folded && rig.phase.config?.tabletop ? sea : 0;
      holding=hold;
      if (!hold) {
        const progress=boat && folded && rig.phase.config?.tabletop ? amount*amount : amount;
        applyPose(progress,folded,progress);
        return;
      }
      const root=rig.root, world=root.parent;
      rawPos.copy(root.position);
      rawScale.copy(root.scale);
      const rawYaw=root.rotation.y;
      const worldScale=world?.scale.x || 1;
      const worldZ=world?.position.z || 0;
      const settledScale=rig.phase.settledScale ?? worldScale;
      const settledInset=rig.phase.settledInset ?? 0;
      const settled=rig.phase.settledSubject;
      for (let i=0;i<settled.length;i++) {
        const {node,position,scale,quaternion}=settled[i];
        saved[i].position.copy(node.position);
        saved[i].scale.copy(node.scale);
        saved[i].quaternion.copy(node.quaternion);
        node.position.copy(position);
        node.scale.copy(scale);
        node.quaternion.copy(quaternion);
      }
      if (world) {
        world.scale.setScalar(settledScale);
        world.position.z=-settledInset*settledScale;
      }
      root.rotation.y=rawYaw-(rig.stance?.turn ?? 0);
      applyPose(1,folded,1);
      const settledLevel=root.position.y*settledScale;
      if (world) {
        world.scale.setScalar(worldScale);
        world.position.z=worldZ;
        world.updateMatrix();
      }
      for (let i=0;i<settled.length;i++) {
        const {node}=settled[i];
        node.position.copy(saved[i].position);
        node.scale.copy(saved[i].scale);
        node.quaternion.copy(saved[i].quaternion);
        node.updateMatrix();
      }
      root.position.copy(rawPos);
      root.scale.copy(rawScale);
      root.rotation.y=rawYaw;
      const effective=Math.max(amount,hold);
      applyPose(amount,folded,effective);
      root.position.y=THREE.MathUtils.lerp(root.position.y,THREE.MathUtils.lerp(rawPos.y,settledLevel/worldScale,effective),hold/(hold+amount*(1-hold)));
    },
  };
}

export function inspection() {
  let amount=0, progress=0, target=0, sea=0, seaAmount=0, opening=false;
  let location, current;
  function reset() {
    if (current && (amount || seaAmount)) {
      location.place(0,false,0);
      current.root.position.set(0,0,26);
      current.root.scale.setScalar(current.stance?.width ?? 1);
      current.root.rotation.y=current.stance?.turn ?? 0;
    }
    current=location=undefined;
    target=amount=progress=sea=seaAmount=0;
    opening=false;
  }
  return {
    get changing() { return progress !== target || (!opening && (location?.holding ?? 0) > 0); },
    get progress() { return amount; },
    get sea() { return seaAmount; },
    get rawSea() { return sea; },
    get view() { return location; },
    get state() { return current && {progress,target,sea,opening}; },
    resume(rig,state) {
      reset();
      if (!rig || !state) return;
      current=rig;
      location=locationView(rig);
      ({progress,target,sea,opening}=state);
      amount=THREE.MathUtils.smootherstep(progress,0,1);
      seaAmount=THREE.MathUtils.smootherstep(sea,0,1);
    },
    advance(rig,on,delta,rising=false,handoff) {
      if (current!==rig) {
        if (!rig) return reset();
        const fresh=!current;
        current=rig;
        location=locationView(rig);
        if (fresh) {
          sea=anchoredSea(rig) ? handoff ?? (on ? 1 : 0) : 0;
          opening=sea>=1;
        } else if (!anchoredSea(rig)) {
          opening=false;
          sea=0;
        }
      }
      target=Number(Boolean(on));
      const distance=target-progress;
      const step=seaRate(on,delta);
      progress+=Math.sign(distance)*Math.min(Math.abs(distance),step);
      amount=THREE.MathUtils.smootherstep(progress,0,1);
      if (opening) {
        if (!on) {
          opening=false;
          sea=Math.max(0,sea-step);
        } else if (progress===1 && !rising) {
          opening=false;
          sea=0;
        }
      } else if (sea>0) {
        sea=on ? (progress===1 && !rising ? 0 : Math.min(1,sea+step)) : Math.max(0,sea-step);
      }
      seaAmount=THREE.MathUtils.smootherstep(sea,0,1);
      return amount;
    },
    reset,
  };
}
