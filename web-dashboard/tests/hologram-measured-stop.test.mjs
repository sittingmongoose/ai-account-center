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

import { defaults, eyeFilter } from '../hologram/eye.js';

const config = {...defaults,mode:'duo',angle:126.05};

const sample = (time,x) => ({time,valid:true,x,y:0,z:0});
test('The folded camera coasts through late and dropped frames without stepping between measurements',()=>{
  const seat={...config,auto:true,tabletop:true};
  const stamp=n=>n*1000/30+Math.sin(.73*n)*1.6;
  const lean=t=>42*Math.sin(2*Math.PI*.71*t/1000);
  for(const lag of [98,115]) {
    const filter=presentationEye();
    let index=0,seed=11,squared=0,count=0,previous,step=0,worst=0,jerk=0;
    for(let tick=0;tick<1500;tick++){
      const now=tick*dt;
      while(stamp(index)+lag+4*Math.sin(.37*index)<=now+.001){
        const time=stamp(index);
        seed=(Math.imul(seed,1664525)+1013904223)>>>0;
        const x=lean(time)+.39*(seed/2147483648-1+.39*Math.sin(1.7*index));
        if(index%83!==5 && index%83!==6) filter.receive({...sample(time,x),y:54,z:-127,world:true},now);
        index++;
      }
      const {x}=filter.sample(now+11,dt,seat).eye;
      if(tick>130){
        squared+=(x-lean(now+11))**2;
        worst=Math.max(worst,Math.abs(x-previous));
        jerk+=(x-previous-step)**2;
        count++;
      }
      step=x-previous;
      previous=x;
    }
    console.log("LATE",lag,Math.sqrt(squared/count),Math.sqrt(jerk/count),worst);
    assert.ok(Math.sqrt(squared/count)<(lag<100 ? 4:5.6));
    assert.ok(Math.sqrt(jerk/count)<.8);
    assert.ok(worst<4.6);
  }
});

test('The camera waits for a measured reversal after a lean and follows a deliberate return',t=>{
  const held=[],returning=[];
  for (const rate of [30,60]) for (const duration of [271,381,414]) for (const phase of [1,4,7,10,14,20]) for (const sign of [-1,1]) {
    const seat=mounts[1], start=754+phase, end=1780-phase;
    const travel=time=>sign*(44*ease((time-start)/duration)-35*ease((time-end)/duration));
    const move=(i,time)=>travel(time)+.4*Math.cos(.026*time+phase)+.22*Math.sin(.074*time+phase);
    const view=replay({seat,rate,axis:'x',move,gentle:()=>false,frames:345});
    const swing=view.filter(x=>x.now>start+duration+122 && x.now<end-36);
    const value=Math.max(...swing.map(x=>Math.abs(x.position-sign*44)));
    const home=view.filter(x=>x.now>=end+duration*.6 && x.now<end+duration*.92);
    const error=Math.max(...home.map(x=>Math.abs(x.position-travel(x.now))));
    held.push({rate,duration,phase,sign,value});
    returning.push({rate,duration,phase,sign,value:error});
    assert.ok(Math.abs(view.at(-1).position-sign*9)<.9);
  }
  console.log('BRAKE',largest(held).value,largest(returning).value);
  t.diagnostic(JSON.stringify({count:held.length,hold:largest(held),returning:largest(returning)}));
  assert.ok(largest(held).value<1.7 && largest(returning).value<9);
});
test('A single reading outside the usual seated drift cannot launch a lean',t=>{
  let worst=0,count=0;
  for(const rate of [30,60]) for(const axis of ['x','y','z']) for(const sign of [-1,1]){
    const stride=120/rate;
    for(let i=0;i<1250;i++){
      const seedPhase=i*7;
      const centre=(36+seedPhase%31)*stride;
      const phase=seedPhase*.19;
      let seed=4098+seedPhase*931659;
      function move(frame,time){
        seed=(Math.imul(seed,1664525)+1013904223)>>>0;
        const drift=.48*Math.sin(.013*time+phase)+.22*(seed/2147483648-1);
        return drift+(frame===centre ? sign*(2.2+(seedPhase%6)*.5) : 0);
      }
      const view=replay({seat:mounts[1],rate,axis,move,frames:centre+18,gentle:()=>false});
      for(const reading of view.slice(centre-4)) worst=Math.max(worst,Math.abs(reading.position));
      count++;
    }
  }
  t.diagnostic(JSON.stringify({worst,count}));
  assert.ok(worst<1.5);
});

