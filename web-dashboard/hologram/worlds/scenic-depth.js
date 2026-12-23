import * as THREE from 'three';
import { viewLocal } from './scene-view.js';

export const stageReach = 70;
const compression = .86;
export const trackingDepth = { errorMm: 6, glassSlipMm: .5 };

export function depthBudget(distance, paneHeight) {
  const share = trackingDepth.glassSlipMm / trackingDepth.errorMm;
  return Math.max(0, Math.min(distance * share / (1 - share), paneHeight));
}

export const openingCheck = { leanMm: 150, opening: .1, screens: 2 };

export function openingDepth(distance, screenHeight) {
  const { leanMm, opening, screens } = openingCheck;
  const near = distance - leanMm, span = distance - (1 + opening) * near;
  return near > 0 ? Math.min(span > 0 ? opening * distance * near / span : Infinity, screens * screenHeight) : 0;
}

export function scenicDepth(kit, projection) {
  if (kit.phase.scenicDepth) return kit.phase.scenicDepth;
  const plane = new THREE.Vector4(0,0,0,0);
  const lift = new THREE.Vector4(0,0,0,0);
  const seat = new THREE.Vector3();
  const origin = projection && new THREE.Vector3();
  kit.prepareView?.(()=>{
    const {config,folded,closeup} = kit.phase;
    const tilt = (config?.angle-90)*Math.PI/180;
    if (!folded || !config?.seat || !(tilt>=0 && tilt<Math.PI/2)) {
      plane.set(0,0,0,0);
      lift.set(0,0,0,0);
      return;
    }
    const yaw = kit.root.rotation.y;
    const setback = kit.phase.setback;
    plane.set(Math.sin(yaw),-Math.tan(tilt),-Math.cos(yaw),setback ? setback/kit.root.matrixWorld.getMaxScaleOnAxis()-stageReach : -stageReach);
    viewLocal(kit, seat.set(config.seat.x??0,config.seat.y,config.seat.z));
    lift.set(seat.x,seat.y,seat.z,1);
    const guard=projection && config.tabletop && config.gentle ?
      projection.align(plane,seat,viewLocal(kit, origin.set(0,0,0))) : 0;
    const range = Math.max(guard,-plane.dot(lift));
    if (range>0) lift.multiplyScalar(compression*(1-(closeup||0))/range);
    else lift.set(0,0,0,0);
  });
  return kit.phase.scenicDepth = {scenicLift:{value:lift},scenicPlane:{value:plane}};
}

export function scenicAnchor({scenicLift,scenicPlane},node,support,clearance=Infinity) {
  const lift=scenicLift.value;
  if(!(lift.w>0)) return 1;
  const s=Math.max(0,Math.min(clearance,lift.w*support.dot(scenicPlane.value)/support.w));
  const keep=1/(1+s);
  node.position.multiplyScalar(keep).addScaledVector(lift,(1-keep)/lift.w);
  node.scale.multiplyScalar(keep);
  return keep;
}

export const scenicProfile = `
  uniform vec4 scenicLift, scenicPlane;
  vec4 scenicOffset(vec4 p) {
    return scenicLift*max(0.,dot(p,scenicPlane));
  }
  vec4 scenicPoint(vec4 p) {
    return p+scenicOffset(p);
  }
`;

export function sightlineProjection(reach,{start=0,falloff=0}={}) {
  let height=0;
  const supports=[];
  function include(geometry) {
    if(!geometry.boundingBox) geometry.computeBoundingBox();
    height=Math.max(height,geometry.boundingBox.max.y);
  }
  function support(top) {
    supports.push(top);
  }
  function align(plane,seat,origin) {
    const slope=-plane.y;
    const guard=reach(plane.x,plane.z);
    const base=plane.x*origin.x+plane.z*origin.z-slope*origin.y;
    const span=base-plane.x*seat.x-plane.z*seat.z+slope*seat.y;
    const rise=supports.reduce((top,beyond)=>Math.max(top,beyond(plane.x,plane.z,guard)),height)*slope;
    const gradient=1+falloff*rise;
    const contact=start+(base+rise-start)/gradient;
    const boundary=Math.max(start,contact,guard);
    plane.y=0;
    plane.w=-boundary;
    return span/gradient;
  }
  return {include,support,align};
}

export function scenicHorizon(kit,end,eye,origin,slope) {
  const {scenicLift,scenicPlane} = kit.phase.scenicDepth;
  const lift=scenicLift.value, plane=scenicPlane.value;
  const span=Math.max(0,end+(lift.w>0 ? plane.w : -stageReach));
  origin.copy(eye).multiplyScalar(1+span*lift.w).addScaledVector(lift,-span);
  slope.copy(lift).addScaledVector(eye,-lift.w).multiplyScalar(plane.y);
  const along=slope.x*plane.x+slope.z*plane.z;
  const distance=end-origin.x*plane.x-origin.z*plane.z;
  slope.addScaledVector(origin,along/distance);
  slope.divideScalar(1+slope.y);
}
