import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {gzipSync} from 'node:zlib';
import {Group,Mesh,Raycaster,Vector3} from 'three';
import {architecture} from '../hologram/worlds/architecture.js';
import {jets as jetProgram,pool as poolProgram,nozzles} from '../hologram/worlds/fountain-show.js';
import {worlds} from '../hologram/landscape-worlds.js';
import {fountain} from '../hologram/worlds/fountain.js';

function scene() {
  const root=new Group(),time={value:0};
  fountain(architecture,{root,phase:{time}});
  const body=root.children.find(m=>!m.material.transparent);
  const jets=root.children.find(m=>m.material.transparent);
  return {root,time,body,jets};
}

test('The fountain fits inside the first brass circle without changing picks or the view bounds',t=>{
  const {root,time,body,jets}=scene();
  assert.equal(root.children.length,2);
  assert.ok(body && jets);
  let triangles=0,foot=0;
  for(const mesh of root.children) {
    const {material,geometry}=mesh;
    assert.deepEqual(mesh.position.toArray(),[1,0,36.5]);
    assert.equal(mesh.userData.light,true);
    assert.equal(material.depthTest,true);
    assert.equal(material.depthWrite,mesh===body);
    assert.equal(material.uniforms.seconds,time);
    const hits=[];
    mesh.raycast({},hits);
    assert.deepEqual(hits,[]);
    const {position}=geometry.attributes;
    for(const attr of Object.values(geometry.attributes)) {
      assert.equal(attr.count,position.count);
      assert.ok(attr.array.every(Number.isFinite));
    }
    assert.ok(geometry.index.array.every(i=>i<position.count));
    triangles+=geometry.index.count/3;
    for(let i=0;i<position.count;i++) {
      const r=Math.hypot(position.getX(i),position.getZ(i)),y=position.getY(i);
      assert.ok(r<5.21-.09 && y>=0 && y<5.9);
      if(y===0) foot=Math.max(foot,r);
    }
  }
  assert.ok(foot>4.8);
  const bytes=gzipSync(readFileSync(new URL('../hologram/worlds/fountain.js',import.meta.url))).length;
  t.diagnostic(triangles+' triangles, '+bytes+' standalone gzip bytes');
  assert.ok(triangles<=8000 && bytes<=5500);
});

test('Each fluted jet rises from brass, clears the sculpture and falls under gravity into the lit pool',()=>{
  const {body,jets}=scene();
  const solid=new Mesh(body.geometry,body.material);
  const {position,detail,normal}=jets.geometry.attributes;
  const streams=new Map();
  for(let i=0;i<detail.count;i++) {
    if(detail.getW(i)!==0) continue;
    const id=detail.getZ(i),t=detail.getX(i)*detail.getY(i);
    if(!streams.has(id)) streams.set(id,new Map());
    const rings=streams.get(id);
    if(!rings.has(t)) rings.set(t,[]);
    rings.get(t).push(new Vector3().fromBufferAttribute(position,i));
    assert.ok(Math.abs(new Vector3().fromBufferAttribute(normal,i).length()-1)<1e-6);
  }
  assert.equal(streams.size,12);
  const down=new Vector3(0,-1,0);
  const surface=p=>new Raycaster(new Vector3(p.x,7,p.z),down).intersectObject(solid)[0];
  const heights=new Set();
  for(const rings of streams.values()) {
    const path=Array.from(rings,([t,ring])=>{
      assert.ok(ring.length>=5);
      const center=ring.reduce((sum,p)=>sum.add(p),new Vector3()).divideScalar(ring.length);
      assert.ok(ring.every(p=>p.distanceTo(center)>.04));
      return {t,center};
    });
    const start=path[0].center,{center:end,t:duration}=path.at(-1);
    const source=surface(start),impact=surface(end);
    assert.equal(body.geometry.attributes.detail.getX(source.face.a),1);
    assert.ok(source.point.y>=start.y && source.point.y-start.y<.05);
    assert.equal(body.geometry.attributes.detail.getX(impact.face.a),3);
    assert.ok(impact.point.distanceTo(end)<1e-5);
    heights.add(Math.round(start.y));
    assert.ok(path.length>=15 && Math.max(...path.map(p=>p.center.y))>start.y+1);
    for(const {t,center} of path.slice(1,-1)) {
      const predicted=start.clone().lerp(end,t/duration);
      predicted.y+=4.905*t*(duration-t);
      assert.ok(center.distanceTo(predicted)<1e-5);
      assert.ok(surface(center).point.y<center.y);
    }
  }
  assert.equal(heights.size,2);
});

