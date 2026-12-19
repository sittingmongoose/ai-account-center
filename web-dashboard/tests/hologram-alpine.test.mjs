import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { alpine } from '../hologram/worlds/alpine.js';

function scene(items, options = {}) {
  const root = new THREE.Group(), frames = [], views = [], picks = new Map();
  const phase = { time: { value: 0 }, enabled: true };
  const labels = [];
  alpine({
    root, phase, style: 'cinematic', color: () => '#39b8ee',
    exhibit: { max: 100, unit: '%', items }, ...options,
    pick: (mesh,item) => picks.set(mesh,item),
    animate: fn => frames.push(fn), prepareView: fn => views.push(fn),
    label(text,w,h) {
      labels.push(text);
      return new THREE.Mesh(new THREE.PlaneGeometry(w,h));
    },
  });
  function frame(t) {
    for (const draw of frames) draw(t);
    for (const orient of views) orient(new THREE.Vector3(0,20,100));
    root.updateMatrixWorld(true);
  }
  frame(1);
  const meshes = [...picks.keys()];
  const terrain = meshes.filter(m => m.name === 'Alpine ridge');
  const traces = meshes.filter(m => m.name === 'Summit trace');
  function hit(origin,dir = [0,-1,0],objects = terrain) {
    const ray = new THREE.Raycaster(new THREE.Vector3(...origin),new THREE.Vector3(...dir));
    const result = ray.intersectObjects(objects,true).find(hit => hit.object.visible);
    if (!result) return null;
    const target = picks.get(result.object);
    return { item: typeof target === 'function' ? target(result) : target, ...result };
  }
  return { frame, root, meshes, traces, terrain, hit, phase, labels };
}

const bucket = (at,end,value,series = 'a') => ({ at,end,value,series,id:series+at });
const crest = (i=0,n=1) => -16 + (i+.33)*22/n;
const near = (a,b) => assert.ok(Math.abs(a-b)<.00002, a+' != '+b);

test('unequal intervals share one elapsed axis and separate zero, tiny, unavailable and absent data', () => {
  const items = [bucket(8,10,100),bucket(1,4,10,'b'),bucket(0,2,0),bucket(2,5,.01),bucket(5,7,null)];
  const { hit } = scene(items);
  const sample = (t,i=0) => hit([7*t-35,40,crest(i,2)]);
  near(sample(1).point.y,.6);
  near(sample(2.1).point.y,.60314);
  assert.equal(sample(4.99).item,items[3]);
  assert.equal(sample(6).item,items[4]);
  assert.ok(sample(7.5) === null);
  near(sample(8.5).point.y,32);
  assert.equal(sample(2,1).item,items[1]);
  assert.ok(sample(5,1) === null);
});

test('adjacent steps expose only the surplus wall to a horizontal ray', () => {
  const items = [bucket(0,1,45),bucket(1,2,100),bucket(2,3,20),bucket(4,5,70)];
  const { hit } = scene(items);
  assert.equal(hit([-25,17,crest()],[1,0,0]).item,items[1]);
  assert.equal(hit([-25,3,crest()],[1,0,0]).item,items[3]);
  assert.equal(hit([15,4,crest()],[-1,0,0]).item,items[2]);
});

test('point picks follow time midpoints, reset boundaries and the full projected segment', () => {
  const items = [[0,0],[4,80],[5,null],[7,10],[10,20]].map(([at,value]) => ({ at,value,id:String(at) }));
  items[4].state = 'projected';
  const { hit,traces } = scene(items);
  const at = x => hit([x,40,crest()]);
  assert.equal(at(-22).item,items[0]);
  assert.equal(at(-20).item,items[1]);
  near(at(-14).point.y,.6+31.4*.6);
  assert.ok(at(-3) === null);
  assert.equal(at(0).item,items[2]);
  assert.ok(at(7) === null);
  assert.equal(at(17).item,items[3]);
  assert.equal(at(31).item,items[4]);
  const { position,mark } = traces[0].geometry.attributes;
  for (let i=0;i<mark.count;i+=4) {
    if (mark.getX(i)) continue;
    const x = (position.getX(i)+position.getX(i+1))/2;
    assert.ok(x <= -7 || x >= 13.999);
    assert.equal(mark.getY(i), x > 0 ? 1 : 0);
  }
});

