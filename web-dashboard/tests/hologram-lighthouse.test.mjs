import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { captionKey } from '../../ios-app/Renderer/labels.js';
import { createProjection, defaults } from '../hologram/projection.js';
import { readingTitle } from '../hologram/readings.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { afloat } from './fixtures/hologram-cutters.mjs';
import { routes } from '../hologram/worlds/coast-clock.js';
import { exhibit } from './browser/optics/samples.js';
import { assembly, createWorld } from '../hologram/stage.js';

const spans = { day: 10, dial: 5.4, map: .26, city: 12.5 };
const week = Array.from({ length: 168 }, (_, i) => ({
  id: 'hour-' + (i * 71 % 173), row: Math.floor(i / 24), col: i % 24,
  value: i === 167 ? 200 : i % 2 ? 100 : .003, state: 'measured',
}));
week[96].value = 0;
week[97].cached = true;
week[98].value = null;
Object.assign(week[99], { state: 'unavailable', value: 800 });
week[100].state = 'projected';
week[101].state = 'partial';
week[102].state = 'over';
week[103].state = 'cached';
week[104].value = -1;
week[105].value = NaN;
const unavailable = new Set([week[98], week[99], week[104], week[105]]);

function near(actual, expected, epsilon = 2e-6) {
  assert.ok(Math.abs(actual - expected) < epsilon, actual + ' differs from ' + expected);
}

function singleDay(mode) {
  return mode === 'day' || mode === 'dial';
}

function center(mode, { row, col }) {
  if (mode === 'day') return [(col - 11.5) * 2.78, 15.6];
  if (mode === 'dial') {
    const angle = col * Math.PI / 12;
    return [26 * Math.sin(angle), 12.8 - 10.4 * Math.cos(angle)];
  }
  return [1.92 + (col - 11.5) * 2.71, 4.14 + row * 2.52];
}

function ratio(item, max) {
  return unavailable.has(item) ? -1 : item.value / max;
}

function height(mode, item, max = 200) {
  return (singleDay(mode) ? 1.32 : .66) + .215 + spans[mode] * Math.max(0, ratio(item, max));
}

function scene(t, heatView, selected = week[99], items = week, max = 100, style = 'cinematic', unit = 'USD') {
  const chart = { kind: 'heat', id: 'heat', heatView, items: [...items].reverse(), max, unit };
  const labels = new Map();
  const rig = assembly(chart, selected.id, style, true, (word, width, height) => {
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(width, height));
    labels.set(word, mesh);
    return mesh;
  });
  t.after(() => rig.dispose());
  const { root, hours, sky } = rig;
  const shore = heatView === 'dial' ? rig.orbit : root;
  if (heatView === 'dial') assert.equal(shore.parent, root);
  const field = shore.children.find(node => node.geometry?.attributes.reading);
  const light = sky.uniforms;
  const view = createProjection();
  const [{ camera }] = view.update({
    width: 390, height: 820, bufferWidth: 780, bufferHeight: 1640,
    framing: { kind: 'heat', heatView, points: rig.points, top: 90, bottom: 640 },
  });
  rig.prepareView(camera.position);
  root.updateMatrixWorld(true);
  const mode = heatView ?? 'day';
  const overhead = {
    pick(x, z, objects) {
      const ray = new THREE.Raycaster(new THREE.Vector3(x, 50, z + 26), new THREE.Vector3(0, -1, 0));
      return ray.intersectObjects(objects)[0];
    },
  };
  function read(item, focus, maximum = 200) {
    const [x, z] = center(mode, item);
    const hit = overhead.pick(x, z, [root]);
    assert.equal(hit?.object === field, true, item.id);
    assert.equal(rig.pick(overhead, x, z), item);
    const data = new THREE.Vector4().fromBufferAttribute(field.geometry.attributes.reading, hit.instanceId);
    assert.deepEqual(data.toArray(), [
      Math.fround(ratio(item, maximum)), Number(item === focus),
      ({ projected: 1, partial: 2, over: 3 })[item.state] ?? 0, Number(item.cached || item.state === 'cached'),
    ], item.id);
    near(hit.point.y, height(mode, item, maximum));
    const matrix = new THREE.Matrix4();
    field.getMatrixAt(hit.instanceId, matrix);
    near(matrix.elements[12], x);
    near(matrix.elements[14], z);
    const axis = new THREE.Vector3().setFromMatrixColumn(matrix, 1);
    near(axis.x, 0);
    near(axis.z, 0);
    near(axis.y, .215 + spans[mode] * Math.max(0, ratio(item, maximum)));
    if (item.value > 0 && item.state !== 'unavailable') assert.ok(axis.y > Math.fround(.215));
  }
  function pick(item) {
    const [x, z] = center(mode, item);
    const p = new THREE.Vector3(x, height(mode, item), z + 26).project(camera);
    const y = 410 * (1 - p.y);
    assert.ok(y > 90 && y < 640, item.id);
    return rig.pick(view, 195 * (1 + p.x), y);
  }
  const select = item => assert.equal(rig.retarget({ ...chart }, item.id), true);
  return { rig, root, hours, chart, field, light, labels, camera, read, pick, select, overhead };
}

const shoreworks = {
  dial: ['Basalt seawall','Hour vents','Reef'], day: ['Basalt seawall','Hour vents','Breakwater boulders'], map: [], city: [],
};

function shore(t,mode) {
  const items=week.map((item,i)=>i%2 ? {...item,value:null,text:'Unavailable',state:'unavailable'} : {...item,value:0,text:'$0',state:'measured'});
  const set=scene(t,mode,items[44],items);
  set.rig.frame(1);
  set.rig.prepareView(set.camera.position);
  set.root.updateMatrixWorld(true);
  return set;
}

