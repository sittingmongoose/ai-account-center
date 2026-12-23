import { readingWidthMm } from '../../../ios-app/Renderer/tabletop.js';
import { defaults, foldedTravel, measuredSide, seatBounds } from '../eye.js';
import { prepareLayout } from './scene-view.js';
import * as THREE from 'three';
import { imprint, scenerySet } from './scenery.js';
import { portLight, shadows, surface, faces, transferReach } from './port-light.js';
import { transferMotion, berthDeck } from './port-channel.js';
import { readingText } from '../guides.js';
import { neededScale, widthOf } from './lettering.js';

const signHeight = 2.59, signWidth = 19.1, costWidth = 9.42, lettering = .71;
const signBase = 1.78, nameGap = 1.15, priceGap = 1.32;
const {start,run,divisions} = berthDeck;
const fullLift=16.9, minimumPlateMm=1;
const nameSpan=nameGap+signWidth, priceSpan=priceGap+costWidth;
const roadside=38.8, shortestBars=.55;

function equalAreaFit(room,bar,plate) {
  return room<=0 ? 0 : Math.min(1,2*room/(plate+Math.sqrt(plate*plate+4*bar*room)));
}

const stackInset=.1, latchHeight=3.29, latchDepth=.05, stackRoof=latchHeight+latchDepth/2;
const {length:pierLength,pitch:postPitch,last:lastPost} = berthDeck;

function berthWindow(config) {
  if(config?.mode!=='duo' || !config.tabletop) return;
  const width=readingWidthMm(config);
  if(!(width<config.widthMm)) return;
  const half=width*.495;
  const y=config.seat?.y??config.eyeY??defaults.eyeY;
  const z=config.seat?.z??config.eyeZ??defaults.eyeZ;
  const low=Math.max(seatBounds.y[0],y-foldedTravel.y);
  const near=Math.max(seatBounds.z[0],z-foldedTravel.approach);
  const far=Math.min(seatBounds.z[1],z+foldedTravel.retreat);
  const tilt=((config.angle??defaults.angle)-90)*Math.PI/180;
  const sin=Math.sin(tilt), cos=Math.cos(tilt);
  const wall=(half+measuredSide)/(sin*low+cos*near);
  return {half,low,near,far,slope:(half+measuredSide)/low,normalY:wall*sin,normalZ:wall*cos};
}

const beaconHeight=3.79, beaconDepth=.08, carrierBeam=2.54;
const roofHeight=beaconHeight+beaconDepth/2;
const markerTop=2.19, lowMarker=.77;
const cargoCentre=1.32, cargoHeight=1.46, cargoDepth=1.9;
const cargoRoof=cargoCentre+cargoHeight/2;

function mountHeight(view,lane) {
  if(!view) return signBase;
  const run=Math.hypot(measuredSide,view.far);
  const reserve=(lane+carrierBeam/2)*view.low/run;
  return Math.max(signBase,roofHeight-reserve);
}

function harborScale(kit,batch,config,limit,detail,lift,angle) {
  const view=berthWindow(config);
  if(!view) return limit;
  const edge=batch.lane*(kit.exhibit.items.length-1)/2;
  const {half,slope}=view;
  const signCentre=mountHeight(view,batch.lane);
  const maxRise=lift*10.2+(1-lift*.24)*(fullLift+signCentre);
  const required=mm=>{
    const size=minimumPlateMm/(mm*signHeight);
    const fit=berthFit(batch,size,size);
    const tags=batch.endpoints.map((end,i)=>(priceGap+batch.prices[i])*size+end*fit);
    const width=mm*Math.max(priceSpan*size+(start+run)*fit,batch.nameSpan*size-start*fit,...tags);
    const rise=minimumPlateMm*Math.hypot(Math.sin(angle),slope);
    const guard=mm*(stackRoof-signCentre)*Math.hypot(measuredSide,view.far)/view.low;
    return mm*edge*Math.abs(Math.sin(angle))+Math.abs(Math.cos(angle))*(width+guard)+rise;
  };
  const pressure=mm=>slope*maxRise*mm + required((1-lift*.24)*mm);
  if(pressure(limit)<=half)return limit;
  let low=minimumPlateMm/(.76*signHeight),high=limit;
  for(let i=0;i<12;i++){
    const m=(low+high)/2;
    if(pressure(m)>half)high=m;
    else low=m;
  }
  return low+(limit-low)*THREE.MathUtils.smoothstep(detail,0,1);
}

function berthFit(batch,size,minimum) {
  let fit=size*size;
  for(let i=0;i<batch.endpoints.length;i++) {
    const end=batch.endpoints[i];
    if(end<0) fit=Math.max(fit,((priceGap+batch.prices[i])*minimum-batch.outer[i])/-end);
  }
  return Math.min(1,fit);
}

const facing=({seat},at,z)=>Math.atan2(seat.y-at,seat.z-z);
const site=new THREE.Vector3(), upright=new THREE.Vector3();
function legible(kit,x,y,z,tilt) {
  const letters=lettering*signHeight;
  const needed=rise=>neededScale(kit,site.set(x,y,z).addScaledVector(upright,rise),letters,upright);
  upright.set(0,Math.cos(tilt),-Math.sin(tilt));
  return (needed(letters/3)+needed(-letters/3))/2;
}