test('single readings retain a pick and the selected caption uses the supplied value', () => {
  for (const value of [null,0,15,120]) {
    const item = { at:4,value,id:'x',text:value === null ? 'No data' : value+'%' };
    const { hit,labels } = scene([item],{ selected:'x' });
    const sample = hit([0,40,crest()]);
    assert.equal(sample.item,item);
    near(sample.point.y,value === null ? .12 : .6+31.4*value/Math.max(100,value));
    assert.deepEqual(labels,[item.text]);
  }
});

test('replay rewinds both picks and the overage boundary while snow leaves the crest fixed', () => {
  const items = [bucket(0,1,150),bucket(1,2,100)];
  const { frame,hit,terrain,traces,phase } = scene(items);
  const peak = () => hit([-30,40,crest()]).point.y;
  const limit = terrain[0].material.uniforms.limit.value;
  assert.equal(traces[0].material.uniforms.limit.value,limit);
  near(hit([20,40,crest()]).point.y,limit);
  frame(.2);
  const early = peak();
  assert.ok(early < limit);
  assert.ok(hit([30,40,crest()]) === null);
  frame(1);
  assert.ok(peak() > limit);
  phase.time.value = 32;
  assert.equal(terrain[0].material.uniforms.seconds,phase.time);
  near(peak(),32);
  frame(.2);
  assert.equal(peak(),early);
  frame(0);
  assert.ok(hit([-30,40,crest()]) === null);
  const other = scene(items,{ exhibit:{ items,unit:'tokens',max:150 } });
  assert.ok(other.traces[0].material.uniforms.limit.value > 32);
});

test('illuminated traces remain pickable across a taller foreground range', () => {
  const items = [bucket(0,1,20),bucket(0,1,100,'b')];
  const { root,hit } = scene(items);
  const pick = hit([0,6.88,40],[0,0,-1],[root]);
  assert.equal(pick.item,items[0]);
  assert.equal(pick.object.name,'Summit trace');
});

test('all finishes keep dense five-lane geometry bounded and finite', () => {
  const items = Array.from({ length:4096 },(_,i) => ({
    at:i,series:String(i%5),id:String(i),value:i%151,state:i<3500?'measured':'projected',
  }));
  for (const style of ['cinematic','sculpted','mechanical','holographic']) {
    const { meshes,terrain } = scene(items,{ style,selected:'42' });
    assert.equal(terrain.length,5);
    assert.ok(meshes.length<25);
    let triangles = 0;
    for (const mesh of meshes) {
      triangles += mesh.geometry.index.count/3;
      assert.ok(mesh.geometry.attributes.position.array.every(Number.isFinite));
    }
    assert.ok(triangles<140000,String(triangles));
  }
});

test('both ends of every lit span follow the measured crest through replay and rewind', () => {
  const items = [bucket(0,2,65),bucket(2,5,95),bucket(6,8,17)];
  const { terrain,traces,frame } = scene(items);
  const body = terrain[0].geometry.attributes;
  const trace = traces[0].geometry.attributes;
  for (const t of [1,.41,.8,.23,0,1]) {
    frame(t);
    const heights = new Map();
    for (let i=0; i<body.position.count; i++) {
      if (body.geology.getX(i) !== 0) continue;
      const x = body.position.getX(i);
      if (!heights.has(x)) heights.set(x,[]);
      heights.get(x).push(body.position.getY(i));
    }
    for (let k=0; k<trace.position.count; k+=4) {
      if (trace.mark.getX(k) || (!trace.mark.getZ(k) && !trace.mark.getZ(k+2))) continue;
      for (const i of [k,k+2]) {
        const x = (trace.position.getX(i)+trace.position.getX(i+1))/2;
        const y = (trace.position.getY(i)+trace.position.getY(i+1))/2;
        near(y,trace.mark.getZ(i));
        const key = [...heights.keys()].find(v => Math.abs(v-x)<.00001);
        assert.ok(heights.get(key)?.some(h => Math.abs(y-h)<.00002));
      }
    }
  }
});