for(const [mode,works] of Object.entries(shoreworks)) {
test('every zero and missing hour stays clear of the headland, its plants and stairs and the rocks in the '+mode+' view', t => {
  const {root,camera,field}=shore(t,mode);
  assert.equal(field.count,singleDay(mode) ? 24 : 168);
  const ray=new THREE.Raycaster(), matrix=new THREE.Matrix4();
  for(const name of ['Weathered headland','Sea grass','Keeper trail',...works]) {
    const mesh=root.getObjectByName(name);
    const covered=field.userData.cells.filter((item,i)=>{
      field.getMatrixAt(i,matrix);
      return [[0,0],[-.45,-.45],[.45,-.45],[-.45,.45],[.45,.45]].some(([x,z])=>{
        const cap=new THREE.Vector3(x,1,z).applyMatrix4(matrix).applyMatrix4(field.matrixWorld);
        const hits=[];
        ray.set(camera.position,cap.clone().sub(camera.position).normalize());
        ray.far=camera.position.distanceTo(cap);
        THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
        return hits.length>0;
      });
    });
    assert.deepEqual(covered.map(({row,col})=>row+':'+col),[],name+' covers hours');
  }
});

test('the surf breaks at the foot of the rock and the stairs in the '+mode+' view', t => {
  const {root}=shore(t,mode);
  const {vertexShader,uniforms}=root.getObjectByName('Atlantic swell').material;
  const [line]=vertexShader.match(/float bay=[^]*?coast=min\(coast,length\([^;]*;/);
  const script=line.replace(/p\.xz-vec2\(([^,]+),([^)]+)\)/g,'vec2(p.x-($1),p.z-($2))').replace(/\bfloat /g,'let ');
  const surf=new Function('p','dialMode','fieldMode','smoothstep','length','vec2','min',script+'return coast;');
  const distance=p=>surf(p,uniforms.dialMode.value,uniforms.fieldMode.value,
    (a,b,x)=>THREE.MathUtils.smoothstep(x,a,b),([x,z])=>Math.hypot(x,z),(x,z)=>[x,z],Math.min);
  const foot=new Map();
  for(const name of ['Weathered headland','Keeper trail']) {
    const mesh=root.getObjectByName(name);
    const {attributes:{position},index}=mesh.geometry;
    const corners=Array.from({length:position.count},(_,i)=>root.worldToLocal(mesh.localToWorld(new THREE.Vector3().fromBufferAttribute(position,i))));
    for(let i=0;i<index.count;i++) {
      const a=corners[index.getX(i)], b=corners[index.getX(i%3===2 ? i-2 : i+1)];
      if(a.y*b.y>=0) continue;
      const p=a.clone().lerp(b,a.y/(a.y-b.y)), column=2*Math.round(p.x/2);
      if(p.z>(foot.get(column)?.z??-Infinity)) foot.set(column,p);
    }
  }
  for(let x=-36;x<=2;x+=2) {
    const gap=distance(foot.get(x));
    assert.ok(Math.abs(gap)<1.8,'the surf is '+gap.toFixed(2)+' away from the rock at '+x);
  }
});
}

test('the coast behind the clock keeps its high ledges', t => {
  const {root}=shore(t,'dial');
  const coast=root.getObjectByName('Weathered headland');
  const ray=new THREE.Raycaster();
  for (const [x,z,min] of [[-6.81,-1.6,3.8],[-10.18,-1.33,6.5]]) {
    const origin=coast.localToWorld(new THREE.Vector3(x,25,z));
    ray.set(origin,new THREE.Vector3(0,-1,0));
    const hits=[];
    THREE.Mesh.prototype.raycast.call(coast,ray,hits);
    assert.ok(hits.some(hit=>coast.worldToLocal(hit.point).y>min));
  }
});

const starts=[[0],[30],[45],[0,30]];

function clockHours(items,minutes){
  return items.map(item=>{
    const start=60*item.col+minutes[item.row%minutes.length];
    return start%60?{...item,spans:[[start,start+60]]}:item;
  });
}

for(const minutes of starts){
test('the lifted clock labels fit through a full turn at both lateral limits, even with the dock hidden at minute '+minutes, t=>{
  let passes;
  const labels=[];
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:0,bottom:890};
  const stage=createWorld({
    init(){}, textures:{acquire:()=>null,dispose(){}},measure:()=>size,
    label:(word,w,h,options)=>{
      const mesh=new THREE.Mesh(new THREE.PlaneGeometry(w,h));
      mesh.userData.caption=JSON.parse(captionKey(word,w,h,options));
      mesh.name=word;
      labels.push(mesh);
      return mesh;
    },
    begin(_,views){passes=views;},draw(){},reflect(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  const items=clockHours(week,minutes).map(item=>({...item,text:'$2.14'}));
  stage.set({kind:'heat',id:'heat',heatView:'dial',items,max:200,unit:'USD'},items[20].id,'cinematic',true,'entry');
  for(const [hour,period] of [[12,'AM'],[6,'AM'],[12,'PM'],[6,'PM']]){
    const lines=minutes.map(m=>hour+(m?':'+m:'')+' '+period);
    const dial=labels.find(mesh=>mesh.name===lines.join('\n'));
    assert.ok(dial,lines.join(', '));
    const spec=dial.userData.caption;
    assert.deepEqual(spec.lines,lines);
    assert.equal(spec.fit,true);
    assert.ok(spec.width/spec.height*lines.length>=2.39);
  }
  for(const bottom of [748,890]){
    size.bottom=bottom;
    stage.resize();
    for(const [angle,y,z] of [[111.13,150,120],[90,180,120],[134.06,314,223],[150,500,120]]){
      const config={...defaults,mode:'duo',tabletop:true,angle,auto:true,seat:{x:0,y,z},bendRadius:3.1*360/((180-angle)*Math.PI)};
      for(const x of [-115,115]){
        const eye=new THREE.Vector3(x,y,z);
        for(let turn=0;turn<360;turn+=6){
          stage.frame(config,eye,1,10,true,16,{angle:turn*Math.PI/180});
          for(const mesh of labels){
            assert.ok(mesh.visible);
            const position=mesh.geometry.attributes.position;
            for(let i=0;i<position.count;i++){
              const point=mesh.localToWorld(new THREE.Vector3().fromBufferAttribute(position,i));
              const lower=point.clone().project(passes[1].camera);
              const pane=lower.y<=1 ? passes[1]:passes[0];
              const q=point.project(pane.camera);
              const edge=Math.abs(q.x)*pane.halfWidthMm;
              assert.ok(edge<config.widthMm/2,mesh.name+' at '+turn+' from '+x+' in '+angle+' degrees');
            }
          }
        }
      }
    }
  }
});
}

test('The folded clock raises the readings, hand and sign together without moving the feet or measuring a new value', t => {
  const items = week.map(value => ({...value,text:'$2.14'}));
  const {rig,root,light,field,select} = scene(t,'dial',items[99],items);
  const base = root.getObjectByName('Tidal lift');
  const hand = root.getObjectByName('Hour hand');
  const label = () => root.getObjectByName('Selected local hour');
  const pose = (yaw,eye,progress=1) => {
    root.rotation.y = yaw;
    rig.frame(progress);
    rig.prepareView(eye);
    root.updateMatrixWorld(true);
    const local = node => field.worldToLocal(node.getWorldPosition(new THREE.Vector3()));
    const pivot=field.localToWorld(new THREE.Vector3(0,0,12.8));
    near(pivot.y, light.lift.value);
    near(local(hand).y, 3.28);
    near(local(label()).y, 1.06);
    near(base.getWorldPosition(new THREE.Vector3()).y, 0);
    assert.ok(field.matrix.equals(base.material.uniforms.clockFrame.value));
    assert.equal(base.visible,light.lift.value>.005);
    assert.equal(base.material.uniforms.height,light.lift);
    return pivot.y;
  };
  const eye = new THREE.Vector3(0,314,223);
  near(pose(0,eye),0);
  rig.phase.folded = true;
  rig.phase.config = {tabletop:true,seat:eye};
  near(pose(0,eye,0),0);
  let previous = 0;
  for(let i=1;i<=24;i++) {
    const h = pose(0,eye,i/24);
    assert.ok(h >= previous);
    previous = h;
  }
  near(previous,16.2);
  for(const angle of [0,Math.PI/2,Math.PI,1.5*Math.PI]) {
    const stand = pose(angle,eye);
    for (const side of [-90,90]) near(pose(angle,new THREE.Vector3(side,150,650)),stand);
    for(let i=96;i<120;i++) {
      const item = items[i];
      select(item);
      near(pose(angle,eye),stand);
      assert.equal(field.count,24);
      const index = field.userData.cells.indexOf(item);
      assert.ok(index>=0);
      const [x,z] = center('dial',item);
      const m = new THREE.Matrix4();
      field.getMatrixAt(index,m);
      const p = new THREE.Vector3(x,0,z).applyMatrix4(field.matrixWorld);
      const up=new THREE.Vector3(0,1,0).transformDirection(field.matrixWorld);
      const hit = new THREE.Raycaster(p.addScaledVector(up,100),up.negate()).intersectObject(field)[0];
      assert.equal(field.userData.cells[hit.instanceId],item);
      near(field.worldToLocal(hit.point).y,height('dial',week[i]),5e-6);
      near(m.elements[12],x);
      near(m.elements[14],z);
    }
  }
  near(pose(Math.PI,eye),76.9);
  rig.phase.closeup = 1;
  near(pose(Math.PI,eye),0);
  rig.phase.closeup = 0;
  rig.phase.config.tabletop = false;
  near(pose(Math.PI,eye),0);
  rig.phase.config.tabletop = true;
  rig.phase.folded = false;
  near(pose(Math.PI,eye),0);
});

test('the seated light holds its apparent height and footing and its lantern and hour plates clear the rotating dial',t=>{
  const chart=exhibit('heat');
  const {scene,stage,frame,display,size}=foldedWorld(t,chart);
  const field=scene.getObjectByName('Day clock');
  const beam=scene.getObjectByName('Fresnel beam');
  const tower=scene.getObjectByName('Lighthouse');
  const stone=tower.clone();
  stone.geometry=stone.geometry.clone();
  t.after(()=>stone.geometry.dispose());
  const positions=stone.geometry.attributes.position;
  const original=tower.geometry.attributes.position;
  const bounds=new THREE.Sphere(),vertex=new THREE.Vector3();
  function seatStone() {
    stone.matrixWorld.copy(tower.matrixWorld);
    bounds.copy(tower.geometry.boundingSphere).applyMatrix4(tower.matrixWorld);
    let farthest=0;
    const e=stone.matrixWorld.elements;
    const scale=new THREE.Vector3().setFromMatrixScale(stone.matrixWorld);
    const up=new THREE.Vector3(e[1],e[5],e[9]).divide(scale);
    const level=new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0,1,0),up);
    const flat=new THREE.Vector3();
    for(let i=0;i<positions.count;i++) {
      const x=original.getX(i),y=original.getY(i),z=original.getZ(i);
      const progress=THREE.MathUtils.clamp((y-1.45)/3.31,0,1);
      vertex.set(x,0,z).multiply(scale);
      flat.copy(vertex).applyQuaternion(level);
      vertex.lerp(flat,1-progress).divide(scale);
      positions.setXYZ(i,vertex.x,vertex.y+y+4.12*progress,vertex.z);
      vertex.fromBufferAttribute(positions,i).applyMatrix4(stone.matrixWorld);
      farthest=Math.max(farthest,bounds.center.distanceToSquared(vertex));
      if(y<.025) near(positions.getY(i)*e[5]+positions.getX(i)*e[1]+positions.getZ(i)*e[9],y*e[5],1e-5);
    }
    stone.geometry.computeBoundingSphere();
    assert.ok(farthest<=bounds.radius**2,`Footing or finial at ${Math.sqrt(farthest)} exceeds ${bounds.radius}`);
    stone.geometry.computeBoundingBox();
  }
  const labels=[];
  scene.traverse(n=>{if(n.userData.text) labels.push(n);});
  assert.equal(labels.length,5);
  const m=new THREE.Matrix4(),p=new THREE.Vector3();
  for(const [y,z,angle] of [[314,223,134.06],[420,208,134.06],[150,120,111.13],[150,680,90],[310,680,140],[500,120,150]]) {
    const seat={x:0,y,z};
    for(const turn of [0,60,90,100,130,180,230,260,270,300]) {
      for(const strip of [3,6]) {
        frame(seat,turn,angle,strip);
        seatStone();
      }
      frame(seat,turn,angle);
      const reference=tower.matrixWorld.clone();
      const platform=field.matrixWorld.clone();
      seatStone();
      for(const x of [-115,-90,0,90,115]) {
        const eye=new THREE.Vector3(x,y,z);
        frame(eye,turn,angle,0,seat);
        assert.ok(tower.matrixWorld.equals(reference));
        assert.ok(field.matrixWorld.equals(platform));
        const light=beam.getWorldPosition(p);
        const mount=tower.getWorldPosition(new THREE.Vector3());
        near(light.x,mount.x);
        const setBack=mount.z-light.z;
        assert.ok(setBack>=-1e-6);
        const rise=light.y-mount.y;
        const width=tower.getWorldScale(new THREE.Vector3()).x;
        const tilt=Math.atan2(setBack,rise)*180/Math.PI;
        assert.ok(tilt>=0&&tilt<=32.001);
        if(y===314&&z===223) {
          const lifted=beam.material.uniforms.lift.value;
          if(lifted<26) assert.ok(tilt>28&&tilt<28.3);
          if(lifted>48) assert.ok(tilt>18.5&&tilt<19.01);
          const depth=light.y*Math.sin((angle-90)*Math.PI/180)+light.z*Math.cos((angle-90)*Math.PI/180);
          const vertical=new THREE.Vector3(0,9.91*1.24/1.27*width,0).add(mount);
          const before=vertical.y*Math.sin((angle-90)*Math.PI/180)+vertical.z*Math.cos((angle-90)*Math.PI/180);
          const footing=mount.y*Math.sin((angle-90)*Math.PI/180)+mount.z*Math.cos((angle-90)*Math.PI/180);
          const fraction=(depth-footing)/(before-footing);
          if(lifted<26) assert.ok(fraction>.28&&fraction<.31);
          else if(lifted>48) assert.ok(fraction>.45&&fraction<.55);
          else assert.ok(fraction>.28&&fraction<.55);
          if(!turn) assert.ok(depth>19.5&&depth<20.5);
        }
        assert.ok((rise+setBack*y/z)/width>9.6);
        const upright=tower.worldToLocal(light.clone());
        near(upright.x,0);
        near(upright.z,0);
        near(tower.worldToLocal(light).y,9.91);
        near(tower.material.uniforms.extensionHeight.value,4.12);
        for(const label of labels) {
          for(let j=0;j<4;j++) {
            const [u,v]=display(label.localToWorld(p.fromBufferAttribute(label.geometry.attributes.position,j)));
            assert.ok(u>=0&&u<=1&&v*size.height>size.top&&v*size.height<size.bottom);
          }
        }
        for(let i=0;i<24;i++) {
          field.getMatrixAt(i,m);
          const target=field.localToWorld(p.set(0,1,0).applyMatrix4(m));
          const sight=new THREE.Raycaster(eye,target.clone().sub(eye).normalize());
          const masking=[];
          for(const label of labels) THREE.Mesh.prototype.raycast.call(label,sight,masking);
          assert.equal(masking.length,0,masking[0]?.object.userData.text);
          sight.far=target.distanceTo(eye);
          const hits=[];
          THREE.Mesh.prototype.raycast.call(stone,sight,hits);
          assert.equal(hits.length,0);
          assert.equal(stage.point(...display(target))?.item,field.userData.cells[i]);
        }
      }
    }
  }
});

for(const minutes of starts){
test('Midnight keeps its place on the raised dial without covering the lantern or a full glass at minute '+minutes,t=>{
  const chart=exhibit('heat');
  chart.items=clockHours(chart.items,minutes);
  for(const item of chart.items) item.value=chart.max;
  const {scene,frame,display,stage}=foldedWorld(t,chart);
  const field=scene.getObjectByName('Day clock');
  const lamp=scene.getObjectByName('Fresnel beam');
  let label;
  const midnight=minutes.map(m=>m?'12:'+m+' AM':'12 AM').join('\n');
  scene.traverse(n=>{if(n.userData.text===midnight) label=n;});
  assert.ok(label);
  const m=new THREE.Matrix4();
  const p=new THREE.Vector3();
  for(const [y,z] of [[150,120],[194,120],[264,120],[314,223],[600,120]]) {
    for(const x of [-115,-90,0,90,115]) for(const turn of [0,82,84,90,98,105,180,256,268,272,276,278,284]) {
      const eye=new THREE.Vector3(x,y,z);
      frame(eye,turn,134.06,0,{x:0,y,z});
      const masked=[];
      const check=target=>{
        const sight=new THREE.Raycaster(eye,target.clone().sub(eye).normalize());
        THREE.Mesh.prototype.raycast.call(label,sight,masked);
        assert.equal(masked.length,0,[x,y,z,turn].join('/'));
      };
      check(lamp.getWorldPosition(p));
      if(y===314) {
        const center=field.worldToLocal(label.getWorldPosition(p));
        assert.ok(Math.abs(center.x)<3.3 && center.z<9);
        check(field.localToWorld(p.set(0,3.6,12.8)));
      }
      for(let i=0;i<field.count;i++) {
        field.getMatrixAt(i,m);
        const target=field.localToWorld(p.set(0,1,0).applyMatrix4(m));
        check(target);
        assert.equal(stage.point(...display(target))?.item,field.userData.cells[i]);
      }
    }
  }
});
}

test('Offshore hulls and wakes share world routes and clock while the light and sea keep the same waterline', t => {
  const {rig,root,light} = scene(t,'dial');
  const {sky} = rig;
  const boats = root.getObjectByName('Island cutters');
  const water = root.getObjectByName('Atlantic swell');
  const course=boats.geometry.getAttribute('voyage');
  const lanes=new Map();
  for(let i=0;i<course.count;i++) lanes.set(course.getY(i),[course.getX(i),course.getZ(i)]);
  assert.deepEqual([...lanes],routes.map(([heading,,size],berth)=>[berth,[Math.fround(heading),Math.fround(size)]]));
  const wakes=water.material.uniforms.cutters.value;
  assert.equal(wakes.length,8);
  assert.ok(water.material.depthWrite && !water.material.transparent);
  assert.ok(!root.getObjectByName('Channel wakes'));
  assert.ok(boats.geometry.index.count/3 < 3000);
  const ray=new THREE.Raycaster(new THREE.Vector3(0,100,0),new THREE.Vector3(0,-1,0));
  assert.deepEqual(ray.intersectObjects([boats,water]),[]);
  for(const mesh of [boats,water]) assert.equal(mesh.material.uniforms.seconds,rig.phase.time);
  assert.equal(water.material.uniforms.horizon,sky.uniforms.horizon);
  assert.equal(boats.material.uniforms.farHeight,sky.uniforms.farHeight);
  const {parent}=root,far=new Set(),scale=.87;
  rig.phase.folded=true;
  root.scale.setScalar(scale);
  for (const time of [0,15.19,15.24,...Array.from({length:420},(_,i)=>i),0]) {
    rig.phase.time.value=time;
    root.rotation.y=.017*time;
    root.position.set(3,-13,-9);
    root.updateMatrixWorld(true);
    rig.tick();
    rig.prepareView(new THREE.Vector3(95,330,260));
    root.updateMatrixWorld(true);
    const toWater=water.matrixWorld.clone().invert();
    for (const [berth,[,,size]] of routes.entries()){
      const place=afloat(boats,berth),along=wakes[2*berth],across=wakes[2*berth+1];
      far.add(boats.material.uniforms.fleet.value[berth].w);
      for(const [run,side] of [[-4.9,0],[-11,-3],[-11,4],[5,.2]]){
        const at=place(new THREE.Vector3(run*size,0,side*size)).applyMatrix4(toWater);
        assert.ok(Math.abs(at.x*along.x+at.z*along.y+along.z-run)<.0001,[time,berth,run,side].join());
        assert.ok(Math.abs(at.x*across.x+at.z*across.y+across.z-side)<.0001,[time,berth,run,side].join());
      }
    }
  }
  assert.ok(far.has(0) && far.has(1));
  assert.equal(root.parent,parent);
  for(const lift of [0,3,10.2,0]) {
    root.position.y = lift;
    rig.prepareView(new THREE.Vector3(95,330,260));
    near(light.waterLevel.value,lift);
    assert.equal(light.waterLevel,water.material.uniforms.waterLevel);
    assert.equal(light.waterLevel,sky.uniforms.waterLevel);
  }
});

test('Every boat behind the island sails level with the horizon, from any seat and with the coast turned any way',t=>{
  const {scene,frame,display}=foldedWorld(t,exhibit('heat'));
  const boat=scene.getObjectByName('Island cutters');
  const {fleet}=boat.material.uniforms;
  const wide=110.93,tall=157.72;
  const angle=(a,b)=>Math.atan((b[1]-a[1])*tall/((b[0]-a[0])*wide))*180/Math.PI;
  const seen=new Set();
  let steepest=0;
  for(const [opening,seat] of [[120.7,{x:-5,y:395,z:406}],[125.7,{x:0,y:395,z:406}],[134.06,{x:0,y:314,z:223}]]) {
    for(const [turn,lean] of [[0,0],[0,-60],[0,60],[70,0],[180,25],[265,-25]]) {
      const eye={...seat,x:seat.x+lean};
      for(let time=0;time<=330;time+=11) {
        const stops=routes.map((_,berth)=>{
          frame(eye,turn,opening,0,seat,time);
          if(fleet.value[berth].w<1) return null;
          const place=afloat(boat,berth),size=routes[berth][2];
          const at=x=>display(place(new THREE.Vector3(x*size,0,0)));
          return {bow:at(5.4),stern:at(-4.8),middle:at(0)};
        });
        frame(eye,turn,opening,0,seat,time+2);
        for(const [berth,stop] of stops.entries()) {
          if(!stop || fleet.value[berth].w<1 || stop.middle[0]<0 || stop.middle[0]>1) continue;
          const next=display(afloat(boat,berth)(new THREE.Vector3()));
          seen.add(berth);
          steepest=Math.max(steepest,Math.abs(angle(stop.stern,stop.bow)),Math.abs(angle(stop.middle,next)));
        }
      }
    }
  }
  assert.deepEqual([...seen].sort(),[0,1,2,3]);
  t.diagnostic('steepest hull or course '+steepest.toFixed(2)+' degrees');
  assert.ok(steepest<3,'a boat in the distance leans '+steepest+' degrees');
});

test('The entire pilot cutter waterline stays above the dock when the clock is paused',t=>{
  const {scene,frame,display,size}=foldedWorld(t,exhibit('heat'));
  const boat=scene.getObjectByName('Island cutters');
  const {position,voyage,paint}=boat.geometry.attributes;
  const {balance,seconds}=boat.material.uniforms;
  const point=new THREE.Vector3();
  const seats=[[126.02,314,223],[126.02,247,182],[110,120,240],[140,400,260]];
  for(const [angle,y,z] of seats) for(const x of [-90,0,90]){
    frame({x,y,z},0,angle,0,{x:0,y,z},11.68,false);
    assert.equal(seconds.value,0);
    let count=0;
    for(let i=0;i<position.count;i++) {
      if(voyage.getZ(i)<=1.5 || paint.getX(i)!==8) continue;
      const theta=voyage.getX(i),phase=theta*9;
      const roll=.095+.041*Math.sin(phase)+.54*balance.value.z;
      const pitch=.013*Math.sin(phase*1.77+theta)+balance.value.y;
      point.fromBufferAttribute(position,i).applyEuler(new THREE.Euler(roll,0,pitch,'ZXY'));
      point.multiplyScalar(voyage.getZ(i));
      point.y+=balance.value.x+.064;
      const [u,v]=display(afloat(boat,voyage.getY(i))(point));
      assert.ok(u>.02&&u<.98&&v*size.height<size.bottom,[angle,x,y,z,u,v].join(' '));
      count++;
    }
    assert.ok(count>=60);
  }
});

test('The red cutter leans with Atlantic swell and returns to its mooring on replay', t=>{
  const {rig,root}=scene(t,'dial');
  const boat=root.getObjectByName('Island cutters');
  const {paint,voyage,position}=boat.geometry.attributes;
  const {balance,seconds}=boat.material.uniforms;
  const {fleet}=boat.material.uniforms;
  const faces=new Map();
  for(let i=0;i<position.count;i++) if(voyage.getZ(i)>1.5){
    const type=paint.getX(i);
    faces.set(type,(faces.get(type)??0)+1);
  }
  for(const type of [2,3,5,8,10,11]) assert.ok(faces.get(type)>5,'missing detail '+type);
  function pose(time){
    seconds.value=time;
    rig.tick();
    rig.prepareView(new THREE.Vector3(95,330,260));
    return balance.value.clone();
  }
  const initial=pose(0);
  const extremes=new THREE.Box3();
  for(let i=1;i<=2160;i++){
    const p=pose(i/12);
    near(Math.hypot(fleet.value[2].x,fleet.value[2].y),49.5);
    assert.ok(Math.abs(p.x)<.94 && Math.abs(p.y)<.165 && Math.abs(p.z)<.48);
    extremes.expandByPoint(p);
  }
  const range=extremes.getSize(new THREE.Vector3());
  t.diagnostic('Heave, pitch slope and heel slope ranges '+range.toArray().map(n=>n.toFixed(3)).join(', '));
  assert.ok(range.x>.47 && range.y>.065 && range.z>.18);
  assert.deepEqual(pose(0),initial);
  assert.match(boat.material.vertexShader,/pitch=.*balance\.y/);
  assert.match(boat.material.vertexShader,/heel=.*balance\.z/);
});

test('Folded dial, its shadow on the Atlantic and the crystal bases share the same rigid transform',t=>{
  const chart=exhibit('heat');
  chart.heatView='dial';
  const {scene:coast,frame}=foldedWorld(t,chart);
  const platform=coast.getObjectByName('Tidal lift');
  const dial=coast.getObjectByName('Day clock');
  const sea=coast.getObjectByName('Atlantic swell').material;
  const {clockFrame,lift,dialMode}=sea.uniforms;
  const seat={x:0,y:247,z:182};
  assert.equal(dialMode.value,1);
  assert.equal(platform.material.uniforms.clockFrame,clockFrame);
  assert.equal(platform.material.uniforms.height,lift);
  assert.match(sea.fragmentShader,/dialShadow\(place\)/);
  const tip=new THREE.Vector3(19,.89,19.9);
  for(const yaw of [0,32,80,163,180,270,351]){
    let anchor;
    for(const x of [-90,0,90]){
      frame({...seat,x},yaw,126.02,3,seat);
      assert.ok(lift.value>10);
      const location=tip.clone().applyMatrix4(clockFrame.value);
      assert.ok(location.distanceTo(tip.clone().applyMatrix4(dial.matrix))<.00001);
      if(anchor) assert.ok(anchor.distanceTo(location)<.00001);
      anchor=location;
      near(clockFrame.value.determinant(),1);
    }
  }
});

test('the clock points to the selected hour and carries the accepted amount and coverage across midnight', t => {
  const items = week.map((v,i) => ({...v,text:v.value===null?'Outside logs':i===96?'0':'8.15M'}));
  const { root, rig, labels, pick, select, camera } = scene(t,'dial',items[96],items,200,'cinematic','tokens');
  const hand = root.getObjectByName('Hour hand');
  const label = () => root.getObjectByName('Selected local hour');
  const phrases = new Map([[96,'Fri 12 AM  ·  0 tokens'],[97,'Fri 1 AM  ·  Cached 8.15M tokens'],
    [98,'Fri 2 AM  ·  Outside logs'],[99,'Fri 3 AM  ·  Unavailable'],[100,'Fri 4 AM  ·  Projected 8.15M tokens'],
    [101,'Fri 5 AM  ·  Partial 8.15M tokens'],[103,'Fri 7 AM  ·  Cached 8.15M tokens'],
    [167,'Sun 11 PM  ·  8.15M tokens']]);
  for(const [i,expected] of phrases) {
    const item=items[i];
    select(item);
    rig.hours.advance(500);
    rig.frame(1);
    rig.prepareView(camera.position);
    root.updateMatrixWorld(true);
    assert.equal(label()===labels.get(expected),true,expected);
    assert.equal(label().visible,true);
    assert.equal(root.getObjectsByProperty('name','Selected local hour').length,1);
    const [x,z]=center('dial',item);
    const aim=new THREE.Vector3(x,0,z-12.8).normalize();
    near(aim.dot(new THREE.Vector3(1,0,0).applyQuaternion(hand.quaternion)),1);
    near(hand.material.uniforms.reach.value, Math.hypot(x,z-12.8)-1.18);
    if(i===96) assert.equal(pick(item)?.id,item.id);
  }
  rig.frame(0);
  assert.equal(label().visible,false);
  assert.equal(hand.visible,false);
  near(hand.material.uniforms.reach.value,0);
  rig.frame(1);
  rig.phase.expanded = true;
  rig.prepareView(camera.position);
  assert.equal(label().visible,false);
  assert.equal(hand.visible,false);
});

for (const mode of Object.keys(spans)) {
  test(mode + ' preserves all 168 original targets, statuses and weekly heights across day changes', t => {
    const { rig, root, field, light, camera, labels, read, pick, select } = scene(t, mode);
    const points = rig.points.map(p => p.clone());
    const { geometry, material } = field;
    const days = ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'];
    assert.deepEqual([...labels.keys()], [...(singleDay(mode) ? [] : days), '12 AM', '6 AM', '12 PM', '6 PM']);
    for (const mesh of labels.values()) {
      const direction = camera.position.clone().sub(mesh.getWorldPosition(new THREE.Vector3())).normalize();
      near(mesh.getWorldDirection(new THREE.Vector3()).dot(direction), 1);
    }
    for (const item of week) {
      if (singleDay(mode) && item.row !== 4) continue;
      read(item, week[99]);
      if (mode === 'city' && item.row !== 6) continue;
      if (mode === 'dial' && ![0, 3, 7, 9, 12, 15, 17, 21].includes(item.col)) continue;
      assert.equal(pick(item), item);
    }
    for (const row of [0, 6, 1, 5, 2, 3, 4]) {
      const focus = week[row * 24 + (row === 6 ? 23 : 3)];
      select(focus);
      rig.prepareView(new THREE.Vector3(row % 2 ? -80 : 80, 50, 65));
      assert.equal(field.count, singleDay(mode) ? 24 : 168);
      assert.equal(field.parent === (mode === 'dial' ? rig.orbit : root), true);
      assert.equal(field.geometry, geometry);
      assert.equal(field.material, material);
      assert.deepEqual(rig.points, points);
      assert.deepEqual(light.litStone.value.toArray(), center(mode, focus));
      for (const item of week.slice(row * 24, row * 24 + 24)) read(item, focus);
      const { reading } = field.geometry.attributes;
      let focused = 0;
      for (let i = 0; i < field.count; i++) focused += reading.getY(i);
      assert.equal(focused, 1);
    }
  });

  test(mode + ' replays while paused without stale picks, idle uploads or beam movement', t => {
    const { rig, root, field, light, labels, camera, pick, read } = scene(t, mode, week[167]);
    const beam = root.getObjectByName('Fresnel beam');
    const { instanceMatrix } = field;
    const { reading } = field.geometry.attributes;
    const original = [instanceMatrix.array.slice(), reading.array.slice()];
    const versions = [instanceMatrix.version, reading.version];
    rig.phase.time.value = 4;
    rig.tick();
    rig.frame(1);
    rig.prepareView(camera.position);
    assert.deepEqual([instanceMatrix.version, reading.version], versions);
    assert.equal(field.material.uniforms.seconds.value, 4);
    const moving = beam.rotation.y;
    rig.phase.enabled = false;
    rig.phase.time.value = 0;
    rig.tick();
    assert.notEqual(beam.rotation.y, moving);
    const still = beam.rotation.y;
    rig.frame(0);
    assert.equal(field.count, 0);
    assert.equal(pick(week[167]), null);
    assert.ok([...labels.values()].every(mesh => !mesh.visible));
    rig.frame(.23);
    assert.ok(field.count > 0 && field.count < instanceMatrix.count);
    assert.equal(pick(week[167]), null);
    rig.frame(1);
    rig.tick();
    assert.equal(beam.rotation.y, still);
    assert.equal(light.seconds.value, 0);
    assert.deepEqual([instanceMatrix.array, reading.array], original);
    assert.ok([...labels.values()].every(mesh => mesh.visible));
    read(week[167], week[167]);
    let draws = 0;
    root.traverseVisible(node => { if (node.isMesh || node.isPoints) draws++; });
    assert.ok(draws < 30);
  });
}

test('Sparse weeks omit absent cells, preserve a larger declared maximum and default to day bars', t => {
  for (const [mode, style] of [[undefined, 'cinematic'], ['dial', 'mechanical'], ['map', 'sculpted'], ['city', 'holographic']]) {
    const { rig, field, read, overhead, select } = scene(t, mode, week[96], [week[96], week[97], week[167]], 400, style);
    assert.equal(field.count, singleDay(mode ?? 'day') ? 2 : 3);
    read(week[96], week[96], 400);
    read(week[97], week[96], 400);
    assert.equal(rig.pick(overhead, ...center(mode ?? 'day', week[98])), null);
    select(week[167]);
    read(week[167], week[167], 400);
    if (singleDay(mode ?? 'day')) {
      assert.equal(field.count, 1);
      assert.equal(rig.pick(overhead, ...center(mode ?? 'day', week[97])), null);
    }
  }
});

test('Hour labels distinguish midnight, noon, and intervals crossing AM and PM', () => {
  const chart = { kind: 'heat' };
  for (const [index, title] of [
    [0, 'Mondays, 12–1 AM'], [11, 'Mondays, 11 AM–12 PM'],
    [108, 'Fridays, 12–1 PM'], [167, 'Sundays, 11 PM–12 AM'],
  ]) assert.equal(readingTitle(chart, week[index]), title);
});

test('Sky, glass, water and beacon share one smooth sunrise and sunset independent of the viewer', t => {
  const { rig, root, field, light, hours, select } = scene(t, 'dial', week[2]);
  const sky = rig.sky;
  const materials = [field.material, sky, ...['Atlantic swell', 'Lighthouse', 'Fresnel beam']
    .map(name => root.getObjectByName(name).material)];
  for (const material of materials) {
    assert.equal(material.uniforms.daylight, light.daylight);
    assert.equal(material.uniforms.hour, light.hour);
  }
  const versions = materials.map(material => material.version);
  assert.equal(light.daylight.value, 0);
  assert.ok(light.sun.value.y < 0);
  for (const [col, direction] of [[12, 1], [21, -1]]) {
    select(week[col]);
    const levels = [light.daylight.value];
    let twilight = 0;
    for (let step = 0; step < 90 && hours.changing; step++) {
      const sun = light.sun.value.clone();
      const hour = light.hour.value;
      select(week[col]);
      assert.equal(hours.advance(16), hours.changing);
      const level = light.daylight.value;
      assert.ok(level >= 0 && level <= 1);
      assert.ok((level - levels.at(-1)) * direction >= 0);
      assert.ok(Math.abs(level - levels.at(-1)) < .25);
      assert.ok(light.sun.value.distanceTo(sun) < .12);
      near(light.sun.value.length(), 1);
      assert.ok(light.hour.value > hour);
      levels.push(level);
      twilight = Math.max(twilight, light.twilight.value);
    }
    assert.equal(hours.changing, false);
    assert.ok(levels.some(level => level > .1 && level < .9));
    assert.ok(twilight > .9);
    assert.equal(light.daylight.value, direction === 1 ? 1 : 0);
    near(light.hour.value * 24, col + .5);
    const sun = light.sun.value.clone();
    select(week[24 + col]);
    rig.prepareView(new THREE.Vector3(-54, 64, 91));
    rig.phase.time.value = 60;
    rig.tick();
    assert.equal(hours.changing, false);
    assert.equal(hours.advance(16), false);
    assert.deepEqual(light.sun.value, sun);
    assert.equal(rig.sky, sky);
    assert.deepEqual(materials.map(material => material.version), versions);
  }
});

test('The brass hand and the sun share each instant of a long sweep, including a reversal across midnight', t => {
  const { root, light, hours, select } = scene(t, 'dial', week[22]);
  const hand=root.getObjectByName('Hour hand');
  const pointed=()=>{
    const [x,z]=center('dial',{col:light.hour.value*24-.5});
    const tip=new THREE.Vector3(1,0,0).applyQuaternion(hand.quaternion);
    near(tip.dot(new THREE.Vector3(x,0,z-12.8).normalize()),1);
    near(hand.material.uniforms.reach.value,Math.hypot(x,z-12.8)-1.18);
    return tip;
  };
  let previous=pointed();
  for (const [col,count] of [[9,74],[22,180],[7,180]]) {
    select(week[col]);
    assert.ok(pointed().equals(previous));
    let frames=0;
    while(hours.changing && frames<count) {
      hours.advance(1000/120);
      const tip=pointed();
      assert.ok(previous.angleTo(tip)<.10);
      previous=tip;
      frames++;
    }
    if(col===9) assert.ok(hours.changing && light.hour.value<.18);
    else {
      assert.equal(hours.changing,false);
      near(light.hour.value*24,col+.5);
      if(col===7) assert.ok(frames>=144 && frames<=180);
    }
  }
  select(week[18]);
  hours.advance(500);
  near(light.hour.value*24,18.5);
  pointed();
});

test('The current rig rejects missing IDs, changed data and a different layout without moving', t => {
  const { rig, chart, field, hours, light, select } = scene(t, 'day', week[0]);
  const before = field.instanceMatrix.version;
  assert.equal(rig.retarget(chart, 'missing'), false);
  assert.equal(rig.retarget({ ...chart, items: [...chart.items] }, week[12].id), false);
  assert.equal(rig.retarget({ ...chart, heatView: 'city' }, week[12].id), false);
  assert.equal(field.instanceMatrix.version, before);
  assert.equal(hours.changing, false);
  select(week[12]);
  assert.equal(hours.advance(500), false);
  assert.equal(light.daylight.value, 1);
  near(light.hour.value * 24, 12.5);
});

test('Interrupting sunrise reverses smoothly from the displayed light instead of either endpoint', t => {
  const { hours, light, select } = scene(t, 'dial', week[3]);
  select(week[8]);
  assert.equal(hours.advance(295), true);
  const dawn = light.daylight.value;
  const sun = light.sun.value.clone();
  near(light.hour.value * 24, 6);
  assert.ok(dawn > .25 && dawn < .75);
  select(week[2]);
  assert.equal(hours.advance(0), true);
  assert.equal(light.daylight.value, dawn);
  assert.deepEqual(light.sun.value, sun);
  assert.equal(hours.advance(16), true);
  assert.ok(light.daylight.value < dawn && dawn - light.daylight.value < .01);
  assert.ok(light.sun.value.distanceTo(sun) < .01);
  for (let step = 0; step < 40 && hours.changing; step++) hours.advance(16);
  assert.equal(hours.changing, false);
  near(light.hour.value * 24, 2.5);
  assert.equal(light.daylight.value, 0);
});

test('Reduced motion settles an interrupted hour once, even on a repeated reply', t => {
  const { hours, light, select } = scene(t, 'day', week[0]);
  select(week[9]);
  assert.equal(hours.advance(48), true);
  const hour = light.hour.value;
  assert.ok(hour * 24 > .5 && hour * 24 < 1.5);
  select(week[1]);
  hours.advance(0);
  assert.equal(light.hour.value, hour);
  assert.equal(hours.advance(500), false);
  near(light.hour.value * 24, 1.5);
  select(week[25]);
  assert.equal(hours.changing, false, 'Switching days at 1 AM should keep the sky still');
  select(week[25]);
  assert.equal(hours.changing, false, 'A repeated selection should stay settled');
});

test('Both directions across midnight take one hour and keep the night sky continuous', t => {
  const { hours, light, select } = scene(t, 'city', week[167]);
  for (const [index, direction] of [[0, 1], [167, -1]]) {
    select(week[index]);
    let travel = 0;
    for (let step = 0; step < 32 && hours.changing; step++) {
      const before = light.hour.value;
      const sun = light.sun.value.clone();
      hours.advance(16);
      const delta = ((light.hour.value - before + 1.5) % 1 - .5) * 24;
      assert.ok(delta * direction > 0 && Math.abs(delta) < .1);
      assert.equal(light.daylight.value, 0);
      assert.equal(light.twilight.value, 0);
      assert.ok(sun.distanceTo(light.sun.value) < .03);
      travel += delta;
    }
    assert.equal(hours.changing, false);
    near(travel, direction);
    near(light.hour.value * 24, week[index].col + .5);
  }
});

test('Closing a moving lighthouse releases each unique surface, instance buffer, sky and local texture once', t => {
  const { root, rig, field, select } = scene(t, 'dial');
  const resources = new Set([rig.sky, field]);
  root.traverse(node => {
    if (node.geometry) resources.add(node.geometry);
    if (!node.material) return;
    resources.add(node.material);
    for (const { value } of Object.values(node.material.uniforms ?? {})) {
      if (value?.isTexture) resources.add(value);
    }
  });
  assert.ok([...resources].filter(resource => resource.isTexture).length >= 4);
  const released = new Map();
  for (const resource of resources) {
    resource.addEventListener('dispose', () => released.set(resource, (released.get(resource) ?? 0) + 1));
  }
  select(week[12]);
  rig.hours.advance(16);
  assert.equal(released.size, 0);
  rig.dispose();
  rig.dispose();
  assert.equal(root.children.length, 0);
  for (const resource of resources) assert.equal(released.get(resource), 1, resource.name || resource.type);
});

test('The sun projects the raised lighthouse onto the island, brass, wall and Atlantic as the hour changes',t=>{
  const {rig,root,light,select,hours}=scene(t,'dial',week[2]);
  const tower=root.getObjectByName('Lighthouse');
  for (const name of ['Atlantic swell','Weathered headland','Basalt seawall','Tidal lift']) {
    const {uniforms}=root.getObjectByName(name).material;
    assert.equal(uniforms.castAxis,light.castAxis);
    assert.equal(uniforms.castShape,light.castShape);
    assert.equal(uniforms.castShift,light.castShift);
  }
  const axis=light.castAxis.value, shape=light.castShape.value, shift=light.castShift.value;
  assert.equal(axis.w,0);
  rig.phase.folded=true;
  rig.phase.config={tabletop:true};
  for (const col of [7,12,16,23]) {
    select(week[col]);
    while (hours.changing) {
      hours.advance(16);
      const {x,y,z}=light.sun.value;
      const dx=axis.x*axis.z-shift.x, dz=axis.y*axis.z-shift.y;
      near(dx*z-dz*x,0);
      near(Math.hypot(axis.x,axis.y),1);
      if (y>.12) near(Math.hypot(dx,dz)*y,Math.hypot(x,z));
      assert.ok(axis.w>=0 && axis.w<=1);
    }
    assert.equal(axis.w,col===23 ? 0 : 1);
    for (const progress of [.19,.36,1]) for (const zoom of [0,.5,1]) {
      rig.phase.closeup=zoom;
      rig.frame(progress);
      rig.prepareView(new THREE.Vector3(-50+100*zoom,78,110));
      near(shape.x,tower.position.y);
      near(shape.w,tower.scale.x);
      if (!axis.w) continue;
      const {x,y,z}=light.sun.value;
      for (const [top,height] of [[shape.y,5.3],[shape.z,6.36]]) {
        const lip=new THREE.Vector3(0,(height+light.extensionHeight.value)*tower.scale.y,0)
          .applyQuaternion(tower.quaternion).add(tower.position);
        near(top,lip.y);
        for(const level of [0,1.32,7]) {
          near((top-level)*axis.z*axis.x+(level-shape.x)*shift.x,lip.x-tower.position.x-(top-level)*x/y);
          near((top-level)*axis.z*axis.y+(level-shape.x)*shift.y,lip.z-tower.position.z-(top-level)*z/y);
        }
      }
    }
  }
});

test('The horizontal Fresnel shaft follows the moving lens and the same bearing as the sea and crystals', t => {
  const { rig, root, field, light } = scene(t, 'dial', week[0]);
  const beam = root.getObjectByName('Fresnel beam');
  const building = root.getObjectByName('Lighthouse');
  const sea = root.getObjectByName('Atlantic swell');
  const { position, finish } = building.geometry.attributes;
  const optic = new THREE.Box3();
  for (let i = 0; i < position.count; i++) {
    if (finish.getX(i) === 5 && finish.getY(i) === 1) {
      optic.expandByPoint(new THREE.Vector3().fromBufferAttribute(position, i));
    }
  }
  assert.ok(!optic.isEmpty());
  const lens = optic.getCenter(new THREE.Vector3());
  for (const mesh of [beam, building, sea, field]) {
    assert.equal(mesh.material.uniforms.sweepAngle, light.sweepAngle);
    assert.equal(mesh.layers.isEnabled(2), mesh !== sea);
  }
  assert.equal(field.material.uniforms.lantern, light.lantern);
  assert.equal(beam.material.depthTest, true);
  assert.equal(beam.material.depthWrite, false);
  assert.equal(beam.material.blending, THREE.AdditiveBlending);
  assert.equal(beam.material.premultipliedAlpha, true);
  assert.ok(2 * beam.geometry.index.count / 3 <= 192);
  for (const time of [.12, .44, .47, .52, .75, 1]) {
    rig.frame(time);
    root.updateMatrixWorld(true);
    assert.equal(beam.visible, time > .43);
    near(beam.position.distanceTo(light.lantern.value), 0);
    near(beam.position.distanceTo(lens.clone().applyMatrix4(building.matrix)), 0, .002);
  }
  const extent = new THREE.Box3().setFromBufferAttribute(beam.geometry.attributes.position);
  near(extent.min.x, 0);
  assert.ok(extent.max.x >= 50);
  assert.ok(extent.max.z / extent.max.x < .09);
  assert.ok(extent.max.y * beam.scale.y / extent.max.x < .065);
  const headings = new Set();
  const axis = new THREE.Vector3();
  for (let step = 0; step <= 120; step++) {
    rig.phase.time.value = step / 4;
    rig.tick();
    axis.set(1, 0, 0).applyQuaternion(beam.quaternion);
    near(axis.y, 0);
    near(axis.x, Math.cos(light.sweepAngle.value));
    near(axis.z, Math.sin(light.sweepAngle.value));
    headings.add(Math.floor((Math.atan2(axis.z, axis.x) + Math.PI) * 8 / Math.PI));
  }
  assert.equal(headings.size, 16);
});

test('On both panes the Fresnel lens and shaft agree with the heading reflected on the sea',t=>{
  const {rig,root,light}=scene(t,'dial',week[1]);
  const tower=root.getObjectByName('Lighthouse');
  const beam=root.getObjectByName('Fresnel beam');
  const sea=root.getObjectByName('Atlantic swell');
  const rocks=root.getObjectByName('Weathered headland');
  for(const surface of [sea,rocks]) assert.equal(surface.material.uniforms.lantern,light.lantern);
  assert.equal(tower.material.uniforms.rotor,light.rotor);
  rig.phase.folded=true;
  rig.phase.config={tabletop:true,seat:{x:0,y:314,z:223}};
  for(const closeup of [0,.48,1]) for(let step=0;step<52;step++) {
    rig.phase.closeup=closeup;
    rig.phase.time.value=step*.5;
    rig.tick();
    rig.frame(1);
    rig.prepareView(new THREE.Vector3(-85,314,223));
    const rotor=light.rotor.value;
    const direction=new THREE.Vector3(Math.cos(rotor),0,Math.sin(rotor)).applyQuaternion(tower.quaternion);
    const axis=new THREE.Vector3(1,0,0).applyQuaternion(beam.quaternion);
    near(axis.distanceTo(direction),0);
    const lens=tower.material.uniforms.lensAxis?.value;
    assert.ok(lens?.isVector2, 'The lens needs the direction used by the beam');
    near(lens.length(),1);
    const face=new THREE.Vector3(lens.x,0,lens.y).applyQuaternion(tower.quaternion);
    near(face.distanceTo(axis),0);
    const heading=new THREE.Vector2(axis.x,axis.z).normalize();
    near(heading.x,Math.cos(light.sweepAngle.value));
    near(heading.y,Math.sin(light.sweepAngle.value));
    near(light.towerSun.value.clone().applyQuaternion(tower.quaternion).distanceTo(light.sun.value),0);
    near(light.lantern.value.distanceTo(beam.position),0);
    if(closeup===1) near(axis.y,0);
  }
});

test('Dial captions clear all 24 full-height crystals in the portrait projection', t => {
  const items = week.slice(0, 24).map(item => ({ ...item, value: 100 }));
  const { field, labels, camera } = scene(t, 'dial', items[0], items);
  function screenBounds(mesh, instance) {
    const box = new THREE.Box2();
    const transform = new THREE.Matrix4();
    if (mesh.isInstancedMesh) mesh.getMatrixAt(instance, transform);
    transform.premultiply(mesh.matrixWorld);
    const { position } = mesh.geometry.attributes;
    const point = new THREE.Vector3();
    for (let i = 0; i < position.count; i++) {
      point.fromBufferAttribute(position, i).applyMatrix4(transform).project(camera);
      box.expandByPoint(new THREE.Vector2(point.x, point.y));
    }
    return box;
  }
  assert.equal(field.count, 24);
  const rods = Array.from({ length: field.count }, (_, i) => screenBounds(field, i));
  for (const [word, label] of labels) {
    const box = screenBounds(label);
    assert.ok(box.min.x > -1 && box.max.x < 1, word);
    assert.ok(rods.every(rod => !box.intersectsBox(rod)), word);
  }
});

test('The four printed dial hours change the light on the selected day in both turning directions',t=>{
  for (const minutes of [[0],[30],[45],[0,30]]) {
    const chart=exhibit('heat');
    chart.items=clockHours(chart.items,minutes);
    const {scene,frame,display,stage}=foldedWorld(t,chart,44);
    const selected=chart.items[44];
    const field=scene.getObjectByName('Day clock');
    const labels=[];
    scene.traverse(n=>{
      if(n.userData.text && /^(6|12)(:\d\d)? [AP]M(\n|$)/.test(n.userData.text)) labels.push(n);
    });
    assert.equal(labels.length,4);
    for (const angle of [108.7,126.02,134.06]) for (const yaw of [-28,0,28]) {
      const eye=new THREE.Vector3(15,247,182);
      frame(eye,yaw,angle,0);
      for (const label of labels) {
        const word=label.userData.text;
        const col=(word.startsWith('6')?6:0)+(word.includes('PM')?12:0);
        const target=label.getWorldPosition(new THREE.Vector3());
        const hit=stage.point(...display(target));
        const item=chart.items.find(item=>item.row===selected.row && item.col===col);
        assert.equal(hit?.item?.id,item.id,[angle,yaw,word,hit?.item?.id,item.id].join('/'));
        stage.set(chart,item.id,'cinematic',true,'selection');
        frame(eye,yaw,angle,0);
        assert.ok(field.userData.cells.every(hour=>hour.row===selected.row));
      }
    }
  }
});