function openReadings(kit,batch) {
  const {lane,names,prices,endpoints}=batch, edge=lane*(endpoints.length-1)/2, at=batch.hoist.value+signBase;
  const [left,right]=[start,start+run].map(x=>[-edge,edge].map(z=>legible(kit,x,at,z,facing(batch,at,z))));
  let fit=1;
  endpoints.forEach((end,i)=>{
    const z=lane*i-edge, cap=.9*lane*Math.sin(facing(batch,at,z))/signHeight, along=edge ? lane*i/(2*edge) : 0;
    const [name,price]=[left,right].map(([far,near])=>THREE.MathUtils.lerp(far,near,along));
    const plates=batch.open[i]={cap,name:Math.min(cap,name),price:Math.min(cap,THREE.MathUtils.lerp(name,price,(end-start)/run))};
    fit=Math.min(fit,(roadside-nameGap-names[i]*plates.name)/-start);
    if(end>0) fit=Math.min(fit,(roadside-priceGap-prices[i]*plates.price)/end);
  });
  return Math.max(shortestBars,fit);
}

function openBerth(batch,i,fit) {
  const {cap,name,price}=batch.open[i], {names,prices,endpoints}=batch;
  const plates={name:Math.min(Math.max(1,name),(roadside+start*fit-nameGap)/names[i]),
    price:Math.min(Math.max(1,price),(roadside-endpoints[i]*fit-priceGap)/prices[i])};
  return {...plates,cap,gap:nameGap,offset:priceGap+prices[i]*plates.price/2};
}

function fitReadings(kit,batch) {
  const {config,closeup=0,inspectionAngle=0}=kit.phase;
  const window=batch.aperture=berthWindow(config);
  const view=batch.view=closeup<.8 && window;
  if(!view) return openReadings(kit,batch);
  const signCentre=view.mount=mountHeight(view,batch.lane);
  const {half,slope,low,near,far}=view;
  const angle=closeup?inspectionAngle:0;
  const c=Math.cos(angle),s=Math.sin(angle);
  view.floorY=slope*c;
  view.floorZ=slope*s;
  const {normalY,normalZ}=view;
  view.normalY=normalY*c-normalZ*s;
  view.normalZ=normalZ*c+normalY*s;
  const m=kit.root.matrixWorld.elements;
  const depth=Math.abs(m[8]), across=Math.abs(m[0]);
  const edge=batch.lane*(kit.exhibit.items.length-1)/2;
  const height=m[13]+m[5]*(fullLift+signCentre);
  const room=half-Math.abs(m[12])-depth*edge-slope*height;
  const radius=batch.faces*signHeight/2;
  const rise=radius*Math.hypot(depth,slope*m[5]);
  const plate=Math.min(equalAreaFit(room,-start*across,nameSpan*across+rise),
    equalAreaFit(room,(start+run)*across,priceSpan*across+rise));
  const minimum=minimumPlateMm/(m[5]*signHeight);

  const inv=1/(m[5]*m[5]);
  const left=near-m[14], right=far-m[14];
  view.xMax=(across*measuredSide+Math.max(m[2]*left,m[2]*right))*inv;
  view.xMin=(-across*measuredSide+Math.min(m[2]*left,m[2]*right))*inv;
  view.zMin=(Math.min(m[10]*left,m[10]*right)-depth*measuredSide)*inv;
  view.zMax=(Math.max(m[10]*left,m[10]*right)+depth*measuredSide)*inv;
  view.height=m[13]+m[5]*(batch.hoist.value+signCentre);
  view.sight=(low-view.height)/m[5];
  const cone=Math.max(0,view.xMax-start*plate*plate)/(view.sight+signCentre-stackRoof);
  const guard=cone*(stackRoof-signCentre);
  const guarded=equalAreaFit(room-guard*across,-start*across,signWidth*across+rise);
  const bars=spareBars(kit,batch,m,Math.max(minimum,Math.min(plate,guarded))**2,guard,cone);
  let needed=minimum*minimum,available=1;
  for(let i=0;i<kit.exhibit.items.length;i++) {
    const end=batch.endpoints[i];
    const span=batch.prices[i]*minimum-batch.outer[i];
    const z=batch.lane*i-edge;
    const radius=signHeight*batch.faces*minimum/2;
    if(end<0) needed=Math.max(needed,((priceGap+batch.prices[i])*minimum-batch.outer[i])/-end);
    for(const part of batch.silhouettes) {
      const offset=part.z-z;
      const reach=offset>0?view.zMax-z:z-view.zMin;
      const spanZ=Math.abs(offset)-part.radius;
      const rise=part.top-signCentre;
      const distance=rise/(view.sight-rise);
      const overlap=radius+Math.max(0,reach-spanZ)*distance-spanZ;
      const weight=THREE.MathUtils.smoothstep(overlap,-radius,0);
      if(!weight || !part.right) continue;
      const extra=(span-view.xMin*distance)/(-part.right*(1+distance));
      if(part.right<0) needed=Math.max(needed,weight*extra);
      else available=Math.min(available,THREE.MathUtils.lerp(1,Math.max(0,extra),weight));
    }
  }
  const fit=Math.min(1,Math.max(needed,Math.min(bars,available)));
  const ratio=closeup ? THREE.MathUtils.lerp(fit,openReadings(kit,batch),THREE.MathUtils.smootherstep(closeup,0,.8)) : fit;
  view.cone=Math.max(0,view.xMax-start*ratio)/(view.sight+signCentre-stackRoof);
  return ratio;
}

function plateLimit(batch,m,z,side,base,width,span,tilt,guard,sweep) {
  const {view,faces}=batch;
  const {half,floorY,floorZ,normalY,normalZ,height}=view;
  const sin=Math.sin(tilt), cos=Math.cos(tilt);
  const radius=faces*signHeight/2;
  const at=batch.hoist.value+view.mount;
  const x=base*m[0]+at*m[4]+z*m[8]+m[12], depth=base*m[2]+at*m[6]+z*m[10]+m[14];
  const alt=height+base*m[1]+z*m[9];
  function plane(edge,y,d) {
    const a=Math.max(0,side*(edge*m[0]+y*m[1]+d*m[2]));
    const b=edge*m[8]+y*m[9]+d*m[10];
    const room=half-edge*x-y*alt-d*depth;
    const rise=radius*Math.abs((edge*m[4]+y*m[5]+d*m[6])*cos-b*sin);
    const limit=room/Math.max(Number.EPSILON,a*span+rise);
    if(!a) return limit;
    return Math.min(limit,(room-a*guard)/(a*(width+sweep*radius*Math.abs(cos))+rise));
  }
  const left=Math.max(plane(-1,floorY,floorZ),plane(-1,normalY,normalZ));
  const right=Math.max(plane(1,floorY,floorZ),plane(1,normalY,normalZ));
  return Math.min(left,right);
}

