import * as THREE from 'three';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';
import { caldera } from './caldera.js';
import { volcanoCone } from './volcano-cone.js';
import { volcanoEruption, eruptionLight } from './volcano-eruption.js';
import { volcanoPlume, ventPosition, charge, fadeBand } from './volcano-plume.js';
import { volcanoPalms } from './volcano-palms.js';
import { embers } from './volcano-embers.js';
import { lavaBombs } from './lava-bombs.js';
import { coveCliffs } from './cove-cliffs.js';
import { tidepools } from './cove-tidepools.js';
import { coveCorals } from './cove-corals.js';
import { lagoonWater, islandSunset } from './cove-water.js';
import { derivedScenery } from './scenery.js';
import { lastScenery, skyPlane } from './firmament.js';
import { layers } from './crossing.js';
import { glassTop } from './scene-view.js';

const vertical=new THREE.Vector3(0,1,0);
const borderAboveToBeside=pane=>pane?.widthMm ? (pane.y+pane.height)/pane.heightMm*pane.widthMm/pane.width : 1;
const endOfGlowingSmoke=pane=>1+Number(fadeBand)*THREE.MathUtils.smoothstep(borderAboveToBeside(pane),.5,.9);

const sweepSlack=1e-6, sweepLow=new THREE.Vector3(), sweepHigh=new THREE.Vector3();
const cells=256, span=16, blocks=cells/span, roundingSlack=1e-9;
const tiers=[];
for (let size=cells;size>=blocks;size>>=1) tiers.push(size);
const pyramidLength=tiers.reduce((sum,size)=>sum+size*size,0);

function corners(index) {
  if (!index) return null;
  if (index.isBufferAttribute && index.itemSize===1 && !index.normalized) return index.array;
  return Array.from({length:index.count},(_,k)=>index.getX(k));
}

function raster(points,order,count,x0,z0,cell,top) {
  for (let k=0;k<count;k+=3) {
    const a=(order?order[k]:k)*3,b=(order?order[k+1]:k+1)*3,c=(order?order[k+2]:k+2)*3;
    const ax=points[a],ay=points[a+1],az=points[a+2],bx=points[b],by=points[b+1],bz=points[b+2],cx=points[c],cy=points[c+1],cz=points[c+2];
    let n=Math.round((az-z0)/cell)*cells+Math.round((ax-x0)/cell);
    if (ay>top[n]) top[n]=ay;
    n=Math.round((bz-z0)/cell)*cells+Math.round((bx-x0)/cell);
    if (by>top[n]) top[n]=by;
    n=Math.round((cz-z0)/cell)*cells+Math.round((cx-x0)/cell);
    if (cy>top[n]) top[n]=cy;
    const det=(bz-cz)*(ax-cx)+(cx-bx)*(az-cz);
    if (!det) continue;
    const i0=Math.ceil((Math.min(ax,bx,cx)-x0)/cell),i1=Math.floor((Math.max(ax,bx,cx)-x0)/cell);
    const j0=Math.ceil((Math.min(az,bz,cz)-z0)/cell),j1=Math.floor((Math.max(az,bz,cz)-z0)/cell);
    const across=bz-cz,along=cx-bx,back=cz-az,forth=ax-cx;
    for (let j=j0;j<=j1;j++) {
      const dz=z0+j*cell-cz, row=j*cells;
      for (let i=i0;i<=i1;i++) {
        const dx=x0+i*cell-cx;
        const u=(across*dx+along*dz)/det,v=(back*dx+forth*dz)/det;
        if (u>=0&&v>=0&&u+v<=1) {
          const y=u*ay+v*by+(1-u-v)*cy;
          if (y>top[row+i]) top[row+i]=y;
        }
      }
    }
  }
  return top;
}

function lattice(box) {
  const x0=box.min.x, z0=box.min.z;
  return {x0,z0,cell:Math.max(box.max.x-x0,box.max.z-z0)/(cells-1)||1};
}

