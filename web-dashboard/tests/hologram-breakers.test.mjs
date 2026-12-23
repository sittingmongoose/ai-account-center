import assert from 'node:assert/strict';
import test from 'node:test';
import { DoubleSide, Group, Vector3 } from 'three';
import { breakers } from '../hologram/worlds/breakers.js';

function surf() {
  const root = new Group(), phase = {time:{value:0}};
  const light = {
    daylight:{value:0}, twilight:{value:0}, sweepAngle:{value:.18},
    sun:{value:new Vector3(1,.42,-.2).normalize()},
  };
  const callbacks = {};
  const kit = {root,phase};
  for (const key of ['detail','tick','prepareView','release','animate']) kit[key] = fn=>callbacks[key]=fn;
  breakers(kit,light);
  const [wave,sheets,mist,drops] = root.children;
  function at(seconds) {
    phase.time.value = seconds;
    callbacks.tick(seconds);
  }
  return {root,phase,light,wave,sheets,mist,drops,uniforms:wave.material.uniforms,at,...callbacks};
}

test('Surf uses at most five transparent draws and 17,000 triangles including the mist volumes and the flung drops',()=>{
  const {root,wave,mist,drops,detail,release,uniforms} = surf();
  let draws = 0, triangles = 0;
  for (const node of root.children) {
    const {material,geometry} = node;
    const hits = [];
    node.raycast(null,hits);
    assert.equal(hits.length,0);
    assert.equal(node.userData.unlit,true);
    assert.equal(material.transparent,true);
    assert.equal(material.depthWrite,false);
    assert.equal(material.depthTest,true);
    draws += material.side===DoubleSide && !material.forceSinglePass ? 2 : 1;
    for (const {array} of Object.values(geometry.attributes)) assert.ok(array.every(Number.isFinite));
    if (node.isMesh) {
      const vertices = geometry.attributes.position.count;
      if (geometry.index) assert.ok(geometry.index.array.every(i=>i<vertices));
      triangles += (geometry.index?.count ?? vertices)/3*(geometry.instanceCount ?? 1);
    }
  }
  assert.ok(draws<=5);
  assert.ok(triangles>0 && triangles<=17000, String(triangles));
  assert.ok(wave.isMesh && mist.geometry.isInstancedBufferGeometry && drops.isPoints);
  assert.ok(mist.geometry.instanceCount>1);
  assert.equal(mist.geometry.instanceCount,mist.geometry.attributes.origin.count);
  detail(.72,740);
  const reduced = drops.geometry.drawRange.count;
  detail(1,1800);
  assert.ok(reduced>0 && reduced<drops.geometry.drawRange.count);
  assert.ok(reduced<=2400 && drops.geometry.drawRange.count<=3800);
  assert.equal(drops.geometry.drawRange.count,drops.geometry.attributes.position.count);
  drops.onBeforeRender({getCurrentViewport:out=>out.set(0,500,840,500)});
  assert.equal(uniforms.pixels.value,500);
  let disposed = 0;
  uniforms.brine.value.addEventListener('dispose',()=>disposed++);
  release();
  assert.equal(disposed,1);
});

test('The pre-impact spray launches from the animated lip of each swell before the reef fan takes over',()=>{
  const {at,wave,drops,uniforms}=surf();
  const {fold,position}=wave.geometry.attributes;
  const {launch}=drops.geometry.attributes;
  const shader=drops.material.vertexShader;
  const [_,point,count,...lip]=shader.match(/waveAt\(s,([0-9]+)\.\/([0-9]+)\.,launch\.y,vec4\(([^,]+),([^,]+),([^,]+),([^)]+)\)/).map(Number);
  assert.equal(drops.material.uniforms.swells,uniforms.swells);
  for(const group of [0,1]) {
    const points=[];
    for(let i=0;i<position.count;i++) {
      if(position.getY(i)!==group || Math.abs(position.getX(i)-point/count)>1e-6) continue;
      for(let j=0;j<4;j++) assert.ok(Math.abs(fold.getComponent(i,j)-lip[j])<1e-6);
      points.push(position.getZ(i));
    }
    assert.ok(Math.min(...points)<=-.69 && Math.max(...points)>=.69);
    const crest=group?1.65:4.6;
    for(const clock of [crest,crest+5.6,crest+5.6*259]) {
      at(clock-.47);
      const swell=uniforms.swells.value.getComponent(group);
      assert.ok(Math.abs(swell+.47)<1e-9);
      let alive=0;
      for(let i=0;i<2400;i++) {
        if(launch.getY(i)!==group) continue;
        const t=swell+.19+.91*launch.getW(i);
        if(t>.052 && t<.36) alive++;
      }
      assert.ok(alive>100);
      at(clock+.01);
      assert.ok(Math.abs(uniforms.impacts.value.getComponent(group)-.01)<1e-9);
    }
  }
});

