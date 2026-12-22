import assert from 'node:assert/strict';
import test from 'node:test';
import {presentationEye} from '../../ios-app/Renderer/presentation-eye.js';
import {compareParallax} from '../../ios-app/Renderer/study.js';

const mounts = [
  {x:-4.915,y:228.352,z:142.099,angle:125.83},
  {x:17.143,y:228.392,z:138.96,angle:130.851},
];
const dt = 1000/120;
const ease = t => .5-.5*Math.cos(Math.PI*Math.max(0,Math.min(1,t)));
const largest = rows => rows.reduce((a,b)=>a.value>b.value?a:b);

function replay({seat,rate,axis,move,gentle=()=>true,tracking=()=>true,frames=420,transfer,lag=rate===30?63:48}) {
  let f=presentationEye(),reference;
  const out=[];
  for(let i=0;i<frames;i++) {
    const now=i*dt, time=now-lag;
    const c={mode:'duo',angle:seat.angle,auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350,gentle:gentle(i)};
    if(i%(120/rate)===0 && tracking(i)!==null) {
      const sample={time,x:seat.x,y:seat.y-260,z:seat.z-350,valid:tracking(i),world:true};
      sample[axis]+=move(i,time);
      if(sample.valid) reference??={x:0,y:sample.y+260,z:sample.z+350};
      f.receive(sample,now,c);
    }
    if(i===transfer) {
      const copy=presentationEye();
      copy.restore(JSON.parse(JSON.stringify(f.capture())));
      f=copy;
    }
    const {eye,valid,fresh}=f.sample(now,dt,c);
    const position=eye[axis]-seat[axis];
    out.push({now,position,valid,fresh,step:position-(out.at(-1)?.position??0)});
    if(i>90) assert.deepEqual(f.reference(c),reference);
  }
  return out;
}

test('A single unsupported face sample cannot throw a still Gentle view, including after a lean',t=>{
  const peaks=[],steps=[];
  for(const {angle,...point} of mounts) for(const rate of [30,60]) for(const axis of 'xyz') {
    const seat={angle,...point};
    for(const sign of [-1,1]) for(const hold of [0,24]) for(const shift of [19,34]) {
      const args={seat,rate,axis,move:(i,time)=>hold*ease((time-500)/400)+(i===204?sign*shift:0)};
      const frames=replay(args);
      assert.deepEqual(frames,replay({...args,transfer:204}));
      const base=frames[203].position;
      const samples=frames.slice(204);
      const key={angle,rate,axis,sign,hold,shift};
      peaks.push({...key,value:Math.max(...samples.map(f=>Math.abs(f.position-base)))});
      steps.push({...key,value:Math.max(...samples.map(f=>Math.abs(f.step)))});
      assert.ok(Math.abs(frames.at(-1).position-base)<.001);
    }
  }
  const worst={peak:largest(peaks),step:largest(steps),cases:peaks.length};
  t.diagnostic(JSON.stringify(worst));
  assert.ok(worst.peak.value<1.1 && worst.step.value<.45,JSON.stringify(worst));
});

test('A real lean following a quiet interval reaches the held position and returns home',()=>{
  for(const seat of mounts) for(const rate of [30,60]) for(const axis of 'xyz') for(const distance of [2,3,4,24,48]) {
    const move=(i,t)=>distance*(ease((t-650)/370)-ease((t-1800)/370));
    for(const gentle of [true,false]) {
      const frames=replay({seat,rate,axis,move,gentle:()=>gentle});
      const end=frames[197].position;
      const key=[seat.angle,axis,rate,distance,gentle,end].join(' ');
      if(!gentle) assert.ok(Math.abs(end-distance)<.001,key);
      else {
        const fraction=distance<=4 ? axis==='x'?.25:.22 : axis==='x'?.60:.5;
        assert.ok(end>=distance*fraction-.001 && end<.9*distance,key);
        assert.ok(Math.max(...frames.slice(70,197).map(f=>f.position))-end<1.6,key);
        const onset=threshold=>frames.find(f=>f.now>=650 && f.position>threshold)?.now-650;
        assert.ok(onset(end*.05)<245,key);
        assert.ok(onset(distance*.05)<(distance<=4?285:245),key);
      }
      assert.ok(Math.abs(frames.at(-1).position)<.001,key);
    }
  }
});