function leanBack({view,lane},z,tilt) {
  const fan=(Math.max(view.zMax-z,z-view.zMin)+lane/2)/view.sight;
  const room=lane*.98/signHeight;
  if(Math.sin(tilt)+fan*Math.abs(Math.cos(tilt))>room) {
    const limit=(room*fan-Math.sqrt(1+fan*fan-room*room))/(1+fan*fan);
    tilt=Math.acos(Math.sign(Math.cos(tilt))*Math.max(0,limit));
  }
  return {tilt,cap:room/(Math.sin(tilt)+Math.abs(Math.cos(tilt))*fan)};
}

function spareBars(kit,batch,m,ample,guard,cone) {
  const {view,lane,names,prices,outer,endpoints}=batch, shortest=shortestBars*ample;
  const edge=lane*(endpoints.length-1)/2, at=batch.hoist.value+view.mount;
  const content={given:1,most:1}, boards=[];
  function weigh(side,end,deck,width,gap,z,...air) {
    const {tilt}=leanBack(batch,z,facing(batch,at,z)), span=gap+width;
    const room=fit=>Math.min((deck-side*end*fit)/span,plateLimit(batch,m,z,side,end*fit,width,span,tilt,...air));
    const given=room(ample), most=room(shortest);
    if(Math.min(given,most)>=1) return;
    const needed=Math.min(1,legible(kit,end*shortest+side*(gap+width/2),at,z,tilt));
    boards.push({given:given/needed,most:most/needed});
  }
  endpoints.forEach((end,i)=>{
    const z=lane*i-edge;
    if(names[i]>signWidth) weigh(-1,start,pierLength/2,names[i],nameGap,z,guard,cone);
    if(prices[i]>costWidth) weigh(1,end,outer[i],prices[i],priceGap,z,0,0);
  });
  if(!boards.length) return ample;
  let spared=0, enough=1;
  for(let i=0;i<10;i++) {
    const part=(spared+enough)/2, share=({given,most})=>THREE.MathUtils.lerp(given,most,part);
    const worst=boards.reduce((least,board)=>share(board)<share(least) ? board : least,content);
    if(worst.most>worst.given) spared=part;
    else enough=part;
  }
  return THREE.MathUtils.lerp(ample,shortest,spared);
}

function avoidHardware(batch,z,base,fit,tilt,price,cap) {
  const {view}=batch;
  const signCentre=view.mount;
  const radius=Math.min(price*batch.faces,cap)*signHeight/2;
  const clearance=priceGap*price;
  let rake=Math.abs(Math.cos(tilt)),gap=0;
  for(const obstacle of batch.silhouettes) {
    const delta=obstacle.z-z;
    const height=obstacle.top-signCentre;
    const depth=delta>0 ? view.zMax-z : z-view.zMin;
    const distance=Math.abs(delta)-obstacle.radius;
    const path=view.sight-height;
    const along=delta ? Math.max(0,depth-distance)/path : 0;
    const overlap=radius+along*height-distance;
    if(delta && overlap<=-radius && overlap+along*radius*rake<0)continue;
    const edge=obstacle.right*fit;
    const across=Math.max(0,edge-view.xMin)/path;
    const root=edge-base+across*height;
    if(root+across*radius*rake<=clearance)continue;
    const xLimit=(clearance-root)/Math.max(Number.EPSILON,across*radius);
    const zLimit=(distance-radius-along*height)/Math.max(Number.EPSILON,along*radius);
    rake=Math.max(0,Math.min(rake,Math.max(xLimit,zLimit)));
    gap=Math.max(gap,root*THREE.MathUtils.smoothstep(overlap,-radius,0));
  }
  return {gap,angle:Math.acos(Math.sign(Math.cos(tilt))*rake)};
}

function faceBerth(batch,m,z,aim,fit,i) {
  const {view}=batch, end=batch.endpoints[i], outer=batch.outer[i], nameWidth=batch.names[i], priceWidth=batch.prices[i];
  const signCentre=view.mount;
  const {tilt,cap}=leanBack(batch,z,aim);
  const rake=Math.abs(Math.cos(tilt)),rise=signHeight/2*rake*batch.faces;
  const width=pierLength/2+start*fit;
  const {cone}=view;
  let barrier=cone*(stackRoof-signCentre)-stackInset*fit;
  for(const obstacle of batch.silhouettes) {
    const height=obstacle.top-signCentre;
    if(height<=stackRoof-signCentre)continue;
    const delta=obstacle.z-z;
    const distance=Math.abs(delta)-obstacle.radius;
    const depth=delta>0 ? view.zMax-z : z-view.zMin;
    const radius=signHeight*batch.faces/2;
    const overlap=radius+Math.max(0,depth-distance)*(height+rise)/(view.sight-height)-distance;
    const left=obstacle.left*fit;
    const across=Math.max(0,view.xMax-left)/(view.sight-height);
    const limit=start*fit-left+across*(height+rise)-cone*rise;
    barrier=Math.max(barrier,limit*THREE.MathUtils.smoothstep(overlap,-radius,0));
  }
  const minimum=minimumPlateMm/(m[5]*signHeight);
  const name=Math.max(minimum,Math.min(1,width/(nameGap+nameWidth),(width-barrier)/(nameWidth+cone*rise),
    plateLimit(batch,m,z,-1,start*fit,nameWidth,nameGap+nameWidth,tilt,barrier,cone)));
  const gap=Math.max(nameGap*name,barrier+cone*rise*name);
  const distance=outer-end*fit;
  const span=priceGap+priceWidth;
  const desired=Math.min(1,distance/span,plateLimit(batch,m,z,1,end*fit,priceWidth,span,tilt,0,0));
  const {gap:padding,angle:priceTilt}=avoidHardware(batch,z,end*fit,fit,tilt,desired,cap);
  const allowed=Math.min(distance,priceWidth*plateLimit(batch,m,z,1,end*fit,priceWidth,priceWidth,priceTilt,0,0));
  const inset=Math.max(0,Math.min(padding,allowed-priceWidth*minimum));
  const price=Math.max(minimum,Math.min(desired,(distance-inset)/priceWidth,
    plateLimit(batch,m,z,1,end*fit,priceWidth,span,priceTilt,inset,0)));
  const offset=Math.max((priceGap+priceWidth/2)*price,priceWidth*price/2+inset);
  return {tilt,cap,name,gap,price,priceTilt,offset};
}