test('The splash flecks and drifting beads fall back within the inner wall',()=>{
  const {jets}=scene();
  const {position,normal,detail}=jets.geometry.attributes;
  const counts=new Map();
  for(let i=0;i<detail.count;i++) {
    const kind=detail.getW(i);
    if(!kind || detail.getX(i)<0 || detail.getY(i)<0) continue;
    counts.set(kind,(counts.get(kind)??0)+1);
    if(kind!==1 && kind!==3) continue;
    const p=new Vector3().fromBufferAttribute(position,i);
    const v=new Vector3().fromBufferAttribute(normal,i);
    const t=(v.y+Math.sqrt(v.y*v.y+19.62*(p.y-.78)))/9.81;
    assert.ok(t>0);
    const r=Math.hypot(p.x+v.x*t,p.z+v.z*t);
    assert.ok(r>1.32 && r<4);
  }
  assert.ok(counts.get(1)>=120 && counts.get(2)===12);
  const groups=Array.from({length:12},()=>new Set());
  for(let i=0;i<detail.count;i++) {
    const mark=detail.getZ(i);
    if(detail.getW(i)===3) groups[Math.floor(mark)].add(mark);
  }
  assert.ok(counts.get(3)>=12*28);
  assert.match(jets.material.vertexShader,/mod\(seconds\+duration\*fract\(detail\.z\)\+5\.3\*seed,duration\)/);
  for(const group of groups) {
    const phases=[...group].sort((a,b)=>a-b);
    for(let i=0;i<phases.length;i++) {
      const next=phases[i+1]??(phases[0]+1);
      assert.ok(Math.abs(next-phases[i]-1/28)<.000002);
    }
  }
});