test('The reduced draw keeps a broad high fan, lower seaward breaks and a falling curtain',()=>{
  const {drops,uniforms,at,detail} = surf();
  const {position,launch,velocity} = drops.geometry.attributes;
  detail(.72,740);
  function airborne(seconds) {
    at(seconds);
    const points = [];
    for (let i=0;i<drops.geometry.drawRange.count;i++) {
      const t = uniforms.impacts.value.getComponent(launch.getY(i))-launch.getX(i);
      if (t<=0) continue;
      const v = new Vector3().fromBufferAttribute(velocity,i);
      const p = new Vector3().fromBufferAttribute(position,i)
        .addScaledVector(v,t).addScaledVector(new Vector3(-.47,-4.905,-.09),t*t);
      if (p.y>.39) points.push({p,falling:v.y<9.81*t});
    }
    return points;
  }
  const crest = airborne(0);
  assert.ok(crest.filter(({p})=>p.y>4.5 && p.x<10).length>50);
  assert.ok(crest.filter(({p})=>p.y>4.5 && p.x>14).length>50);
  assert.ok(crest.filter(({p})=>p.y>1 && p.x>19).length>50);
  assert.ok(crest.filter(({p})=>p.y<3 && p.x<11 && p.z>-3).length>40);
  assert.ok(crest.every(({p})=>p.z<0));
  assert.ok(airborne(1.07).filter(({falling})=>falling).length>900);
  assert.ok(airborne(2.6).filter(({p})=>p.y>4.5).length>40);
  assert.deepEqual(airborne(0),crest);
});

test('The wash slopes off the ledges and drifting mist persists between the two impacts',()=>{
  const {wave,mist,at,uniforms} = surf();
  const {position,fold,tangentPair} = wave.geometry.attributes;
  const ledges = [], ends = [], crests = [];
  for (let i=0;i<position.count;i++) {
    if (position.getY(i)!==2) continue;
    if (tangentPair.getZ(i)>0) {
      if (tangentPair.getZ(i)>.55) crests.push(i);
      continue;
    }
    if (position.getX(i)===0) ledges.push(i);
    if (position.getX(i)===1) ends.push(i);
  }
  assert.ok(ledges.length>=30 && ledges.length===ends.length);
  assert.ok(ledges.some(i=>fold.getX(i)<7 && fold.getY(i)>-2));
  assert.ok(ledges.some(i=>fold.getX(i)>11 && fold.getY(i)<-6));
  assert.ok(crests.some(i=>fold.getX(i)>18 && fold.getY(i)<-4));
  for (const [j,i] of ledges.entries()) {
    const end = ends[j];
    assert.ok(fold.getZ(i)-fold.getZ(end)>.7);
    const distance = (fold.getX(end)-fold.getX(i))*tangentPair.getX(i)
      +(fold.getY(end)-fold.getY(i))*tangentPair.getY(i);
    assert.ok(distance>2.5);
  }
  const {launch,velocity} = mist.geometry.attributes;
  for (let tick=0;tick<112;tick++) {
    at(tick/20);
    let drifting = 0;
    for (let i=0;i<launch.count;i++) {
      const t = uniforms.impacts.value.getComponent(launch.getY(i))-launch.getX(i);
      if (launch.getZ(i)<0 && t>.44 && t<3.21 && velocity.getY(i)>1) drifting++;
    }
    assert.ok(drifting>0,'No low mist at '+tick/20);
  }
});

test('Each panel resolves the view ray in the translated and stretched reef frame',()=>{
  const {root,uniforms,prepareView,drops} = surf();
  root.position.set(-.3,0,1.35);
  root.scale.set(1.34,1.91,1.27);
  assert.equal(uniforms.reefScale.value,root.scale);
  assert.equal(uniforms.reefOrigin.value,root.position);
  for (const [x,height] of [[-38,735],[38,802]]) {
    const eye = new Vector3(x,49,136);
    prepareView(eye);
    drops.onBeforeRender({getCurrentViewport:out=>out.set(0,0,1280,height)});
    assert.ok(root.localToWorld(uniforms.viewer.value.clone()).distanceTo(eye)<1e-6);
    assert.deepEqual(eye,new Vector3(x,49,136));
    assert.equal(uniforms.pixels.value,height);
  }
  assert.ok(root.children.every(mesh=>mesh.renderOrder<8));
});

