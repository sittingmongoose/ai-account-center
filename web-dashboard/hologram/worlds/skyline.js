import { keepInWindow, prepareLayout } from './scene-view.js';
import { signFade } from './sign-fade.js';
import { connectLeader } from './leader.js';
import { legible, lettersOf, rowsOf, wrapped } from './lettering.js';
import * as THREE from 'three';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';
import { pedestrians } from './pedestrians.js';
import { defaults } from '../eye.js';
import { readingText } from '../guides.js';
import { avenue } from './boulevard-art.js';
import { skylineSize, tower } from './towers.js';
import { boulevard } from './boulevard.js';
import { district } from './district.js';
import { nightAirship } from './night-airship.js';
import { metro } from './metro.js';
import { plaza, rain } from './rain.js';
import { cover, streetReach } from './skyline-shelter.js';
import { streetProjection } from './city-depth.js';
import { scenicDepth } from './scenic-depth.js';
import { reflections } from './mirror.js';

const rowRoom=17, rowWidth=14.7, nameSize=.83, limitSize=.82, amountSize=.86, resting=.846;

export function towerNames(items,title='') {
  const told=words=>title.toLowerCase().startsWith(words.toLowerCase());
  const rows=items.map(item=>{
    const parts=item.label.split(' · ');
    const service=item.provider || (item.accountId ? parts[0] : '');
    const owner=item.owner || (item.accountId ? parts[1] : '') || '';
    const window=(item.series || (item.accountId ? parts.slice(2).join(' · ') : item.label)).split(' · ');
    return { service, owner, window };
  });
  const initials=rows.map(row=>row.owner.split('@')[0]);
  const names=rows.map(({service,owner,window},i)=>{
    const duplicate=rows.some((row,j)=>i!==j && initials[i]===initials[j] && owner!==row.owner);
    const who=duplicate ? owner : initials[i];
    const heading=[service,...window].filter(Boolean).join(' · ');
    const limit=[...told(service) || service===owner ? [] : [service],...window.filter(part=>!told(part))].filter(Boolean).join(' · ');
    return { name:who || heading, window:who ? limit : '' };
  });
  const repeated=names.map(({name,window})=>name+'\0'+window);
  return names.map(({name,window},i)=>({
    name:repeated.indexOf(repeated[i])===repeated.lastIndexOf(repeated[i]) ? name : (i+1)+' · '+name,
    window,
  }));
}