const helper=jetProgram+poolProgram;
const stagger=Number(helper.match(/seconds\+seed\*([\d.]+)/)[1]);
const cadence=Number(helper.match(/seed\*[\d.]+,([\d.]+)\)/)[1]);
const shaderFlights=[...helper.match(/mix\(mix\(([\d.]+),([\d.]+)/).slice(1),
  helper.match(/\),([\d.]+),step\(7\.5/)[1]].map(Number);

function streamsOf(jets) {
  const {position,detail}=jets.geometry.attributes;
  const streams=new Map();
  for(let i=0;i<detail.count;i++) {
    if(detail.getW(i)!==0) continue;
    const seed=detail.getZ(i),t=detail.getX(i)*detail.getY(i);
    if(!streams.has(seed)) streams.set(seed,new Map());
    const rings=streams.get(seed);
    if(!rings.has(t)) rings.set(t,[]);
    rings.get(t).push(new Vector3().fromBufferAttribute(position,i));
  }
  return [...streams.entries()].sort(([a],[b])=>a-b).map(([seed,rings])=>{
    const path=[...rings.entries()].sort(([a],[b])=>a-b).map(([t,ring])=>({
      t,center:ring.reduce((sum,p)=>sum.add(p),new Vector3()).divideScalar(ring.length)}));
    return {seed,path,start:path[0].center,end:path.at(-1).center,flight:path.at(-1).t};
  });
}

const sinceAt=(seconds,seed)=>(seconds+seed*stagger)%cadence;

test('The still view shows illuminated water at different points along the arcs',()=>{
  const a=scene(),b=scene();
  b.time.value=7.3;
  for(let i=0;i<2;i++) {
    assert.deepEqual(a.root.children[i].geometry.attributes.position.array,
      b.root.children[i].geometry.attributes.position.array);
    assert.equal(a.root.children[i].material.vertexShader,b.root.children[i].material.vertexShader);
    assert.equal(a.root.children[i].material.fragmentShader,b.root.children[i].material.fragmentShader);
  }
  const streams=streamsOf(a.jets);
  assert.equal(streams.length,12);
  const heads=streams.map(({seed,flight})=>sinceAt(0,seed)/flight);
  assert.ok(heads.filter(h=>h>.05&&h<.95).length>=4);
  assert.ok(streams.filter(({seed,flight})=>sinceAt(0,seed)-flight>=0).length>=2);
  assert.ok(Math.max(...streams.map(s=>Math.max(...s.path.map(p=>p.center.y))))>5.5);
  const peaks=streams.slice(0,8).map(s=>Math.max(...s.path.map(p=>p.center.y)));
  for(let i=0;i<8;i+=2) assert.ok(peaks[i]>peaks[i+1]+.4);
});

test('All twelve visible impacts start a fresh rise in the fountain recording on both sides of the loop',()=>{
  const streams=streamsOf(scene().jets);
  assert.equal(streams.length,12);
  let gain;
  const layer=name=>value=>{if(name==='fountain') gain=value;};
  const play=worlds.skyline(layer,()=>{},x=>x,layer);
  const level=t=>{play(t,1,0,t);return gain;};
  const acceleration=t=>level(t+.004)-2*level(t)+level(t-.004);
  for(const {seed,flight} of streams) {
    const at=(flight-seed*stagger+2*cadence)%cadence;
    const onset=acceleration(at+.005)-acceleration(at-.005);
    assert.ok(onset>.00001,'missing splash for jet '+seed+' at '+at);
  }
  play(1.4,0,1,1.4);
  assert.equal(gain,0);
});

test('Each jet lights the pool only after its water completes the arc',()=>{
  const {jets}=scene();
  const {position,normal,detail}=jets.geometry.attributes;
  const streams=streamsOf(jets);
  const arcs=jets.material.vertexShader;
  assert.match(arcs,/since-jetFlight\(seed\)/);
  assert.match(helper,/showLaunch\(seed\)-flight/);
  for(const {seed,start,end,flight} of streams) {
    const shaderFlight=shaderFlights[seed>7?2:seed%2];
    assert.equal(Math.fround(shaderFlight),flight,seed+' ripple and jet have identical flight times');
    assert.equal(Math.fround(nozzles[seed].flight),flight,seed+' sound and jet have identical flight times');
    const velocity=end.clone().sub(start).divideScalar(flight);
    velocity.y+=4.905*flight;
    let previous=-1;
    for(const seconds of [0,.37,.83,1.29,1.91,2.53]) {
      const since=sinceAt(seconds,seed);
      if(since<previous) previous=-1;
      assert.ok(since>previous||previous<0);
      previous=since;
      if(since>=flight) continue;
      const near=streams.find(s=>s.seed===seed).path
        .reduce((best,p)=>Math.abs(p.t-since)<Math.abs(best.t-since)?p:best);
      const flown=start.clone().addScaledVector(velocity,near.t);
      flown.y-=4.905*near.t*near.t;
      assert.ok(flown.distanceTo(near.center)<.002,seed+' head on arc at '+seconds);
      assert.ok(flown.y>=start.y||since>.8);
    }
    for(let i=0;i<detail.count;i++) {
      const kind=detail.getW(i);
      if(Math.floor(detail.getZ(i))!==seed||(kind!==1&&kind!==3)) continue;
      if(detail.getX(i)<0||detail.getY(i)<0) continue;
      const p=new Vector3().fromBufferAttribute(position,i);
      const v=new Vector3().fromBufferAttribute(normal,i);
      const duration=(v.y+Math.sqrt(v.y*v.y+19.62*(p.y-.78)))/9.81;
      if(kind===3) {
        assert.ok(Math.abs(duration-flight)<.01,seed+' spray shares jet flight');
        const landed=p.clone().addScaledVector(v,flight);
        landed.y-=4.905*flight*flight;
        assert.ok(Math.abs(landed.y-.78)<.01);
        assert.ok(Math.hypot(landed.x,landed.z)>1.32&&Math.hypot(landed.x,landed.z)<4);
      } else {
        const mid=p.clone().addScaledVector(v,duration*.5);
        mid.y-=4.905*(duration*.5)**2;
        assert.ok(mid.y>.78,seed+' splash rises after delayed launch');
        assert.ok(duration<1.2);
      }
    }
  }
});

test('The bright pulse travels from each brass nozzle to the pool without a jump on relaunch',()=>{
  const {jets}=scene();
  const src=jets.material.vertexShader;
  assert.match(src,/showLaunch\(detail\.z\)-detail\.x\*detail\.y/);
  const [,mid,period,center]=src.match(/\(mod\(delay\+([\d.]+),([\d.]+)\)-([\d.]+)\)\*4\.\/detail\.y/).map(Number);
  assert.equal(mid,center);
  assert.equal(period,3.2);
  const pulse=(flight,u,t)=>Math.exp(-((((t-flight*u+mid)%period-center)*4/flight)**2));
  const paths=streamsOf(jets);
  assert.equal(paths.length,12);
  for(const {flight} of paths){
    for(let i=0;i<=44;i++){
      const u=i/44;
      assert.ok(pulse(flight,u,u*flight)>.9999);
      assert.ok(Math.abs(pulse(flight,u,1e-6)-pulse(flight,u,period-1e-6))<1e-5);
    }
  }
});

test('Each splash starts at impact and every droplet lands before the next launch',()=>{
  const {jets}=scene();
  const {detail,position,normal}=jets.geometry.attributes;
  const src=jets.material.vertexShader;
  const [,offset]=src.match(/: impact-max\(0\.,fract\(detail\.z\)-([.\d]+)\);/);
  assert.match(src,/film\.z=t\/duration;/);
  assert.match(jets.material.fragmentShader,/step\(0\.,film\.z\)\*step\(film\.z,1\.\)/);
  const first=Array(12).fill(Infinity),last=Array(12).fill(0);
  for(let i=0;i<detail.count;i+=1){
    if(detail.getW(i)!==1) continue;
    const mark=detail.getZ(i),seed=Math.floor(mark);
    const delay=Math.max(0,mark-seed-Number(offset));
    const vy=normal.getY(i);
    const duration=(vy+Math.sqrt(vy*vy+19.62*(position.getY(i)-.78)))/9.81;
    first[seed]=Math.min(first[seed],delay);
    last[seed]=Math.max(last[seed],delay+duration);
  }
  for(const {seed,flight} of streamsOf(jets)){
    assert.ok(first[seed]>=0&&first[seed]<.001,seed+' spray coincides with the arrival');
    assert.ok(last[seed]>1&&last[seed]+flight<3.2,seed+' final drop reaches the pool');
  }
});

test('Water ripples and the plaza glow fade continuously across clock and sector boundaries',()=>{
  const street=readFileSync(new URL('../hologram/worlds/rain.js',import.meta.url),'utf8');
  assert.match(street,/jetSpill\(seed,side,spillRadius\)\+jetSpill\(mod\(seed\+1\.,8\.\),1\.-side,spillRadius\)/);
  assert.match(street,/smoothstep\(\.28,\.72,offset\)/);
  const phase=scene().body.material.fragmentShader.match(/phase=([\d.]+)\*d-([\d.]+)\*seconds/);
  const [,travel]=helper.match(/delta=\(d-([\d.]+)\*age/);
  assert.ok(Math.abs(Number(phase[2])/Number(phase[1])-Number(travel))<1e-6);
  const [,a,b]=helper.match(/1\.-smoothstep\(([\d.]+),([\d.]+),age\+flight\)/);
  const smooth=x=>Math.max(0,Math.min(1,x))**2*(3-2*Math.max(0,Math.min(1,x)));
  function wave(t){
    const age=t-shaderFlights[0];
    return Math.exp(-(((.91-.55*age)*5)**2) - 1.15*age)*smooth(age/.047)*(1-smooth((t-Number(a))/(Number(b)-Number(a))));
  }
  assert.ok(wave(2.9)>.08);
  assert.ok(wave(3.199)<.00001);
  assert.equal(wave(0),0);
});