test('Changing the response at a fixed head position cannot predict a lean beyond the two modes',t=>{
  const errors=[];
  for(const seat of mounts) for(const rate of [30,60]) for(const axis of 'xyz') {
    for(const distance of [24,48]) for(const first of [true,false]) {
      const move=(i,t)=>distance*ease((t-530)/450);
      const args={seat,rate,axis,move,gentle:i=>i<204?first:!first};
      const frames=replay(args);
      assert.deepEqual(frames,replay({...args,transfer:245}));
      const start=frames[203].position,end=frames.at(-1).position;
      const value=Math.max(...frames.slice(204).map(f=>Math.max(f.position-Math.max(start,end),Math.min(start,end)-f.position)));
      errors.push({value,angle:seat.angle,axis,rate,distance,first});
      assert.ok(Math.abs((first?end:start)-distance)<.001);
      assert.ok(Math.abs(end-start)>distance*.2);
    }
  }
  t.diagnostic(JSON.stringify(largest(errors)));
  assert.ok(largest(errors).value<.1,JSON.stringify(largest(errors)));
});

test('A loss holds the current pose through a single false return and a transferred scene',()=>{
  for(const seat of mounts) for(const rate of [30,60]) for(const axis of 'xyz') for(const lost of [null,false]) {
    const move=(i,t)=>24*ease((t-510)/370)+(i===244?22:0);
    const args={seat,rate,axis,move,tracking:i=>i>=184&&i<244?lost:true};
    const frames=replay(args);
    assert.deepEqual(frames,replay({...args,transfer:244}));
    const base=frames[183].position;
    for(const f of frames.slice(206,244+120/rate)) {
      assert.equal(f.fresh,false);
      assert.ok(Math.abs(f.position-base)<.001);
    }
    assert.equal(frames[244+240/rate].fresh,true);
    assert.ok(Math.abs(frames.at(-1).position-base)<.001);
  }
});

test('Normal stays fixed while a requested comparison holds for touch and yields to the pointer and tracking loss',()=>{
  const config={mode:'duo',auto:true,tabletop:true};
  for(const seat of mounts) for(const wave of [1,2,3,4]) {
    const view=compareParallax();
    const settings={wave,travel:6,rate:.5,pulse:1000};
    let current;
    for(let i=0;i<120;i++) assert.equal(view(config,seat,{},i*dt,true),seat);
    for(let i=120;i<=180;i++) current=view(config,seat,settings,i*dt,true);
    assert.ok(Math.abs(current.x-seat.x)>5);
    for(let i=181;i<190;i++) assert.deepEqual(view(config,seat,{...settings,holding:true},i*dt,true),current);
    const snapshot=view.capture();
    const copy=compareParallax();
    copy.restore(JSON.parse(JSON.stringify(snapshot)));
    for(let i=190;i<=240;i++) {
      const a=view(config,seat,{...settings,pointer:{x:.5,y:.5}},i*dt,true);
      const b=copy(config,seat,settings,i*dt,true,false);
      if(i>210) {
        assert.equal(a,seat);
        assert.equal(b,seat);
      }
    }
    assert.equal(view(config,seat,settings,3000,false),seat);
    assert.equal(copy(config,seat,{...settings,noMotion:true},3000,true),seat);
  }
});