test('a sub-dash forecast keeps its own color channel and midpoint pick', () => {
  const items = [{ at:0,value:0,id:'start' },{ at:699,value:20,id:'now' },
    { at:700,value:24,id:'later',state:'projected' }];
  const { hit,traces } = scene(items);
  assert.equal(hit([34.89,40,crest()]).item,items[1]);
  assert.equal(hit([34.98,40,crest()]).item,items[2]);
  const { mark } = traces[0].geometry.attributes;
  let forecast = 0;
  for (let i=0;i<mark.count;i+=4) if (!mark.getX(i) && mark.getY(i) === 1) forecast++;
  assert.equal(forecast,2);
});

test('the bright core of a selected sample wins over a steep crossing segment', () => {
  const items = [0,1000,1001,2000].map((at,i) => bucket(at,undefined,5+i));
  const {root,hit} = scene(items,{selected:items[1].id});
  const y = .6+31.4*.06;
  for (const offset of [.21,.26,.3,.573*1.44]) {
    const picked = hit([.035,y+offset,40],[0,0,-1],[root]);
    assert.equal(picked.item,items[1]);
  }
});

test('Metal and CPU ridges resolve the same moving rock and trace without streaming the terrain each frame', () => {
  const items = [bucket(0,1,116),bucket(1,2,100),bucket(2,3,null),bucket(3,4,38),bucket(4,5,0)];
  const browser = scene(items,{ selected:'a1' });
  const metal = scene(items,{ selected:'a1',vertexMotion:true });
  const attributes = metal.meshes.flatMap(mesh=>Object.values(mesh.geometry.attributes));
  const versions = attributes.map(attribute=>attribute.version);
  const sphere = metal.traces[0].geometry.boundingSphere;
  let rocks = 0, lights = 0, gaps = 0;
  for (const progress of [.02,.2,.48,.77,1,.27,1]) {
    browser.frame(progress);
    metal.frame(progress);
    const trace = metal.traces[0];
    near(trace.material.uniforms.growth.value,progress);
    assert.equal(trace.material.uniforms.growth,metal.terrain[0].material.uniforms.growth);
    for (let x=-34; x<35; x+=2) {
      for (const layer of ['terrain','traces']) {
        const top = [x,44,crest()];
        const left = browser.hit(top,[0,-1,0],browser[layer]);
        const right = metal.hit(top,[0,-1,0],metal[layer]);
        assert.equal(left?.item.id,right?.item.id,JSON.stringify({layer,x,progress}));
        if (left) {
          if (layer==='terrain') rocks++;
          else lights++;
          near(left.point.y,right.point.y);
        } else gaps++;
      }
    }
    assert.equal(trace.geometry.boundingSphere,sphere);
    for (let i=0;i<trace.geometry.attributes.position.count;i++) {
      const point = trace.getVertexPosition(i,new THREE.Vector3());
      assert.ok(sphere.containsPoint(point));
      const web = browser.traces[0].getVertexPosition(i,new THREE.Vector3());
      assert.ok(point.distanceTo(web)<.00002);
    }
    assert.deepEqual(attributes.map(attribute=>attribute.version),versions);
  }
  assert.ok(rocks>50 && lights>50 && gaps>15);
});

test('Alpine labels at both ends fit the folded panes while the seated ridge stays planted',t=>{
  for(const choice of [0,-1]) {
    const chart=exhibit('ribbon');
    const reading=chart.items.at(choice);
    reading.value=100;
    reading.text='114,195,423 tokens';
    const {frame,scene,stage,display,size}=foldedWorld(t,chart,chart.items.indexOf(reading));
    const ridge=scene.getObjectByName('Alpine ridge');
    const leader=scene.getObjectByName('Summit leader');
    assert.equal(leader.geometry.attributes.position.count,2);
    let label;
    scene.traverse(node=>{if(node.userData.text?.includes(reading.text)) label=node;});
    const plate=label.getObjectByName('Summit enamel');
    const {width,height}=plate.geometry.parameters;
    assert.ok(height>6 && width>26);
    near(plate.material.uniforms.aspect.value,width/height);
    assert.ok(leader.renderOrder<plate.renderOrder && plate.renderOrder<label.renderOrder);
    for(const [opening,y,z] of [[90,210,120],[134.06,314,223],[150,150,680]]) {
      const seat={x:0,y:y+60,z:z+30};
      for(let yaw=0;yaw<360;yaw+=30) {
        let anchor;
        for(const x of [-115,0,115]) {
          frame({x,y,z},yaw,opening,0,seat);
          anchor??=ridge.matrixWorld.clone();
          near(plate.material.uniforms.opacity.value,.84*label.material.opacity);
          assert.equal(plate.material.depthTest,false);
          assert.ok(anchor.equals(ridge.matrixWorld));
          for(let i=0;i<4;i++){
            const corner=new THREE.Vector3().fromBufferAttribute(label.geometry.attributes.position,i);
            const [u,v]=display(label.localToWorld(corner));
            assert.ok(u>.025 && u<.975 && v*size.height>size.top && v*size.height<size.bottom);
          }
          const q=display(label.getWorldPosition(new THREE.Vector3()));
          assert.equal(stage.point(...q)?.item.id,reading.id);
        }
      }
    }
  }
});