function placard(kit, building, item, label, centered, signs) {
  const {levelY,roofY} = building.userData;
  let active = item.id === kit.selected;
  const sign = Math.sign(building.position.x);
  const group = new THREE.Group();
  group.name = 'Skyline reading';
  const name = wrapped(label.name,rowRoom), limit = wrapped(label.window,rowRoom);
  const nameHeight = 2.3*rowsOf(name), limitHeight = label.window ? 2.1*rowsOf(limit) : 0;
  const added = nameHeight-2.3+(label.window ? limitHeight-2.1 : 0), plate = (label.window ? 9.05 : 7.05)+added;
  const reading = readingText(item.text,item);
  const letters = Math.min(lettersOf(name,rowWidth,nameHeight,nameSize,'shadow'),resting*lettersOf(reading,14,4.4,amountSize,'shadow'),
    label.window ? lettersOf(limit,rowWidth,limitHeight,limitSize,'shadow') : Infinity);
  const legend = kit.label(name,rowWidth,nameHeight,{size:nameSize,weight:660,shadow:true,fit:true});
  if (label.window) {
    const duration = kit.label(limit,rowWidth,limitHeight,{size:limitSize,weight:630,color:'#c3e2ff',shadow:true,fit:true});
    duration.position.y = .64+limitHeight/2;
    group.add(duration);
  }
  const amount = kit.label(reading,14,4.4,{size:amountSize,weight:680,shadow:true,fit:true});
  amount.scale.setScalar(active ? 1 : resting);
  kit.onSelection?.(id=>{
    active = id === item.id;
    amount.scale.setScalar(active ? 1 : resting);
  });
  legend.position.y = (label.window ? .68+limitHeight : .71)+nameHeight/2;
  amount.position.y = -1.36;
  group.add(legend,amount);
  for (const ink of group.children) {
    ink.renderOrder = 25;
    ink.material.depthTest = false;
    ink.userData.light = true;
    ink.userData.overlay = true;
    kit.pick(ink,item);
  }
  const glass=new THREE.Mesh(new THREE.PlaneGeometry(16.1,plate),
    artwork.night.nameplate(architecture,1.8*(plate-added)/plate));
  glass.name='Rain glass';
  glass.userData.overlay=glass.userData.light=true;
  glass.position.set(0,(label.window ? .8 : -.2)+added/2,-.04);
  glass.renderOrder=24;
  kit.pick(glass,item);
  group.add(glass);
  const high = levelY ?? roofY*.64;
  const x = building.position.x;
  const z = building.position.z+5.26;
  const home = new THREE.Vector3(x+sign*10,centered ? 36.8 : Math.min(36.8,Math.max(16,high+8)),z+1.1);
  group.position.copy(home);
  const panel = home.y*defaults.eyeZ < (kit.root.position.z+home.z)*defaults.eyeY ? 1 : 0;
  const {width,height} = glass.geometry.parameters;
  const matrix = new THREE.Matrix4();
  const frustum = new THREE.Frustum();
  const points = [new THREE.Vector3(x+sign*.5,high,z),new THREE.Vector3(),new THREE.Vector3()];
  const geometry = new THREE.BufferGeometry().setFromPoints(points);
  function connect(fold) {
    if (fold) group.updateMatrix();
    const transform = fold ? group.matrix : matrix.makeTranslation(home);
    const edge = fold ? glass.position.y-height/2 : -3.74;
    const depth = fold ? glass.position.z : 0;
    points[1].set(-sign*3,edge,depth).applyMatrix4(transform);
    points[2].set(sign*3.8,edge,depth).applyMatrix4(transform);
    connectLeader(geometry,points);
  }
  connect(false);
  const line = new THREE.Line(geometry,new THREE.LineBasicMaterial({color:0xfff6e6,transparent:true,depthWrite:false}));
  line.userData.light = true;
  line.raycast = () => {};
  line.renderOrder = 22;
  kit.root.add(line,group);
  const turnedTo = signFade(kit.phase), reachesFront = signFade(kit.phase);
  let seen = 1, joined = 1, shown = 0;
  function ink() {
    shown = group.userData.reveal*seen*(kit.phase.captions ?? 1);
    group.visible = shown>0;
    line.visible = shown*joined>0 && levelY != null;
    line.material.opacity = shown*joined*.9;
    for (const part of group.children) part.material.opacity = shown*(part===glass ? (active?.84:.67) : 1);
    glass.material.uniforms.opacity.value = glass.material.opacity;
  }
  kit.animate(t => {
    group.userData.reveal = THREE.MathUtils.smoothstep(t,.79,.99);
    ink();
  });
  const view = new THREE.Vector3();
  const pack=signs.mount(group,connect,glass.position);
  building.updateMatrix();
  building.matrixAutoUpdate=false;
  let shifted = false;
  prepareLayout(kit,eye => {
    const {config,passes} = kit.phase;
    const table=!!config?.tabletop && passes?.length===2;
    const show = kit.phase.expanded !== true && (table || active || Math.abs(eye.x)<.76*Math.max(.01,Math.abs(eye.z)));
    seen = turnedTo(show).share;
    joined = reachesFront(table || eye.z>0).share;
    ink();
    group.position.copy(home);
    group.scale.setScalar(1);
    const lift=table ? 1-THREE.MathUtils.smoothstep(kit.phase.closeup||0,0,.78) : 0;
    const heightScale=1+.49*lift;
    const rake=-.185*lift*THREE.MathUtils.smoothstep(config?.angle??defaults.angle,113,138);
    building.scale.y=heightScale;
    building.updateMatrix();
    building.matrix.elements[6]=rake*heightScale;
    const yaw=table ? kit.root.rotation.y : 0;
    const sine=Math.sin(yaw),cosine=Math.cos(yaw);
    const reach=5.26/Math.max(Math.abs(sine),Math.abs(cosine));
    points[0].set(x+sign*.5*cosine-sine*reach,high*heightScale,building.position.z+cosine*reach+rake*high*heightScale);
    group.position.y=home.y*heightScale;
    if (table) {
      group.position.x+=sign*4.8;
      group.position.z+=rake*group.position.y;
      if (centered) {
        group.position.y+=7;
        group.position.z-=4;
      }
      view.set(0,config.seat?.y??314,config.seat?.z??248);
    }
    else view.copy(eye).applyMatrix4(kit.root.matrixWorld);
    const framed = keepInWindow(kit,group,glass.geometry.parameters,glass.position,1/6);
    if (!framed) {
      group.scale.setScalar(legible(kit,group.position,letters));
      group.lookAt(view);
    }
    if (framed) glass.material.uniforms.opacity.value = .95*shown;
    const fold = (table || config?.stripMm>0) && passes?.length===2;
    if (fold) {
      const {camera} = passes[table?0:panel];
      group.updateWorldMatrix(false,false);
      frustum.setFromProjectionMatrix(matrix.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse).multiply(group.matrixWorld));
      view.copy(glass.position);
      for (let iteration=0;iteration<4;iteration++) for (let i=0;i<4;i++) {
        const plane = frustum.planes[i], n = plane.normal;
        const radius = (width*Math.abs(n.x)+height*Math.abs(n.y))/2;
        view.addScaledVector(n,Math.max(0,radius+(table?1:.4)-plane.distanceToPoint(view)));
      }
      if (table) pack(matrix,view,width,height);
      group.position.add(view.sub(glass.position).applyQuaternion(group.quaternion));
    }
    const moved = fold || framed;
    if (moved || shifted) {
      if (!table) connect(moved);
      line.material.depthTest = !moved;
    }
    shifted = moved;
  });
}