const plateWidth=(words,least)=>Math.max(least,widthOf(words,signHeight,lettering,'plate'));
const nameWidthOf=item=>plateWidth(item.label,signWidth), priceWidthOf=item=>plateWidth(readingText(item.text,item),costWidth);

export function berthSigns(label,item,chosen) {
  const model = label(item.label,nameWidthOf(item),signHeight,{align:'right',size:lettering,background:chosen?'#164659':'#0d202c',weight:680,fit:true});
  const cost = label(readingText(item.text,item),priceWidthOf(item),signHeight,{
    size:lettering,background:chosen?'#f8eac8':'#0d202c',color:chosen?'#10242e':'#fff5d9',weight:740,fit:true,
  });
  return [model,cost];
}

function berthPlate(width) {
  const plate=new THREE.PlaneGeometry(width,signHeight,1,3);
  plate.setIndex([0,2,1,2,3,1,4,6,5,6,7,5]);
  const {uv}=plate.attributes;
  uv.array.set([0,1,1,1,0,0,1,0,1,0,0,0,1,1,0,1]);
  return plate;
}

export function metalwork(kit) {
  const {pixels,ready} = imprint('port/noise',256,4*256);
  let seed = 12713;
  if(!ready) for(let i=0;i<pixels.length;i++) pixels[i] = (seed=Math.imul(seed,1664525)+1013904223) >>> 24;
  const noise = new THREE.DataTexture(pixels,256,256);
  noise.wrapS = noise.wrapT = THREE.RepeatWrapping;
  noise.magFilter = THREE.LinearFilter;
  noise.minFilter = THREE.LinearMipmapLinearFilter;
  noise.generateMipmaps = noise.needsUpdate = true;
  kit.release(()=>noise.dispose());
  const shadow = shadows(kit);
  const ends = new Float32Array(9);
  const reaches = new Float32Array(9).fill(berthDeck.length/2);
  const setback = new THREE.Vector2();
  const hoists = [new THREE.Vector4(),new THREE.Vector4()];
  const hoist = {value:0, fraction:0};
  const seat = new THREE.Vector3();
  const plates=new Map();
  let opening=0,side=1;
  function letter(plate) {
    const {position}=plate.attributes;
    for(let i=2;i<6;i++) position.setY(i,signHeight*(.5-side));
    position.needsUpdate=true;
    plate.setDrawRange(side===0 ? 6 : 0,side===0 || side===1 ? 6 : 12);
  }
  function plateOf(width) {
    if(!plates.has(width)) {
      plates.set(width,berthPlate(width));
      letter(plates.get(width));
    }
    return plates.get(width);
  }
  kit.animate?.(t=>{opening=THREE.MathUtils.smootherstep(t,0,.68);});
  prepareLayout(kit,eye=>{
    const tabletop=kit.phase.folded && kit.phase.config?.tabletop;
    const reference=tabletop && kit.phase.config.seat;
    if(reference) kit.root.worldToLocal(seat.copy(reference));
    else seat.copy(eye);
    const across=seat.z/Math.max(1,Math.hypot(seat.x,seat.z));
    const front=THREE.MathUtils.smoothstep(across,-.18,.018);
    const rear=THREE.MathUtils.smoothstep(-across,-.18,.018);
    batch.faces=front+rear;
    if(front/batch.faces!==side) {
      side=front/batch.faces;
      plates.forEach(letter);
    }
    hoist.fraction=tabletop ? opening*(1-THREE.MathUtils.smoothstep(kit.phase.closeup||0,0,.8)) : 0;
    hoist.value=fullLift*hoist.fraction;
    material.uniforms.berthScale.value=fitReadings(kit,batch);
  });
  kit.phase.harborScale=(config,limit,detail,lift,angle)=>harborScale(kit,batch,config,limit,detail,lift,angle);
  const material = portLight(kit,shadow,noise,ends,reaches,setback,hoists);
  function batch(shape,base,faceMode) {
    const transforms = base?.transforms.slice() ?? [];
    const colors = base?.colors.slice() ?? [];
    const sections = base?.sections.slice() ?? [];
    const part = new THREE.Object3D();
    function box(x,y,z,w,h,d,tint,roll=0,yaw=0,pitch=0,kind=surface.steel,left=1,right=1) {
      part.position.set(x,y,z);
      part.scale.set(w,h,d);
      part.rotation.set(pitch,yaw,roll);
      part.updateMatrix();
      shape?.(part.matrix,y,kind);
      const mode=faceMode?.(kind,left,part);
      const paint = new THREE.Color(tint);
      const copies=mode===faces.both?2:1;
      for(let side=0;side<copies;side++) {
        sections.push(side ? -1-kind : kind,left,mode || right);
        part.matrix.toArray(transforms,transforms.length);
        paint.toArray(colors,colors.length);
      }
    }
    function fixed(key,draw,...extra) {
      const arrays = [transforms,colors,sections,...extra];
      const get = scenerySet('port/'+key,()=>{
        const starts = arrays.map(a=>a.length);
        draw(box,beam);
        return arrays.map((a,i)=>new Uint8Array(new Float64Array(a.splice(starts[i])).buffer));
      });
      arrays.forEach((a,i)=>{
        const bytes = get(i);
        const values = bytes.byteOffset%8 ? new Float64Array(bytes.slice().buffer)
          : new Float64Array(bytes.buffer,bytes.byteOffset,bytes.byteLength/8);
        const offset = a.length;
        a.length += values.length;
        for(let j=0;j<values.length;j++) a[offset+j]=values[j];
      });
    }
    function mount(name, parent, visibleFaces = faceMode?3:4) {
      if(!faceMode && visibleFaces===3) for(let i=2;i<sections.length;i+=3) sections[i]=faces.oblique;
      const attribute = (a,size)=>new THREE.InstancedBufferAttribute(new Float32Array(a),size);
      const mesh = new THREE.InstancedMesh(new THREE.BoxGeometry(),material,0);
      mesh.name = name;
      mesh.geometry.setAttribute('section',attribute(sections,3));
      mesh.instanceMatrix = attribute(transforms,16);
      mesh.instanceColor = attribute(colors,3);
      mesh.count = mesh.instanceMatrix.count;
      mesh.userData.unlit = true;
      const geometry = mesh.geometry;
      const indices = geometry.index.array;
      const order = [0,2,4,5,1,3];
      geometry.setIndex(order.flatMap(side=>Array.from(indices.slice(side*6,side*6+6))));
      geometry.clearGroups();
      geometry.setDrawRange(0,visibleFaces*6);
      if (!parent) {
        mesh.userData.light = true;
        mesh.raycast = () => {};
      } else {
        mesh.raycast = (ray,hits)=>{
          const count = geometry.drawRange.count;
          geometry.setDrawRange(0,36);
          try { THREE.InstancedMesh.prototype.raycast.call(mesh,ray,hits); }
          finally { geometry.setDrawRange(0,count); }
        };
      }
      (parent ?? kit.root).add(mesh);
      return mesh;
    }
    function beam(a,b,width,depth,tint,kind) {
      const dx=b[0]-a[0], dy=b[1]-a[1], dz=b[2]-a[2];
      box((a[0]+b[0])*.5,(a[1]+b[1])*.5,(a[2]+b[2])*.5,
        Math.hypot(dx,dy,dz),width,depth,tint,Math.atan2(dy,Math.hypot(dx,dz)),Math.atan2(-dz,dx),0,kind);
    }
    return { box, mount, transforms, colors, sections, fixed };
  }
  return Object.assign(batch,{endpoints:[],names:[],prices:[],outer:[],open:[],nameSpan,silhouettes:[],noise,shadow,ends,reaches,setback,material,hoist,hoists,seat,plateOf});
}