test('An isolated bad reading after braking has no continuing lean to support it',t=>{
  const results=[];
  for(const rate of [30,60]) for(const axis of 'xyz') for(const pause of [120,310,600]) for(const noise of [0,.6]) {
    const seat=mounts[0];
    const move=(i,time)=>48*ease((time-600)/400)+noise*(.69*Math.sin(time*rate*.001*1.89)+.29*Math.sin(time*rate*.001*.39));
    const steady=replay({seat,rate,axis,move,frames:305});
    for(const error of [-34,-8,8,34]) {
      const spike=(i,time)=>move(i,time)+(time>=1000+pause && time<1000+pause+1000/rate ? error : 0);
      const poses=replay({seat,rate,axis,move:spike,frames:305});
      const value=Math.max(...poses.map((p,i)=>Math.abs(p.position-steady[i].position)));
      results.push({axis,rate,pause,noise,error,value});
    }
  }
  t.diagnostic(JSON.stringify({cases:results.length,peak:largest(results)}));
  assert.ok(largest(results).value<1.1,JSON.stringify(largest(results)));
});

test('Noisy breathing after a diagonal lean stays near the new viewpoint',t=>{
  const results=[];
  for(const rate of [30,60]) for(const distance of [0,24,48]) for(const phase of [0,1,2,3,4,5]) {
    const seat=mounts[0];
    const config={mode:'duo',angle:seat.angle,auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350,gentle:true};
    const f=presentationEye();
    let base,value=0;
    for(let i=0;i<=500;i++) {
      const now=i*dt,time=now-(rate===30?63:48);
      if(i%(120/rate)===0) {
        const p={time,x:seat.x,y:seat.y-260,z:seat.z-350,valid:true,world:true};
        const motion=distance*ease((time-610)/400)+3/Math.hypot(.4,.6,1)*Math.sin(.006*Math.max(0,time-1400));
        for(const [k,axis] of [...'xyz'].entries()) {
          const n=time*rate*.001+k+phase;
          p[axis]+=[.4,.6,1][k]*motion+.6*(.69*Math.sin(n*1.89)+.29*Math.sin(n*.39));
        }
        f.receive(p,now,config);
      }
      const {eye}=f.sample(now,dt,config);
      if(now<1400) continue;
      base??=eye;
      value=Math.max(value,Math.hypot(eye.x-base.x,eye.y-base.y,eye.z-base.z));
    }
    results.push({rate,distance,phase,value});
  }
  t.diagnostic(JSON.stringify({cases:results.length,peak:largest(results)}));
  assert.ok(largest(results).value<1.35);
});

test('Measured travel eases to a stop without a second large sweep past the viewer',t=>{
  const results=[];
  for(const rate of [30,60]) for(const axis of 'xyz') for(const duration of [210,260,335,460]) {
    const seat=mounts[0];
    const move=(i,time)=>48*(ease((time-750)/duration)-ease((time-2150)/duration));
    const frames=replay({seat,axis,rate,move,gentle:()=>false,frames:470});
    const steady=frames[245].position;
    assert.ok(Math.abs(steady-48)<.001 && Math.abs(frames.at(-1).position)<.001);
    const value=Math.max(...frames.slice(85).map(f=>Math.max(f.position-steady,-f.position)));
    const recoil=Math.max(...frames.filter(f=>f.now>750+duration+110 && f.now<2000).map(f=>steady-f.position));
    results.push({rate,axis,duration,value,recoil});
  }
  t.diagnostic(JSON.stringify({cases:results.length,peak:largest(results),recoil:Math.max(...results.map(r=>r.recoil))}));
  assert.ok(largest(results).value<8 && results.every(r=>r.recoil<4));
});

test('A continuous measured lean keeps its travel through camera noise',t=>{
  const results=[];
  for(const rate of [30,60]) for(const speed of [.04,.11,.17,.25]) for(const direction of [-1,1]) {
    const seat=mounts[0];
    const travel=time=>speed*Math.max(0,time-720);
    const move=(i,time)=>direction*travel(time)+.6*(.69*Math.sin(time*rate*.001*1.89)+.29*Math.sin(time*rate*.001*.39));
    const frames=replay({seat,axis:'x',rate,move,gentle:()=>false,frames:400}).filter(f=>f.now>940 && travel(f.now)<100);
    const value=Math.sqrt(frames.reduce((s,f)=>s+(direction*f.position-travel(f.now))**2,0)/frames.length);
    results.push({rate,speed,direction,value});
    if(speed<=.04) assert.ok(value<1.5);
  }
  t.diagnostic(JSON.stringify({cases:results.length,rms:largest(results)}));
  assert.ok(largest(results).value<3);
});