function tiersOf(pyramid) {
  const levels=[];
  let start=0;
  for (const size of tiers) {
    levels.push(pyramid.subarray(start,start+size*size));
    start+=size*size;
  }
  return levels;
}

function survey(mesh) {
  const position=mesh.geometry.attributes.position, lip=mesh.geometry.attributes.channel;
  const index=mesh.geometry.index, relief=mesh.userData.relief;
  const points=new Float32Array(position.count*3), at=new THREE.Vector3();
  const box=new THREE.Box3();
  for (let i=0;i<position.count;i++) {
    at.fromBufferAttribute(position,i);
    if (relief) relief(at,at.x,at.y,at.z,lip?lip.getZ(i):0);
    at.toArray(points,i*3);
    box.expandByPoint(at);
  }
  const {x0,z0,cell}=lattice(box);
  const pyramid=new Float32Array(pyramidLength).fill(-Infinity), levels=tiersOf(pyramid);
  raster(points,corners(index),index?index.count:position.count,x0,z0,cell,levels[0]);
  for (let level=1;level<levels.length;level++) {
    const finer=levels[level-1], coarser=levels[level], size=tiers[level-1], half=tiers[level];
    for (let j=0;j<size;j++) {
      const row=j*size, band=(j>>1)*half;
      for (let i=0;i<size;i++) {
        const b=band+(i>>1), h=finer[row+i];
        if (h>coarser[b]) coarser[b]=h;
      }
    }
  }
  return {extent:Float64Array.of(box.min.x,box.min.y,box.min.z,box.max.x,box.max.y,box.max.z),pyramid};
}