const cargoPaint = [0xba3824,0x167591,0xffae34,0x287e69,0x204882,0xeb602e,0xdcd6b4,0x842e34];
const brass = new THREE.Color(0xffba51);
const rust = new THREE.Color(0x94502b);
const teal = new THREE.Color(0x34bac3);

function containers(box,length,paint) {
  const count = Math.ceil(length/3.6), w = length/count;
  for(let j=0;j<count;j++) box(start+w*(j+.5),cargoCentre,0,w,cargoHeight,cargoDepth,paint(j),0,0,0,surface.cargo);
  if (w < .42) return count;
  const shade = j=>new THREE.Color(paint(j)).multiplyScalar(.49);
  for(let j=0;j<count;j++) box(start+w*(j+.5),2.07,.92,w,.095,.09,shade(j));
  box(start+length/2,2.07,-.92,length,.095,.09,0x1d2a31);
  for(let j=0;j<=count;j++) {
    const joint = j>0 && j<count, width = joint ? .248 : .124;
    const x = start+w*j+(joint ? 0 : j ? -.062 : .062);
    const tone = shade(Math.min(j,count-1));
    box(x,1.34,.96,width,1.47,.06,tone);
    box(x,2.07,0,width,.093,1.87,tone);
    box(x,2.13,.88,width*.77,.04,.1,0xe4c994);
  }
  return count;
}

function stack(box,x,w,color) {
  const shade = new THREE.Color(color).multiplyScalar(.42);
  box(x,2.66,-.12,w-2*stackInset,1.22,1.66,color,0,0,0,surface.cargo);
  box(x,latchHeight,.72,w-2*stackInset,latchDepth,.08,shade);
}

const carrierPaint = 0xffae34;

const carrierSpan = 2*transferReach+1.8;

function straddle(box,length) {
  const at = start+length/2, kind = surface.steel+transferMotion;
  for(const x of [-.38,.38]) {
    for(const z of [-1.2,1.2]) box(at+x,2.1,z,.11,3.04,.11,carrierPaint,0,0,0,kind);
    box(at+x,3.66,0,.14,.16,carrierBeam,carrierPaint,0,0,0,kind);
  }
  for(const z of [-1.2,1.2]) box(at,.67,z,.98,.14,.18,0x26343c,0,0,0,kind);
  box(at,3.42,0,.74,.06,1.74,0x24313a,0,0,0,kind);
  box(at+.3,3.44,1.1,.3,.28,.26,0xdfdac7,0,0,0,kind);
  box(at,beaconHeight,0,.1,beaconDepth,.1,new THREE.Color(1.6,.88,.3),0,0,0,kind);
}