test('One stray face during a measured stop or response change cannot restart the previous lean',t=>{
  const toggles=[],stops=[];
  for(const rate of [30,60]) for(const axis of 'xyz') {
    const seat=mounts[0];
    const hold=(i,time)=>48*ease((time-350)/420);
    for(const first of [true,false]) {
      const gentle=i=>i<180?first:!first;
      const baseline=replay({seat,axis,rate,move:hold,gentle,frames:335});
      for(const gap of [0,12,24,44,56]) for(const error of [-19,19]) {
        const move=(i,time)=>hold(i,time)+(i===180+gap?error:0);
        const path=replay({seat,axis,rate,move,gentle,frames:335});
        const value=Math.max(...path.map((p,i)=>Math.abs(p.position-baseline[i].position)));
        toggles.push({axis,rate,first,gap,error,value});
      }
    }
    const gentle=()=>false;
    for(const noise of [0,.6]) {
      const move=(i,time)=>48*ease((time-600)/400)+noise*(.69*Math.sin(time*rate*.001*1.89)+.29*Math.sin(time*rate*.001*.39));
      const baseline=replay({seat,axis,rate,move,gentle,frames:330});
      for(const pause of [120,310,600]) for(const error of [-19,19]) {
        const spike=(i,time)=>move(i,time)+(time>=1000+pause && time<1000+pause+1000/rate?error:0);
        const path=replay({seat,axis,rate,move:spike,gentle,frames:330});
        const value=Math.max(...path.map((p,i)=>Math.abs(p.position-baseline[i].position)));
        stops.push({axis,rate,pause,noise,error,value});
      }
    }
  }
  t.diagnostic(JSON.stringify({switches:toggles.length,transition:largest(toggles),stops:stops.length,measured:largest(stops)}));
  assert.ok(largest(stops).value<1.1,JSON.stringify(largest(stops)));
  assert.ok(largest(toggles).value<1.5,JSON.stringify(largest(toggles)));
});

test('A noisy measured stop dampens the false reversal while preserving a real return',t=>{
  const seat=mounts[0];
  const peaks=[],recoils=[];
  for(const rate of [30,60]) for(const duration of [235,310,400,520]) for(const phase of [2,9,13,19,26,31]) {
    for(const sign of [-1,1]) {
      const begin=706+phase;
      const move=(i,time)=>sign*48*(ease((time-begin)/duration)-ease((time-1925-phase)/duration))
        +.65*(.64*Math.cos(2.76*time*rate*.001+phase)+.34*Math.sin(.75*time*rate*.001+sign));
      const frames=replay({seat,rate,axis:'x',move,gentle:()=>false,frames:423}).slice(72);
      const position=f=>sign*f.position;
      const peak=Math.max(...frames.map(f=>Math.max(position(f)-48,-position(f))));
      const held=frames.filter(f=>f.now>=begin+duration+120 && f.now<1850);
      const recoil=48-Math.min(...held.map(position));
      peaks.push({rate,duration,phase,sign,value:peak});
      recoils.push({rate,duration,phase,sign,value:recoil});
      assert.ok(Math.abs(position(held.at(-1))-48)<.5);
      assert.ok(Math.abs(position(frames.at(-1)))<.5);
    }
  }
  const result={cases:peaks.length,peak:largest(peaks),recoil:largest(recoils)};
  t.diagnostic(JSON.stringify(result));
  assert.ok(result.peak.value<12 && result.recoil.value<8,JSON.stringify(result));
});