function heightField(mesh) {
  const source=mesh.geometry.attributes.position.array;
  let surveyed;
  const measured=()=>surveyed??=survey(mesh);
  const extent=derivedScenery(source,'#ground-extent',()=>measured().extent);
  const pyramid=derivedScenery(source,'#ground-pyramid',()=>measured().pyramid);
  if (!(extent instanceof Float64Array) || extent.length!==6 || !(pyramid instanceof Float32Array) || pyramid.length!==pyramidLength) throw Error('Unexpected Crater Cove ground survey');
  const box=new THREE.Box3(new THREE.Vector3(extent[0],extent[1],extent[2]),new THREE.Vector3(extent[3],extent[4],extent[5]));
  const {x0,z0,cell}=lattice(box);
  const levels=tiersOf(pyramid), top=levels[0], peaks=levels[levels.length-1];
  const inverse=new THREE.Matrix4(), e=inverse.elements, bounds=new THREE.Box3();
  const spread=new Float64Array(9);
  let lift=0, affine=false, projective=1, stretch=0, offset=0, minX=0, maxX=0, minZ=0, maxZ=0, maxY=0;
  function outside(xlo,xhi,ylo,zlo,zhi,gap,tolerance) {
    return xhi+tolerance<minX-gap||xlo-tolerance>maxX+gap||zhi+tolerance<minZ-gap||zlo-tolerance>maxZ+gap||ylo-tolerance>maxY+gap;
  }
  function above(xlo,xhi,zlo,zhi,floor) {
    let i0=Math.round((xlo-x0)/cell), i1=Math.round((xhi-x0)/cell), j0=Math.round((zlo-z0)/cell), j1=Math.round((zhi-z0)/cell);
    if (i0<0) i0=0;
    if (j0<0) j0=0;
    if (i1>cells-1) i1=cells-1;
    if (j1>cells-1) j1=cells-1;
    if (i0>i1||j0>j1) return true;
    if (!(i0<=i1&&j0<=j1)) return false;
    let level=0;
    while (level<levels.length-1&&((i1>>level)-(i0>>level)>3||(j1>>level)-(j0>>level)>3)) level++;
    const grid=levels[level], size=cells>>level;
    let high=-Infinity;
    for (let c=j0>>level;c<=(j1>>level);c++) for (let b=i0>>level;b<=(i1>>level);b++) if (grid[c*size+b]>high) high=grid[c*size+b];
    return floor>high;
  }
  return {
    place() {
      mesh.updateWorldMatrix(true,false);
      inverse.copy(mesh.matrixWorld).invert();
      lift=Math.hypot(e[1],e[5],e[9]);
      bounds.copy(box).applyMatrix4(mesh.matrixWorld);
      projective=1/e[15];
      affine=e[3]===0&&e[7]===0&&e[11]===0&&Math.abs(projective)<Infinity;
      stretch=Math.abs(projective)*Math.max(Math.abs(e[0])+Math.abs(e[4])+Math.abs(e[8]),Math.abs(e[1])+Math.abs(e[5])+Math.abs(e[9]),Math.abs(e[2])+Math.abs(e[6])+Math.abs(e[10]));
      offset=Math.abs(projective)*(Math.abs(e[12])+Math.abs(e[13])+Math.abs(e[14]));
      minX=bounds.min.x;
      maxX=bounds.max.x;
      minZ=bounds.min.z;
      maxZ=bounds.max.z;
      maxY=bounds.max.y;
      for (let k=0;k<9;k++) spread[k]=Math.abs(e[(k%3)*4+(k/3|0)]);
    },
    reaches(lo,hi,gap) {
      const reach=gap+sweepSlack;
      return hi.x>=bounds.min.x-reach && lo.x<=bounds.max.x+reach && hi.z>=bounds.min.z-reach && lo.z<=bounds.max.z+reach && lo.y<=bounds.max.y+reach;
    },
    near(corners,gap,slack=0) {
      let i0=Infinity,i1=-Infinity,j0=Infinity,j1=-Infinity,low=Infinity;
      for (let k=0;k<corners.length;k++) {
        const {x,y,z}=corners[k], w=1/(e[3]*x+e[7]*y+e[11]*z+e[15]);
        const lx=(e[0]*x+e[4]*y+e[8]*z+e[12])*w, lz=(e[2]*x+e[6]*y+e[10]*z+e[14])*w;
        i0=Math.min(i0,lx); i1=Math.max(i1,lx); j0=Math.min(j0,lz); j1=Math.max(j1,lz); low=Math.min(low,(e[1]*x+e[5]*y+e[9]*z+e[13])*w);
      }
      const reach=gap*lift+cell, floor=low-gap*lift-slack;
      const b0=Math.max(0,Math.floor((i0-reach-x0)/cell/span)),b1=Math.min(blocks-1,Math.floor((i1+reach-x0)/cell/span));
      const c0=Math.max(0,Math.floor((j0-reach-z0)/cell/span)),c1=Math.min(blocks-1,Math.floor((j1+reach-z0)/cell/span));
      for (let c=c0;c<=c1;c++) for (let b=b0;b<=b1;b++) if (peaks[c*blocks+b]>=floor) return true;
      return false;
    },
    touches(point,gap) {
      const {x,y,z}=point;
      if (x<bounds.min.x-gap||x>bounds.max.x+gap||z<bounds.min.z-gap||z>bounds.max.z+gap||y>bounds.max.y+gap) return false;
      const w=1/(e[3]*x+e[7]*y+e[11]*z+e[15]);
      const i=Math.round(((e[0]*x+e[4]*y+e[8]*z+e[12])*w-x0)/cell),j=Math.round(((e[2]*x+e[6]*y+e[10]*z+e[14])*w-z0)/cell);
      if (i<0||j<0||i>=cells||j>=cells) return false;
      return (e[1]*x+e[5]*y+e[9]*z+e[13])*w-gap*lift<=top[j*cells+i];
    },
    outside(xlo,xhi,ylo,yhi,zlo,zhi,gap,tolerance) {
      return (xlo-xlo)+(xhi-xhi)+(ylo-ylo)+(yhi-yhi)+(zlo-zlo)+(zhi-zhi)===0&&outside(xlo,xhi,ylo,zlo,zhi,gap,tolerance);
    },
    clearOf(xlo,xhi,ylo,yhi,zlo,zhi,gap,tolerance) {
      if (!((xlo-xlo)+(xhi-xhi)+(ylo-ylo)+(yhi-yhi)+(zlo-zlo)+(zhi-zhi)===0)) return false;
      if (outside(xlo,xhi,ylo,zlo,zhi,gap,tolerance)) return true;
      if (!affine) return false;
      const w=projective, cx=(xlo+xhi)/2, cy=(ylo+yhi)/2, cz=(zlo+zhi)/2, hx=(xhi-xlo)/2+tolerance, hy=(yhi-ylo)/2+tolerance, hz=(zhi-zlo)/2+tolerance;
      const slack=tolerance*(1+2*stretch)+roundingSlack*(1+offset+stretch*((cx<0?-cx:cx)+(cy<0?-cy:cy)+(cz<0?-cz:cz)+hx+hy+hz));
      const lx=(e[0]*cx+e[4]*cy+e[8]*cz+e[12])*w, ly=(e[1]*cx+e[5]*cy+e[9]*cz+e[13])*w, lz=(e[2]*cx+e[6]*cy+e[10]*cz+e[14])*w, scale=w<0?-w:w;
      const rx=scale*(spread[0]*hx+spread[1]*hy+spread[2]*hz)+slack;
      const ry=scale*(spread[3]*hx+spread[4]*hy+spread[5]*hz)+slack;
      const rz=scale*(spread[6]*hx+spread[7]*hy+spread[8]*hz)+slack;
      if (!((lx-lx)+(ly-ly)+(lz-lz)+(rx-rx)+(ry-ry)+(rz-rz)===0)) return false;
      return above(lx-rx,lx+rx,lz-rz,lz+rz,ly-ry-gap*lift);
    },
    sweep(from,to,weights,start,count,gap,tolerance) {
      if (start>=count) return count;
      const ax=from.x,ay=from.y,az=from.z,bx=to.x,by=to.y,bz=to.z;
      if (!((ax-ax)+(ay-ay)+(az-az)+(bx-bx)+(by-by)+(bz-bz)===0)) return start;
      if (outside(ax<bx?ax:bx,ax<bx?bx:ax,ay<by?ay:by,az<bz?az:bz,az<bz?bz:az,gap,tolerance)) return count;
      if (!affine||!(tolerance<Infinity)) return start;
      const slack=tolerance*(1+2*stretch)+roundingSlack*(1+offset), lifted=gap*lift, w=projective;
      const pax=(e[0]*ax+e[4]*ay+e[8]*az+e[12])*w, pay=(e[1]*ax+e[5]*ay+e[9]*az+e[13])*w, paz=(e[2]*ax+e[6]*ay+e[10]*az+e[14])*w;
      const pbx=(e[0]*bx+e[4]*by+e[8]*bz+e[12])*w, pby=(e[1]*bx+e[5]*by+e[9]*bz+e[13])*w, pbz=(e[2]*bx+e[6]*by+e[10]*bz+e[14])*w;
      if (above((pax<pbx?pax:pbx)-slack,(pax<pbx?pbx:pax)+slack,(paz<pbz?paz:pbz)-slack,(paz<pbz?pbz:paz)+slack,(pay<pby?pay:pby)-slack-lifted)) return count;
      const dx=pbx-pax, dy=pby-pay, dz=pbz-paz, edge=.5-slack/cell, last=count-1;
      let k=start;
      while (k<count) {
        const u=(pax+weights[k]*dx-x0)/cell, v=(paz+weights[k]*dz-z0)/cell, i=Math.round(u), j=Math.round(v);
        if (!(Math.abs(u-i)<edge&&Math.abs(v-j)<edge)) return k;
        const inside=m=>Math.abs((pax+weights[m]*dx-x0)/cell-i)<edge&&Math.abs((paz+weights[m]*dz-z0)/cell-j)<edge;
        const leaveU=dx>0?((i+edge)*cell+x0-pax)/dx:dx<0?((i-edge)*cell+x0-pax)/dx:Infinity;
        const leaveV=dz>0?((j+edge)*cell+z0-paz)/dz:dz<0?((j-edge)*cell+z0-paz)/dz:Infinity;
        const guess=Math.floor(Math.min(leaveU,leaveV)*last);
        let end=guess>=last||!(guess>k)?last:guess;
        if (end>k&&!inside(end)) {
          let lo=k;
          while (end-lo>1) {
            const mid=(lo+end)>>1;
            if (inside(mid)) lo=mid;
            else end=mid;
          }
          end=lo;
        }
        if (i>=0&&j>=0&&i<cells&&j<cells) {
          const height=top[j*cells+i];
          if (!(pay+weights[k]*dy-lifted-height>slack)) return k;
          if (!(pay+weights[end]*dy-lifted-height>slack)) {
            let lo=k;
            while (end-lo>1) {
              const mid=(lo+end)>>1;
              if (pay+weights[mid]*dy-lifted-height>slack) lo=mid;
              else end=mid;
            }
            return end;
          }
        }
        k=end+1;
      }
      return count;
    },
  };
}