export function skyline(kit) {
  const {items,start=0} = kit.exhibit;
  const towers = items.map((item,i) => tower(kit,{
    item,index:i+start,x:(i-(items.length-1)/2)*18.7,z:i===1?-5.35:-3.4,
    ...skylineSize(i),
  }));
  const projection=streetProjection(streetReach);
  scenicDepth(kit,projection);
  const {walls,pools}=district(kit);
  projection.include(walls);
  projection.include(pools);
  nightAirship(kit);
  const station=metro(kit);
  const shelter=cover(kit,station);
  const traffic = boulevard(kit);
  avenue(kit);
  artwork.fountain(architecture,kit);
  kit.root.traverse(node => {
    if (node.isMesh && !node.material.transparent) node.layers.enable(reflections);
  });
  projection.include(artwork.night.borough(architecture,kit));
  const commuters=pedestrians(kit,true);
  kit.animate(()=>{
    commuters.scale.y=station.line.scale.y;
    commuters.visible=station.line.visible;
  });
  plaza(kit,towers,traffic.uniforms,shelter);
  rain(kit,shelter);
  for (const name of ['Rain garden','Arcade light pools','Boulevard shadows','Sunburst court','Boulevard mist','Distant boulevard']) kit.root.getObjectByName(name).userData.floods=true;
  for (const name of ['Boulevard','Distant boulevard','Rain garden','Sunburst court']) kit.root.getObjectByName(name).userData.beneath=true;
  const labels = towerNames(items,kit.exhibit.label);
  const signs=artwork.night.skylineSigns(architecture);
  items.forEach((item,i) => {
    placard(kit,towers[i],item,labels[i],towers[i].position.x===0,signs);
  });
  kit.prepareView(()=>signs.layout(kit.phase,kit.root));
}