test('A delayed face settling at the end of a short lean cannot start an invented return',t=>{
  const holds=[],returns=[];
  for (const [rate,lag] of [[60,72],[60,75],[30,85],[30,103]]) {
    for (const axis of 'xyz') for (const sign of [-1,1]) for (const phase of [3,12,21,30]) {
      const start=760+phase,stop=start+360,back=stop+850;
      const move=(i,time)=>sign*36*(ease((time-start)/(stop-start))-ease((time-back)/560))
        +.34*Math.cos(.037*time+phase)+.25*Math.sin(.059*time);
      const view=replay({seat:{x:15.64,y:247.1,z:180.62,angle:126.02},rate,axis,move,lag,gentle:()=>false,frames:400});
      const quiet=view.filter(f=>f.now>=stop+122 && f.now<back);
      const home=view.filter(f=>f.now>=back+560 && f.now<=back+790);
      const key={rate,lag,axis,sign,phase};
      holds.push({...key,value:Math.max(...quiet.map(f=>Math.abs(f.position-36*sign)))});
      returns.push({...key,value:Math.max(...home.map(f=>Math.abs(f.position)))});
      assert.ok(Math.abs(view.at(-1).position)<.9);
    }
  }
  t.diagnostic(JSON.stringify({count:holds.length,hold:largest(holds),returning:largest(returns)}));
  assert.ok(largest(holds).value<1.7,JSON.stringify(largest(holds)));
  assert.ok(largest(returns).value<9,JSON.stringify(largest(returns)));
});

test('A gentle lean leaves rest in either direction under sustained camera delay',t=>{
  const results=[];
  const bounds={x:[-115,115],y:[150,680],z:[120,680]};
  for(const seat of mounts) for(const rate of [30,60]) for(const axis of 'xyz') {
    for(const lag of rate===30?[85,103]:[72,75]) for(const distance of [2,3,4,24,48]) {
      for(const sign of [-1,1]) for(let phase=0;phase<120/rate;phase++) {
        const start=650+phase*dt;
        const move=(_,time)=>sign*distance*(ease((time-start)/370)-ease((time-start-1150)/370));
        const frames=replay({seat,rate,axis,move,lag,frames:345});
        const end=sign*frames[197].position;
        const onset=threshold=>frames.find(f=>f.now>=start && sign*f.position>threshold)?.now-start;
        const first=onset(end*.05), progress=onset(distance*.05);
        const fraction=distance<=4 ? axis==='x'?.25:.22 : axis==='x'?.60:.5;
        const overrun=Math.max(...frames.slice(70,197).map(f=>sign*f.position))-end;
        const rest=Math.abs(frames.at(-1).position);
        const reference=sign*replay({seat,rate,axis,move,frames:198}).at(-1).position;
        const room=sign*(bounds[axis][Number(sign>0)]-seat[axis]);
        const ok=end>=Math.min(distance,room)*fraction-.001 && end<.9*distance && end<=room &&
          overrun<1.6 && rest<.001 && Math.abs(end-reference)<.001;
        results.push({rate,lag,axis,phase,distance,sign,end,first,progress,ok});
      }
    }
  }
  const late=results.filter(v=>!v.ok || !(v.first<245 && v.progress<(v.distance<=4?285:245)));
  t.diagnostic(JSON.stringify({cases:results.length,late:late.length,first:Math.max(...results.map(v=>v.first)),small:Math.max(...results.filter(v=>v.distance<=4).map(v=>v.progress)),large:Math.max(...results.filter(v=>v.distance>4).map(v=>v.progress))}));
  assert.equal(late.length,0,JSON.stringify(late.slice(0,2)));
});