function unmeasured(item) {
  return item.state === 'unavailable' || item.value == null;
}

function valueLength(kit,item) {
  return unmeasured(item) ? 0 : run*(item.value/kit.exhibit.max);
}

function priceTagClear(kit,i,from,to) {
  const items = kit.exhibit.items, air = 3;
  return [items[i-1],items[i+1]].every(next=>{
    if(!next) return true;
    const tag = start+valueLength(kit,next)+priceGap;
    return to < tag-air || from > tag+priceWidthOf(next)+air;
  });
}

function workingReach(end,priceWidth) {
  const tag = end+priceGap+priceWidth;
  const post = postPitch*Math.ceil((tag+lastPost)/postPitch)-lastPost;
  return Math.min(pierLength/2,post+pierLength/2-lastPost);
}

export function pier(batch) {
  const {box,transforms,colors,sections,fixed} = batch();
  const rails = [], spans = [];
  const span = (...part)=>{ spans.push(transforms.length/16); box(...part); };
  span(0,.2,0,pierLength,.5,1.46,0x0c1720);
  const deck = sections.length;
  span(0,.52,0,pierLength,.13,2.96,0x526066,0,0,0,surface.pier);
  const supports=transforms.length;
  for(const x of [-34.35,-12.5,12.5,34.35]) {
    box(x,-8.96,0,1.13,17.85,2.4,0x16334a);
    box(x,-1.09,0,1.66,1.9,2.64,0xcb6920);
    for(const side of [-1,1]) box(x,-8.97,1.21*side,.21,17.89,.11,0xe0a550);
  }
  for(const side of [-1,1]) for(const end of [-1,1]) {
    box(end*23.43,-2.29,side*1.16,23.15,.58,.53,0x24546a);
    box(end*23.43,-2.59,side*1.32,23.17,.12,.31,0xe28234);
    box(end*12.5,-1.81,side*1.34,1.37,.18,.14,new THREE.Color(1.93,.94,.28));
  }
  const topside = transforms.length/16;
  for(const side of [-1,1]) {
    rails.unshift(transforms.length/16);
    span(0,.47,side*1.55,pierLength,.224,.13,brass,0,0,0,surface.guard);
    span(0,.605,side*1.418,pierLength,.064,.165,brass,0,0,0,surface.guard);
    spans.push(transforms.length/16);
    fixed('rail'+side,()=>{
      box(0,.12,side*1.55,pierLength,.18,.14,0x101820);
      for(let j=-lastPost;j<=lastPost;j+=postPitch) {
        box(j,.23,side*1.54,.68,.78,.26,0x11212a);
        box(j,.72,side*1.31,.26,.24,.24,0x24313a);
        box(j,.86,side*1.31,.37,.08,.33,0xf4b543);
        box(j,.928,side*1.31,.178,.068,.158,new THREE.Color(1.44,.669,.16));
      }
      if(side>0) for(let j=0;j<=divisions;j++) box(start+run*j/divisions,.65,1.08,.079,.04,j%5===0?.46:.2,0xefebbc);
    });
  }
  return {transforms,colors,sections,rails,deck,supports,spans,topside,ruler:transforms.length/16-divisions-1};
}

function moor(base,reach) {
  const transforms = [], colors = [], sections = [], kept = new Map();
  const spans = new Set(base.spans);
  for(let k=0;k<base.transforms.length/16;k++) {
    const entry = base.transforms.slice(k*16,k*16+16);
    if(spans.has(k)) {
      const left = entry[12]-entry[0]/2, right = Math.min(entry[12]+entry[0]/2,reach);
      entry[0] = right-left;
      entry[12] = (left+right)/2;
    } else if(k>=base.topside && entry[12]+entry[0]/2>reach) continue;
    kept.set(k,transforms.length/16);
    transforms.push(...entry);
    colors.push(...base.colors.slice(k*3,k*3+3));
    sections.push(...base.sections.slice(k*3,k*3+3));
  }
  return {...base,transforms,colors,sections,ruler:kept.get(base.ruler),rails:base.rails.map(r=>kept.get(r))};
}

function obstacles(batch,z,transforms,from,carrier) {
  const profile=[];
  for(let i=from;i<transforms.length;i+=16) {
    const top=transforms[i+13]+transforms[i+5]/2;
    if(top<=signBase) continue;
    const right=transforms[i+12]+(Math.abs(transforms[i])+Math.abs(transforms[i+8]))/2+(i>=carrier?transferReach:0);
    const left=2*transforms[i+12]-right;
    const radius=Math.abs(transforms[i+14])+(Math.abs(transforms[i+2])+Math.abs(transforms[i+10]))/2;
    if(profile.some(p=>p.top>=top && p.right>=right && p.left<=left && p.radius>=radius)) continue;
    for(let j=profile.length-1;j>=0;j--) {
      const p=profile[j];
      if(p.top<=top && p.right<=right && p.left>=left && p.radius<=radius) profile.splice(j,1);
    }
    profile.push({z,top,left,right,radius});
  }
  batch.silhouettes.push(...profile);
}