test('The falling lip folds back into the wave and the primary and trailing crests break in sequence',()=>{
  const {wave,at,uniforms} = surf();
  const {position,fold} = wave.geometry.attributes;
  const section = [];
  for (let i=0;i<position.count;i++) {
    if (position.getY(i)===0 && position.getZ(i)===0) section.push(i);
  }
  assert.ok(section.length>=15);
  assert.equal(fold.getW(section[0]),0);
  assert.equal(fold.getW(section.at(-1)),0);
  assert.ok(section.every((i,k)=>!k || fold.getX(i)>fold.getX(section[k-1])));
  assert.ok(section.some((i,k)=>k && fold.getZ(i)<fold.getZ(section[k-1]) && fold.getW(i)<fold.getW(section[k-1])));
  const {swells,impacts} = uniforms;
  at(4);
  assert.ok(swells.value.x<0);
  at(4.6);
  assert.ok(Math.abs(swells.value.x)<1e-6);
  at(5.6);
  assert.ok(Math.abs(impacts.value.x-1)<1e-6);
  assert.ok(swells.value.y<0);
  at(1.65);
  assert.equal(impacts.value.y,0);
  at(0);
  assert.equal(impacts.value.x,1);
  assert.equal(swells.value.x,1);
});

test('Droplets fan out from the headland and land within the stage under gravity and crosswind',()=>{
  const {drops,sheets,mist,uniforms} = surf();
  const {position,launch,velocity} = drops.geometry.attributes;
  let high = 0, peak = 0, nearRock = 0, right = 0;
  for (let i=0;i<position.count;i++) {
    const source = new Vector3().fromBufferAttribute(position,i);
    const v = new Vector3().fromBufferAttribute(velocity,i);
    const time = uniforms.impacts.value.getComponent(launch.getY(i))-launch.getX(i);
    const landing = (v.y+Math.sqrt(v.y**2+19.62*source.y))/9.81;
    const point = t=>source.clone().addScaledVector(v,t).addScaledVector(new Vector3(-.47,-4.905,-.09),t*t);
    assert.ok(point(v.y/9.81).y<=10);
    assert.ok(Math.abs(point(landing).y)<.0001);
    for (const t of [0,landing,v.x/.94,v.z/.18]) {
      if (t<0 || t>landing) continue;
      const {x,z} = point(t);
      assert.ok(Math.abs(x)<=40 && z>=-22 && z<3);
    }
    if (time<=0 || time>=landing) continue;
    const p = point(time);
    peak = Math.max(peak,p.y);
    if (p.y>6) high++;
    if (Math.hypot(source.x-11,source.z+6)<1.25) nearRock++;
    if (p.x>14) right++;
  }
  assert.ok(high>100 && peak>8 && peak<10 && nearRock>250 && right>200);
  const roots = sheets.geometry.attributes.position;
  const {origin} = mist.geometry.attributes;
  const jets = new Set();
  for (let i=0;i<roots.count;i++) jets.add(new Vector3().fromBufferAttribute(roots,i).toArray().join());
  assert.ok(jets.size>20);
  for (let i=0;i<origin.count;i++) assert.ok(jets.has(new Vector3().fromBufferAttribute(origin,i).toArray().join()));
});

test('All layers follow live lighting, local eye, reversible reveal and the reduced motion clock',()=>{
  const {root,phase,light,at,prepareView,animate,uniforms} = surf();
  for (const mesh of root.children) {
    for (const [key,reference] of Object.entries(light)) assert.equal(mesh.material.uniforms[key],reference);
    assert.equal(mesh.material.uniforms.seconds,phase.time);
    assert.equal(mesh.material.uniforms.reveal,uniforms.reveal);
    assert.equal(mesh.material.uniforms.viewer,uniforms.viewer);
  }
  const eye = new Vector3(-40,37,95);
  prepareView(eye);
  assert.deepEqual(uniforms.viewer.value,eye);
  assert.notEqual(uniforms.viewer.value,eye);
  const hero = uniforms.impacts.value.clone();
  animate(.4);
  const partial = uniforms.reveal.value;
  assert.ok(partial>0 && partial<1);
  animate(1);
  assert.ok(root.children.every(node=>node.visible));
  at(19);
  assert.notDeepEqual(uniforms.impacts.value,hero);
  animate(.4);
  assert.equal(uniforms.reveal.value,partial);
  animate(0);
  assert.ok(root.children.every(node=>!node.visible));
  at(0);
  animate(1);
  assert.deepEqual(uniforms.impacts.value,hero);
  assert.equal(uniforms.reveal.value,1);
});