test('A raised Alpine readout clears the maximum hidden strip and the header on short panels',t=>{
  const chart=exhibit('ribbon');
  const reading=chart.items[0];
  reading.value=100;
  reading.text='114,195,423 tokens';
  for(const hinge of [.4,.6]) {
    const {frame,scene,stage,display,size}=foldedWorld(t,chart,0,'cinematic',{widthMm:80,heightMm:95,hinge,auto:false});
    let label;
    scene.traverse(node=>{if(node.userData.text?.includes(reading.text)) label=node;});
    for(const opening of [90,134.06,150]) for(const eye of [{x:-115,y:680,z:120},{x:0,y:314,z:223},{x:115,y:150,z:680}]) {
      for(let yaw=0;yaw<360;yaw+=30) {
        frame(eye,yaw,opening,6);
        for(let i=0;i<4;i++){
          const corner=new THREE.Vector3().fromBufferAttribute(label.geometry.attributes.position,i);
          const [u,v]=display(label.localToWorld(corner));
          assert.ok(u>.025 && u<.975 && v*size.height>size.top && v<hinge-3/95);
        }
        const q=display(label.getWorldPosition(new THREE.Vector3()));
        assert.equal(stage.point(...q)?.item.id,reading.id);
      }
    }
  }
});

test('Folded ice inclines along the sun ray with fixed toes, heights, picks and cast shadows',()=>{
  for(const vertexMotion of [true,false]) {
    const {frame,terrain,traces,phase,hit}=scene([bucket(0,1,100),bucket(1,2,75)],{vertexMotion});
    phase.config = {tabletop:true};
    const ridge=terrain[0], trace=traces[0];
    const point=new THREE.Vector3(), crestPoint=new THREE.Vector3();
    for(const folded of [false,true,false]) {
      phase.folded=folded;
      for(const progress of [.47,.72,1]) {
        frame(progress);
        assert.ok(trace.matrixWorld.equals(ridge.matrixWorld));
        point.set(17.5,0,crest());
        assert.ok(point.clone().applyMatrix4(ridge.matrixWorld).equals(point));
        crestPoint.set(-17.5,32,crest());
        const raised=crestPoint.clone().applyMatrix4(ridge.matrixWorld);
        near(raised.z+.424*raised.x,crestPoint.z+.424*crestPoint.x);
        near(raised.x+raised.y/.45,crestPoint.x+crestPoint.y/.45);
        const axis=ridge.material.uniforms.iceSlant.value;
        const tilt=new THREE.Vector3(axis.x,axis.y,axis.z);
        const light=new THREE.Vector3(-1,.45,.424);
        const m=new THREE.Matrix3().setFromMatrix4(ridge.matrixWorld);
        const normalMatrix=m.clone().invert().transpose();
        const incident=new THREE.Vector3(.28,-.7,.13);
        near(incident.clone().addScaledVector(tilt,incident.y).distanceTo(incident.clone().applyMatrix3(m)),0);
        const ray=light.clone().addScaledVector(tilt,-axis.w*light.y);
        near(ray.applyMatrix3(m).distanceTo(light),0);
        const facet=new THREE.Vector3(.5,.71,.29);
        const world=facet.clone().applyMatrix3(normalMatrix);
        facet.y-=facet.dot(tilt)*axis.w;
        near(facet.distanceTo(world),0);
        const viewer=ridge.material.uniforms.viewer.value.clone().applyMatrix4(ridge.matrixWorld);
        near(viewer.distanceTo(new THREE.Vector3(0,20,100)),0);
        if(folded) assert.ok(raised.x<crestPoint.x-6 && raised.z>crestPoint.z+2.5);
        else assert.ok(raised.equals(crestPoint));
        if(progress===1) {
          const origin=new THREE.Vector3(0,20,100);
          const ray=raised.clone().sub(origin).normalize();
          assert.equal(hit(origin.toArray(),ray.toArray(),traces)?.item.id,'a0');
        }
      }
    }
  }
});