export function berth(kit,batch,pierBase,item,i,z) {
  const row = new THREE.Group();
  row.name = item.label;
  row.position.z = z;
  kit.root.add(row);
  kit.pick(row,item);
  let chosen = item.id === kit.selected;
  const missing = unmeasured(item);
  const length = valueLength(kit,item);
  const nameWidth = batch.names[i] = nameWidthOf(item), priceWidth = batch.prices[i] = priceWidthOf(item);
  const reach = workingReach(start+length,priceWidth);
  batch.nameSpan = Math.max(batch.nameSpan,nameGap+nameWidth);
  batch.endpoints[i] = start+length;
  batch.reaches[i] = reach;
  batch.outer[i] = reach+priceWidth-costWidth;
  const base = moor(pierBase,reach);
  const {box,mount,transforms,colors,sections} = batch(null,base);
  sections[base.deck] += i;
  const cargoStart = transforms.length;
  const count = length>0 ? containers(box,length,j=>j%3===0 ? kit.color(item,i) : cargoPaint[(j*5+i*3)%cargoPaint.length]) : 0;
  const stacks=transforms.length;
  for(let j=0;j<count-1;j++) {
    const w = length/count;
    if((j*7+i*3)%5<3 && priceTagClear(kit,i,start+w*j,start+w*(j+1))) stack(box,start+w*(j+.5),w,cargoPaint[(j*3+i*5+1)%cargoPaint.length]);
  }
  const stackEnd=transforms.length;
  const end = start+length;
  if(length>.42) {
    for(const s of [-1,1]) {
      box(end-.023,1.32,s*.45,.051,1.37,.85,0x374650);
      for(const offset of [-.26,.26]) box(end-.012,1.32,s*.45+offset,.046,1.42,.06,0xdfdac7);
    }
  }
  const markerStart = transforms.length;
  if (length>0) {
    box(end,markerTop,0,.23,.12,2.64,brass,0,0,0,surface.guard);
    for(const side of [-1,1]) box(end,1.38,1.2*side,.15,1.59,.15,brass,0,0,0,surface.guard);
    if(length<.65) {
      for(const side of [-1,1]) box(end+.55,2.18,side*.32,.15,.1,1.3,brass,0,-side*1.05,0,surface.guard);
    }
  } else if(missing) {
    for(const side of [-1,1]) box(end,lowMarker,0,2.42,.16,.28,0xff8856,0,side*.79);
  } else {
    box(end,lowMarker,0,1.58,.105,1.58,0x18364a);
    for(let j=0;j<12;j++) {
      const a = j*Math.PI/6;
      box(end+.84*Math.sin(a),lowMarker,.84*Math.cos(a),.47,.16,.2,brass,0,a,0,surface.guard);
    }
  }
  const markerEnd=transforms.length;
  if(!length) {
    for(const side of [-1,1]) box(end+(missing ? .63*side:0),1,side*(missing ? .63:.84),.11,1,.11,brass);
  }
  const carrierStart = transforms.length;
  if(length>=carrierSpan) straddle(box,length);
  obstacles(batch,z,transforms,cargoStart,carrierStart);
  const masts=transforms.length;
  const deck=base.deck/3*16;
  const pierTop=transforms[deck+13]+transforms[deck+5]/2;
  for(const x of [start-nameGap-nameWidth/2,end+priceGap+priceWidth/2]) box(x,(signBase+pierTop)/2,0,.14,signBase-pierTop,.14,brass);
  const mesh = mount('Mooring berth',row,3);
  const cast = mesh.raycast;
  mesh.raycast = (ray,hits)=>{
    const count = mesh.count;
    mesh.count = (carrierStart-offset)/16;
    try { cast(ray,hits); }
    finally { mesh.count = count; }
  };
  mesh.computeBoundingSphere();
  const live = mesh.instanceMatrix.array;
  const keel=transforms[13]-transforms[5]*.5;
  function telescope() {
    const lift=row.position.y, head=lift+Math.min(0,lift+keel);
    for(let k=base.supports;k<base.rails[1]*16;k+=16) {
      const scale=Math.min(1,(head+.23)/(transforms[k+5]*.5-transforms[k+13]));
      live[k+5]=transforms[k+5]*scale;
      live[k+13]=transforms[k+13]*scale+head-lift;
    }
  }
  const signs = berthSigns(kit.label,item,chosen);
  const [model,cost] = signs;
  for(const [sign,width] of [[model,nameWidth],[cost,priceWidth]]) {
    const original=sign.geometry;
    kit.release(()=>original.dispose());
    sign.geometry=batch.plateOf(width);
  }
  model.position.set(start-nameGap-nameWidth/2,signBase,0);
  cost.position.set(end+priceGap+priceWidth/2,signBase,0);
  row.add(model,cost);
  kit.prepareView(()=>{
    const eye = batch.seat;
    const fit=mesh.material.uniforms.berthScale.value;
    const signCentre=batch.view?.mount??signBase;
    model.position.y=cost.position.y=signCentre;
    const aim=facing(batch,batch.hoist.value+signCentre,z);
    const layout=batch.view ? faceBerth(batch,kit.root.matrixWorld.elements,z,aim,fit,i) : openBerth(batch,i,fit);
    const {name,price,cap:room,tilt=aim,priceTilt=tilt}=layout;
    const resized=fit!==scale;
    const raised=row.position.y!==batch.hoist.value;
    if(resized) {
      scale=fit;
      measure();
      if(carrierStart<masts) mesh.geometry.attributes.section.needsUpdate=true;
      reveal(fraction);
    }
    priceOffset=layout.offset;
    if(raised) {
      row.position.y=batch.hoist.value;
      telescope();
    }
    model.position.x=start*scale-layout.gap-nameWidth*Math.min(name,room)/2;
    const seen=kit.phase.captions??1;
    for(const sign of signs) {
      sign.material.opacity=seen;
      const cap=sign===model?name:price;
      const size=Math.min(cap,room);
      sign.scale.set(size,Math.min(batch.faces*cap,room),size);
      sign.rotation.x=sign===cost ? -priceTilt : -tilt;
    }
    seatSigns(raised||resized);
  });
  let fraction, offset = 0, scale = 1, priceOffset = priceGap+priceWidth/2;
  function seatSigns(dirty) {
    cost.position.x = (start+length*(fraction??1))*scale+priceOffset;
    const mounted=batch.view && model.layers.isEnabled(0);
    mesh.count=((mounted?transforms.length:masts)-offset)/16;
    if(mounted) {
      let p=masts-offset;
      for(const sign of signs) {
        const tilt=-sign.rotation.x;
        const c=Math.cos(tilt), s=Math.sin(tilt);
        const arm=signHeight*sign.scale.y/4;
        const r=transforms[masts+10]/2;
        const height=sign.material.opacity*Math.max(0,sign.position.y-pierTop-arm*c-r*Math.abs(c)*s/(1+Math.abs(c)));
        const dz=arm*s-r*c;
        if(live[p+5]!==Math.fround(height)||live[p+12]!==Math.fround(sign.position.x)||live[p+14]!==Math.fround(dz)) {
          dirty=true;
          live[p+5]=height;
          live[p+12]=sign.position.x;
          live[p+13]=pierTop+height/2;
          live[p+14]=dz;
        }
        p+=16;
      }
    }
    if(!length) {
      const centre=batch.aperture ? markerTop : lowMarker;
      const height=centre-.08-pierTop;
      for(let j=markerStart;j<markerEnd;j+=16) {
        if(live[j-offset+13]!==Math.fround(centre)) {
          live[j-offset+13]=centre;
          dirty=true;
        }
      }
      for(let j=markerEnd;j<carrierStart;j+=16) {
        if(live[j-offset+5]!==Math.fround(height)) {
          live[j-offset+5]=height;
          live[j-offset+13]=pierTop+height/2;
          dirty=true;
        }
      }
    }
    if(stackEnd>stacks) {
      const view=batch.aperture;
      const slope=view?(view.low-fullLift-markerTop)/Math.hypot(measuredSide,view.far):Infinity;
      const limit=markerTop+(batch.lane-cargoDepth/2)*slope;
      const rise=Math.min(1,(limit-cargoRoof)/(stackRoof-cargoRoof));
      for(let j=stacks;j<stackEnd;j+=16) {
        const height=transforms[j+5]*rise;
        if(live[j-offset+5]!==Math.fround(height)) {
          live[j-offset+5]=height;
          live[j-offset+13]=cargoRoof+(transforms[j+13]-cargoRoof)*rise;
          dirty=true;
        }
      }
    }
    if(dirty) mesh.instanceMatrix.needsUpdate=true;
  }
  function measure() {
    for(let j=base.ruler*16;j<cargoStart;j+=16) {
      live[j-offset]=transforms[j]*scale;
      live[j-offset+12]=transforms[j+12]*scale;
    }
    const section=mesh.geometry.attributes.section;
    for(let j=carrierStart;j<masts;j+=16) section.setY((j-offset)/16,scale);
  }
  function reveal(next = 1) {
    fraction = next;
    for(let j=cargoStart;j<carrierStart;j+=16) {
      const k = j-offset;
      if(j<markerStart) {
        live[k] = transforms[j]*fraction*scale;
        live[k+12] = (start+(transforms[j+12]-start)*fraction)*scale;
      } else {
        live[k] = (!chosen && j===markerStart && length>0 ? .145 : transforms[j])*scale;
        live[k+8] = transforms[j+8]*scale;
        live[k+12] = (transforms[j+12]-length*(1-fraction))*scale;
      }
    }
    const grown = THREE.MathUtils.smoothstep(fraction,.86,1);
    for(let j=carrierStart;j<masts;j+=16) {
      const k = j-offset;
      live[k] = transforms[j]*grown*scale;
      live[k+5] = transforms[j+5]*grown;
      live[k+10] = transforms[j+10]*grown;
      live[k+12] = (start+(transforms[j+12]-start)*fraction)*scale;
    }
    batch.ends[i] = (start+length*fraction)*scale;
  }
  function fitRails(attribute,source) {
    const {array,itemSize} = attribute;
    if(chosen) array.set(source);
    else {
      for(const r of base.rails) array.copyWithin((r+1)*itemSize,(r+2)*itemSize);
      array.fill(0,mesh.count*itemSize);
    }
  }
  function paint() {
    offset = chosen ? 0 : base.rails.length*16;
    mesh.count = (transforms.length-offset)/16;
    if(!chosen) for(const r of base.rails) mesh.setColorAt(r,rust);
    const section = mesh.geometry.attributes.section;
    fitRails(mesh.instanceMatrix,transforms);
    telescope();
    fitRails(mesh.instanceColor,colors);
    fitRails(section,sections);
    if(!chosen && !missing) {
      const trim=(markerStart-offset)/16+(length ? 0 : 1);
      for(let j=trim;j<(markerEnd-offset)/16;j++) mesh.setColorAt(j,teal);
    }
    if(scale!==1) measure();
    mesh.instanceColor.needsUpdate = section.needsUpdate = true;
  }
  if(!chosen) paint();
  else telescope();
  let spare;
  kit.onSelection?.(id=>{
    const selected = id===item.id;
    if(selected===chosen) return;
    if(!spare) {
      spare = berthSigns(kit.label,item,selected);
      kit.release(()=>spare.forEach(sign=>kit.retire(sign)));
    }
    chosen = selected;
    signs.forEach((sign,j)=>{
      const other = spare[j];
      [sign.material.map,other.material.map] = [other.material.map,sign.material.map];
      [sign.userData,other.userData] = [other.userData,sign.userData];
    });
    paint();
    reveal(fraction);
    seatSigns(true);
  });
  kit.animate(t=>{
    const next = THREE.MathUtils.smootherstep(t,.024*i,.78+.024*i);
    if(next!==fraction) {
      reveal(next);
      seatSigns(true);
    }
  });
}