function solidGround(bay,frames) {
  const fields=[];
  bay.traverse(node=>{if (node.isMesh && node.layers.isEnabled(2)) fields.push(heightField(node));});
  let version=0;
  const seen=[];
  return {
    get version() { return version; },
    moved() {
      let k=0, changed=false;
      for (const node of frames) {
        if (node.matrixAutoUpdate) node.updateMatrix();
        for (const value of node.matrix.elements) {
          changed||=seen[k]!==value;
          seen[k++]=value;
        }
      }
      if (changed) version++;
    },
    place() {
      for (const field of fields) field.place();
    },
    near(corners,gap) {
      return fields.some(field=>field.near(corners,gap));
    },
    touches(point,gap) {
      return fields.some(field=>field.touches(point,gap));
    },
    fields,
    reaching(from,to,gap) {
      if (!to) return fields;
      sweepLow.copy(from).min(to);
      sweepHigh.copy(from).max(to);
      return fields.filter(field=>field.reaches(sweepLow,sweepHigh,gap) && field.near([from,to],gap,sweepSlack));
    },
  };
}

function group(parent,name) {
  const node=new THREE.Group();
  node.name=name;
  parent.add(node);
  return node;
}

export function volcanic(kit) {
  const {root,phase}=kit;
  const light={
    seconds:{value:0},reveal:{value:1},flash:{value:0},flare:{value:.9},
    eye:{value:new THREE.Vector3(0,28,72)},horizon:{value:0},
    sunset:{value:kit.textures?.acquire('violet')??null},
  };
  phase.eruption=light;
  kit.tick(time=>{
    const t=phase.enabled ? time : 0;
    const {flash,flare}=eruptionLight(t);
    light.seconds.value=t;
    light.flare.value=flare;
    light.flash.value=phase.enabled ? flash : 0;
  });
  kit.animate(t=>light.reveal.value=THREE.MathUtils.smootherstep(t,0,.61));
  const bay=group(root,'Crater Cove');
  const island={...kit,root:bay};
  const reading=group(root,'Share dial');
  const focus=new THREE.Vector3();
  const annotations=[];
  const chart=caldera({...kit,root:reading,prepareView:fn=>annotations.push(fn)},light);
  const crown=artwork.crown(architecture,kit,reading,light);
  const mount=group(bay,'Volcanic island');
  mount.matrixAutoUpdate=false;
  const islandFrame=group(mount,'Crater pivot');
  islandFrame.rotation.y=-.43035;
  const cone=group(islandFrame,'Erupting summit');
  cone.position.set(20,0,88);
  const vent=ventPosition.clone().add(cone.position).applyAxisAngle(vertical,islandFrame.rotation.y);
  const subject=new THREE.Vector3();
  const ridges=group(bay,'Outer ridgeline');
  const valleys=group(ridges,'Outer pivot');
  valleys.rotation.copy(islandFrame.rotation);
  const foothills=group(valleys,'Foothills');
  foothills.position.copy(cone.position);
  const summit={...kit,root:cone,foothills};
  const local={...light,chargeOffset:{value:new THREE.Vector3()},basin:{value:0},eye:{value:new THREE.Vector3()}};
  const mountain=volcanoCone(summit,local);
  volcanoEruption(summit,local);
  const cloud=volcanoPlume(summit,local);
  volcanoPalms(island,light);
  const crater={value:new THREE.Vector3()}, brink={value:new THREE.Vector4(0,-1,0,1e6)};
  bay.add(embers({...light,vent:crater,brink}));
  coveCliffs(island,light);
  bay.traverse(node=>{
    if (node.isMesh && !node.material.transparent) node.layers.enable(2);
  });
  for (const name of ['Volcano coconut grove','Volcano sea stacks','Cove limestone and sand','Cove rainforest'])
    bay.getObjectByName(name).userData.crosses=true;
  for (const name of ['Volcano sea stacks','Cove limestone and sand']) bay.getObjectByName(name).userData.wades=true;
  for (const name of ['Volcano shore break','Volcanic lightning','Ionized air']) bay.getObjectByName(name).renderOrder=layers.held;
  for (const name of ['Eruption column','Eastern steam','Western steam','Volcanic lightning','Ionized air']) bay.getObjectByName(name).userData.billows=true;
  phase.ground=0;
  const ground=solidGround(bay,[mount,ridges]);
  coveCorals(island,light);
  tidepools(island,light);
  const backcloth=skyPlane();
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const surface={
    ...light,...mirror,...backcloth.uniforms,springs:crown.height,rise:crown.rise,shore:chart.shore,sweep:chart.sweep,turn:{value:0},
    circle:crown.circle,
    molten:{value:new THREE.Vector3()},
  };
  lagoonWater(island,surface);
  for (const name of ['Cove shallows','Cove surface','Cove coral gardens','Cove reef fish','Spotted eagle ray','Stratovolcano and lava deltas'])
    bay.getObjectByName(name).userData.floods=true;
  bay.getObjectByName('Stratovolcano and lava deltas').userData.bluff=true;
  bay.getObjectByName('Cove shallows').userData.beneath=true;
  islandSunset(kit,{...light,...backcloth.uniforms});
  const distant=-86,foot=39;
  function place() {
    const folded=phase.folded;
    const angle=root.rotation.y;
    const depth=folded ? 3.15 : 5.5;
    reading.position.set(-depth*Math.sin(angle),0,depth*Math.cos(angle));
    reading.scale.setScalar(folded ? 1.005 : 1.02);
    surface.turn.value=angle;
    bay.rotation.y=-angle;
    const relief=folded && phase.config?.tabletop ? 1 : 0;
    local.basin.value=relief;
    cloud.scale.set(1-.105*relief,1-.246*relief,1);
    cloud.material.uniforms.ceiling.value=2;
    const waterline=phase.passes?.[0]?.waterline ?? distant+foot;
    mount.position.set(folded ? -2.2 : -2,0,folded ? -33.6 : waterline-foot);
    const rise=.024+.976*light.reveal.value;
    if (folded) mount.scale.set(.952,1.27*rise,.185);
    else mount.scale.set(2.13,1.54*rise,.413);
    const mouth=surface.molten.value.set(8,0,-27).add(cone.position).applyAxisAngle(vertical,islandFrame.rotation.y);
    ridges.position.copy(mount.position);
    ridges.scale.copy(mount.scale);
    let shear=0;
    if (relief) {
      ridges.position.y=-10*relief;
      ridges.position.z-=13.4*relief;
      ridges.scale.set(.952-.13*relief,(1.27-.035*relief)*rise,.185-.067*relief);
      mount.position.x+=mouth.x*.159*relief;
      const c=phase.config;
      const tilt=THREE.MathUtils.degToRad(THREE.MathUtils.clamp(c.angle??134.06,107,145)-90);
      const s=Math.sin(tilt),b=Math.cos(tilt);
      const unit=Math.max(.01,phase.scale?.value??1);
      const shore=26+mount.position.z+mouth.z*.185;
      const step=THREE.MathUtils.clamp(6.5/unit-shore*b,-6,5.4);
      const slope=Math.sqrt(48.25*48.25-step*step);
      const height=(slope*b+step*s)/42;
      const y=c.seat?.y??c.eyeY??260,z=c.seat?.z??c.eyeZ??350;
      const run=slope*s-step*b;
      const reach=Math.min(Math.max(.58,.64*height),(run+15*height*z/Math.max(1,y))/mouth.z);
      shear=(reach*mouth.z-run)*relief/42;
      const front=(reach-.185)*relief;
      mount.position.z-=mouth.z*front;
      mount.scale.set(.952-.159*relief,(1.27-(1.27-height)*relief)*rise,.185+front);
      const far=c.heightMm*c.hinge;
      if(far>0) {
        const released=c.reference==='margin';
        const ceiling=released ? far+4 : far-Math.min(6,far*.106);
        const vent=26+mount.position.z+42*shear;
        const up=z+ceiling*s,back=y-ceiling*b;
        const space=ceiling*(y*s+z*b)/unit+back*vent-up*height*42;
        const high=(up*height-back*shear)*.754*48+back*reach*23;
        const size=THREE.MathUtils.clamp(space/high,.67,released ? 1.5 : 1);
        cloud.scale.multiplyScalar(1+(size-1)*relief);
        cloud.material.uniforms.ceiling.value=released ? endOfGlowingSmoke(phase.passes?.[0]) : 1-2*(far-ceiling)/far+1.3*(1-relief);
      }
    }
    mount.updateMatrix();
    mount.matrix.elements[6]=shear*rise;
    local.chargeOffset.value.copy(charge).multiply(cloud.scale).sub(charge);
    mouth.multiply(mount.scale).add(mount.position);
    crater.value.copy(vent).applyMatrix4(mount.matrix);
    ground.moved();
  }
  phase.inspectionAnchor=()=>{
    if(!phase.folded || !phase.config?.tabletop) return null;
    place();
    return subject.copy(vent).applyMatrix4(mount.matrix);
  };
  let upperSlopes;
  phase.inspectionBounds=box=>{
    place();
    if (!upperSlopes) {
      upperSlopes=new THREE.Box3();
      const position=mountain.geometry.attributes.position;
      for(let i=0;i<position.count;i++) {
        if(position.getY(i)<ventPosition.y*.5) continue;
        upperSlopes.expandByPoint(subject.fromBufferAttribute(position,i).add(cone.position).applyAxisAngle(vertical,islandFrame.rotation.y));
      }
    }
    box.copy(upperSlopes).applyMatrix4(mount.matrix);
    subject.copy(vent).applyMatrix4(mount.matrix);
    const height=subject.y-mount.position.y;
    box.min.y=mount.position.y;
    box.max.y=subject.y+height*.29;
    box.expandByPoint(surface.molten.value);
    bay.updateMatrix();
    return bay.matrix;
  };
  phase.poseSubject=place;
  place();
  kit.prepareView(eye=>{
    place();
    glassTop(phase,bay,brink.value);
    backcloth.place(phase,null,()=>lastScenery(root,'Distant volcanic ridges'));
    kit.soundAt?.(0,cloud,0,0,0);
    kit.soundAt?.(1,cloud,charge.x,charge.y,charge.z);
    crown.move(eye,focus,ground);
    reading.updateWorldMatrix(true,false);
    for (const update of annotations) update(focus);
    light.eye.value.copy(eye).applyAxisAngle(vertical,root.rotation.y);
    local.eye.value.copy(light.eye.value).sub(mount.position);
    local.eye.value.z-=mount.matrix.elements[6]*local.eye.value.y/mount.scale.y;
    local.eye.value.divide(mount.scale).applyAxisAngle(vertical,-islandFrame.rotation.y).sub(cone.position);
  });
  lavaBombs(kit,bay,surface.molten.value);
}