test('A short folded viewport clears the highest ice crest at an oblique rear turn',t=>{
  const chart=exhibit('ribbon');
  for(const item of chart.items) item.value=100;
  const {frame,display,scene,size}=foldedWorld(t,chart,0,'cinematic',{widthMm:80,heightMm:95,hinge:.4});
  const ridge=scene.getObjectByName('Alpine ridge');
  const seat={x:0,y:210,z:680};
  for(let yaw=0;yaw<360;yaw+=15) for(const x of [-115,115]) {
    frame({...seat,x,y:150},yaw,150,0,seat);
    for(const u of [-35,35]) for(const v of [-15.9,5.8]) for(const h of [0,32]) {
      const [a,b]=display(new THREE.Vector3(u,h,v).applyMatrix4(ridge.matrixWorld));
      assert.ok(a>0 && a<1 && b*size.height>size.top && b*size.height<size.bottom);
    }
  }
});

test('A seated ice sheet raises the readings together with the cast shadow and stays fixed through a lean', t => {
  const seat = { x: 15.64, y: 247.1, z: 180.62 };
  const items = Array.from({length:48}, (_, i) => ({
    at:i, end:i+1, id:'h'+i, series:'snow', title:'Alpine '+i,
    value:i===13 ? 100 : 10+(i*17%70), state:'measured',
  }));
  const { frame, scene, display, stage } = foldedWorld(t, { id:'weekly', kind:'ribbon', items, max:100, unit:'%' }, 13);
  const ridge = scene.getObjectByName('Alpine ridge');
  const snow = scene.getObjectByName('Snowfields');
  const label = scene.getObjectByName('Summit enamel');
  const p = new THREE.Vector3();
  const transform = new THREE.Matrix4();
  let previous;
  for (const x of [seat.x,-65,83]) {
    frame({ ...seat, x }, 0, 126.02, 0, seat, 6.2);
    const matrix = ridge.matrixWorld;
    if (previous) assert.ok(previous.equals(matrix));
    previous = matrix.clone();
    const points = ridge.geometry.attributes.position;
    let peak = 0;
    for (let i=0; i<points.count; i++) {
      p.fromBufferAttribute(points,i).applyMatrix4(matrix);
      peak = Math.max(peak,p.y);
    }
    assert.ok(peak > 28 && peak < 29, 'Ridge height above the lower pane in mm was '+peak);
    const field = snow.material.uniforms.iceScale.value;
    transform.copy(snow.matrixWorld).invert().multiply(matrix);
    near(transform.elements[0]*field.x,1);
    near(transform.elements[14],field.y);
    near(field.x*1.17,1);
    assert.equal(stage.point(...display(label.getWorldPosition(p)))?.item.id,'h13');
  }
});

test('a week at the daily peak fits both edges on a low lean through the turn', t => {
  const seat = new THREE.Vector3(15.64,247.1,180.62);
  const items = Array.from({length:144},(_,i) => ({
    at:i,end:i+1,id:'h'+i,series:'snow',title:'Alpine '+i,value:100,state:'measured',
  }));
  const { frame, scene, display } = foldedWorld(t,{id:'weekly',kind:'ribbon',items,max:100,unit:'%'},72);
  const ridge = scene.getObjectByName('Alpine ridge'), p = new THREE.Vector3();
  const pos = ridge.geometry.attributes.position;
  for (const angle of [0,30,90,150,210,260,330]) {
    frame(seat, angle, 126.02, 0, seat);
    const fixed = ridge.matrixWorld.clone();
    for (const x of [-115,115]) for (const z of [120,310,680]) {
      frame({x,y:150,z}, angle, 126.02, 0, seat);
      assert.ok(ridge.matrixWorld.equals(fixed));
      for (let i=0; i<pos.count; i++) {
        if (pos.getY(i) < 31) continue;
        p.fromBufferAttribute(pos,i).applyMatrix4(fixed);
        const [u] = display(p);
        assert.ok(u>=0 && u<=1, [x,z,angle,i,u].join(' '));
      }
    }
  }
});
