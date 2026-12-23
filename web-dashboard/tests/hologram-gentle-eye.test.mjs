import {presentationEye} from '../../ios-app/Renderer/presentation-eye.js';
import test from 'node:test';
import assert from 'node:assert/strict';
const dt=1000/120;
const cfg={mode:'duo',angle:126.02,auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350};
const axes=['x','y','z'];
function probe(axis,d,rate,delay,mode,noise,style) {
 const config={...cfg,gentle:style==='gentle'};
 const observer=presentationEye();
 const seat={x:15,y:247,z:182};
 const point=t=>mode==='cycle'?d*Math.sin(Math.max(0,t-1500)*.009):
 mode==='glance'?t<1300?0:t<1350?d:0:
 mode==='ease'?d*(1-Math.cos(Math.PI*Math.max(0,Math.min(1,(t-1500)/335))))/2:
 d*Math.max(0,Math.min(1,(t-1500)/Math.max(80,4*d)));
 let count=0, last=0,speed=0,peak=0,sum=0,k=0;
 let start=-1;
 for(let i=0;i<510;i++){
   const now=i*dt;
   while(count*1000/rate+delay<=now){
     const time=count*1000/rate;
     const sample={x:15,y:-13,z:-168,valid:true,world:true,time};
     sample[axis]+=point(time)+noise*(.74*Math.sin(count*1.9)+.27*Math.sin(count*.48));
     observer.receive(sample,now,config);
     count++;
   }
   const e=observer.sample(now,dt,config).eye;
   if(now<1180)continue;
   const move=e[axis]-seat[axis];
   if(now>1500&&start<0&&Math.abs(move)>=d*.05)start=now-1500;
   peak=Math.max(peak,Math.abs(move));
   speed=Math.max(speed,Math.abs(move-last));
   sum+=move**2;k++;
   last=move;
 }
 return [peak,last,speed,Math.sqrt(sum/k),start];
}

test('Gentle limits quiet breathing, a short glance and the stop after six millimeters',()=>{
  for(const rate of [60,30])for(const axis of axes){
    const lag=rate>40?48:63;
    const quiet=probe(axis,0,rate,lag,'ramp',.75,'gentle');
    const glance=probe(axis,3,rate,lag,'glance',0,'gentle');
    const cycle=probe(axis,3,rate,lag,'cycle',.22,'gentle');
    const short=probe(axis,6,rate,lag,'ramp',0,'gentle');
    assert.ok(cycle[0]<1 && cycle[0]>.28,'3 mm peak '+axis+' '+rate+' = '+cycle[0]);
    assert.ok(cycle[2]<.11);
    assert.ok(quiet[0]<.12 && quiet[3]<.06);
    assert.ok(glance[0]<.6 && Math.abs(glance[1])<.001);
    assert.ok(short[1]>1 && short[1]<2.5 && short[0]-short[1]<.12);
  }
});

test('A deliberate look around a miniature keeps depth without swinging back at the stop',()=>{
  for(const rate of [30,60])for(const axis of axes){
    const lag=rate>40?48:63;
    for(const [d,mode] of [[24,'ease'],[48,'ramp']]){
      const [peak,end,step,rms,start]=probe(axis,d,rate,lag,mode,0,'gentle');
      const measured=probe(axis,d,rate,lag,mode,0,'measured');
      assert.ok(Math.abs(measured[1]-d)<.02);
      assert.ok(end>(axis==='x'?.60:.39)*d && end<.9*d,'Intentional '+axis+' '+rate+' '+d+' '+end);
      assert.ok(peak-end<1.6 && step<3,'Stop '+[axis,rate,d,peak,end,step]);
      assert.ok(rms>.33*d && start>=0 && start<245);
    }
  }
});

test('Gentle keeps the registered seat and an active lean intact across scene adoption',()=>{
  const a=presentationEye(), b=presentationEye();
  const config={...cfg,gentle:true};
  const raw={world:true,x:13,y:-13,z:-168,valid:true};
  for(let i=0;i<200;i++){
    const time=i*dt;
    const sample={...raw,time,x:raw.x+Math.min(34,Math.max(0,(time-860)*.09))};
    if(i%2===0)a.receive(sample,time,config);
    if(i===123)b.restore(JSON.parse(JSON.stringify(a.capture())));
    if(i>123&&i%2===0)b.receive(sample,time,config);
    const eye=a.sample(time+35,dt,config);
    if(i>=123)assert.deepEqual(eye,b.sample(time+35,dt,config));
    if(i===199){
      assert.ok(eye.eye.x>33 && eye.eye.x<38);
      assert.equal(eye.eye.y,247);
      assert.equal(eye.eye.z,182);
      assert.deepEqual(a.reference(config),{x:0,y:247,z:182});
    }
    assert.equal(sample.y,raw.y);
  }
});

const seat = {x:17.143, y:228.392, z:138.96};
const ramp = t => Math.min(1,Math.max(0,t));
const ease = t => .5-.5*Math.cos(Math.PI*ramp(t));
const roomy = {...seat, z:450};

function seatedPath(rate, axis, duration, move, config = {...cfg, gentle:true}, at = seat, lag = rate === 30 ? 63 : 48) {
  const observer = presentationEye();
  let count = 0;
  const frames = [];
  for (let i=0; i*dt<duration; i++) {
    const now = i*dt;
    while (count*1000/rate+lag <= now) {
      const time = count*1000/rate;
      const raw = {x:at.x,y:at.y-260,z:at.z-350,valid:true,world:true,time};
      for (const name of axis) raw[name] += move(time);
      observer.receive(raw,now,config);
      count++;
    }
    const pose = observer.sample(now,dt,config);
    if (now >= 1100) {
      assert.equal(pose.valid,true);
      frames.push([now,...Array.from(axis,name=>pose.eye[name]-at[name])]);
    }
  }
  return frames;
}

function excursion(rate,axis,first,second,d,speed,at=seat,lag,config) {
  const begin=2780;
  const span=1000*Math.abs(d)*Math.sqrt(axis.length)/speed;
  const frames = seatedPath(rate,axis,begin+2*span+1640,t =>
    first*ease((t-350)/505) + second*ease((t-1320)/390)
    + d*(ramp((t-begin)/span)-ramp((t-begin-span-880)/span)),config,at,lag);
  let base=[],previous=[],priorStep=[],peak=0,end=0,step=0,acceleration=0;
  for (const [time,...position] of frames) {
    if (time<=begin) {base=previous=position;priorStep=position.map(()=>0);continue}
    const change=position.map((value,k)=>value-previous[k]);
    step=Math.max(step,Math.hypot(...change));
    acceleration=Math.max(acceleration,Math.hypot(...change.map((value,k)=>value-priorStep[k])));
    peak = Math.max(peak,Math.abs(position[0]-base[0]));
    if (time<begin+span+700) end=position[0]-base[0];
    priorStep=change;
    previous=position;
  }
  return {base:base[0],peak,end,step,acceleration,home:previous[0]-base[0]};
}

test('Small movements stay quiet after two consecutive leans and return to the held view',()=>{
  for (const rate of [60,30]) for (const axis of axes) for (const start of [-18,0,40]) {
    for (const stage of [0,3,8,14]) for (const sign of [-1,1]) {
      const {peak,end,home}=excursion(rate,axis,start,stage,sign*3,18);
      assert.ok(peak<.86 && end*sign>.5,'Small motion at '+[rate,axis,start,stage,sign,peak,end]);
      assert.ok(Math.abs(home)<.04,'Return error '+[rate,axis,start,stage,sign,home]);
    }
  }
});

test('Slow and fast breathing do not turn into repeated large leans',()=>{
  for (const rate of [30,60]) for (const axis of axes) for (const frequency of [.003,.009]) {
    const frames=seatedPath(rate,axis,7200,t =>
      40*ease((t-370)/500) + 3*Math.sin(frequency*Math.max(0,t-1900)));
    const base=frames.find(([t])=>t>=1800)[1];
    const peak=Math.max(...frames.filter(([t])=>t>1900).map(([,x])=>Math.abs(x-base)));
    assert.ok(peak>.38 && peak<.91,'Breathing at '+[axis,rate,frequency,base,peak]);
  }
});

test('Crossing the relaxed range never speeds past the viewer or erases slow, purposeful travel',()=>{
  for (const rate of [30,60]) for (const speed of [2.9,18,45,110]) for (const side of [-1,1]) {
    const lean=excursion(rate,'x',side*32,0,side*24,speed);
    assert.ok(lean.step<=speed*dt/1000,'View outran a lean '+[rate,speed,side,lean.step]);
    assert.ok(lean.end*side>14.4 && lean.end*side<20,'Travel '+[rate,speed,side,lean.end]);
    assert.ok(Math.abs(lean.home)<.04);
  }
});

test('The eye eases into the calibrated near limit instead of snapping against it',()=>{
  for (const rate of [30,60]) {
    const near=excursion(rate,'z',-32,0,-16,240);
    assert.ok(near.base+seat.z>122);
    assert.ok(Math.abs(near.base+seat.z+near.end-120)<.01);
    assert.ok(near.acceleration<.2,'Near-stop acceleration '+[rate,near.acceleration]);
    assert.ok(Math.abs(near.home)<.04);
    const free=excursion(rate,'z',0,0,-16,240);
    assert.ok(free.end<near.end-2 && free.base+seat.z+free.end>128);
  }
});

function pauseLadder(rate, increment, direction) {
  const path = Array.from({length:1+48/increment},(_,i)=>direction*i*increment);
  path.push(path.at(-1)+3, path.at(-1));
  const steps = [...path,...path.slice(0,-3).reverse()];
  const hold = 1200, lead=650;
  const frames = seatedPath(rate,'x',lead+steps.length*hold,t=>{
    const n = Math.max(0,Math.floor((t-lead)/hold));
    const from=steps[Math.max(0,n-1)];
    return from+(steps[n]-from)*ease((t-lead-n*hold)/250);
  });
  return steps.map((_,i)=>frames.find(([t])=>t>=lead+(i+1)*hold-40)[1]);
}

test('Multiple stops in one direction retain the seat and a short reversal comes back to its prior location',()=>{
  for (const rate of [30,60]) for (const increment of [2,3,4,6,8,12,24]) for (const side of [1,-1]) {
    const steps=pauseLadder(rate,increment,side), i=48/increment;
    assert.ok(steps[i]*side>27 && steps[i]*side<39,'Repeated travel '+[rate,increment,side,steps[i]]);
    assert.ok(Math.abs(steps[i]-steps[i+1])<2.45,'Reversal response '+[rate,increment,side,steps[i+1]-steps[i]]);
    assert.ok(Math.abs(steps[i]-steps[i+2])<.04,'Reversal drift '+[rate,increment,side,steps[i+2]-steps[i]]);
    assert.ok(Math.abs(steps.at(-1))<.04,'Ladder drift '+[rate,increment,side,steps.at(-1)]);
  }
});

test('Tracking loss holds the last lean until two reliable poses agree, with exact continuity on adoption',()=>{
  for (const rate of [30,60]) for (const mirror of [true,false]) {
    const a=presentationEye(),b=presentationEye();
    const config={...cfg,gentle:true,mirror};
    let held, next=0, previous, landed;
    for(let i=0;i<435;i++){
      const now=i*dt;
      if(i===210)b.restore(JSON.parse(JSON.stringify(a.capture())));
      if(i===204)a.receive({valid:false,time:now},now,config);
      if(i%(120/rate)===0 && (i<204 || i>=276)) {
        const raw={world:true,valid:true,time:now-54,x:seat.x+40*ease((now-500)/500)-(i>=276?65:0),y:seat.y-260,z:seat.z-350};
        a.receive(raw,now,config);
        if(i>=210)b.receive(raw,now,config);
        if(i>=276)next++;
      }
      const pose=a.sample(now,dt,config);
      if(i>=210)assert.deepEqual(pose,b.sample(now,dt,config));
      if(i===203)held=pose.eye;
      if(i>=204 && next<2){
        assert.equal(pose.fresh,false);
        assert.deepEqual(pose.eye,held);
      }
      if(next>=2){
        assert.equal(pose.fresh,true);
        assert.ok(Math.abs(pose.eye.x-previous.x)<2.6);
        landed=pose.eye.x;
      }
      previous=pose.eye;
    }
    assert.ok(Math.abs(landed*(mirror?-1:1)-seat.x+15.875)<.08);
  }
});

test('A breath after a short stop is quiet at either camera rate, including between capture instants',()=>{
  const results=[];
  for(const rate of [60,30]) for(const phase of [0,6,13,21,28]) for(const axis of axes) {
    const pause=310;
    const begin=1600+phase+pause;
    const frames=seatedPath(rate,axis,begin+1430,t=>{
      const q=(t-begin)/960;
      return 24*ease((t-1180-phase)/420) + 3*Math.sin(2*Math.PI*q)*ease(q*960/140)*ease((1-q)*960/140);
    });
    const base=frames.find(([time])=>time>=begin)[1];
    const peak=Math.max(...frames.filter(([time])=>time>=begin).map(([,x])=>Math.abs(x-base)));
    results.push({axis,rate,phase,peak,base});
  }
  const noisy=results.filter(({peak})=>peak>=.88||peak<.49);
  assert.equal(noisy.length,0,JSON.stringify(noisy.slice(0,4)));
});

test('A rise or retreat preserves depth while absorbing even the second half of a slow lean',()=>{
  for(const axis of ['y','z'])for(const rate of [30,60])for(const amount of [12,24,48]){
    const m=excursion(rate,axis,0,0,amount,48);
    assert.ok(m.end>.2*amount&&m.end<.68*amount,'Large vertical or depth gain '+[axis,rate,amount,m.end]);
    const measured=probe(axis,amount,rate,rate===60?48:63,'ramp',0,'measured');
    assert.ok(Math.abs(measured[1]-amount)<.02);
    assert.ok(Math.abs(m.home)<.03);
  }
});

test('A small change at the end of a long progression cannot pull the scene as far as the head',()=>{
  for(const axis of axes)for(const rate of [30,60])for(const increment of [3,4,6,8,12]){
    const stops=Array.from({length:48/increment+1},(_,i)=>i*increment);
    stops.push(45,48,45,48,0);
    const period=1175;
    const frames=seatedPath(rate,axis,period*stops.length,t=>{
      const step=Math.floor(t/period);
      const offset=stops[Math.max(0,step-1)];
      return offset+(stops[step]-offset)*ease((t%period)/250);
    });
    const lines=stops.map((_,i)=>frames.find(([t])=>t>=(i+1)*period-50)[1]);
    const end=lines.at(-6);
    assert.ok(end>(axis==='x'?27:21));
    for(const back of [lines.at(-5),lines.at(-3)])assert.ok(end-back>.45&&end-back<2.15,'Movement at the end of repeated steps '+[axis,rate,increment,end,back]);
    assert.ok(Math.abs(lines.at(-2)-end)<.04);
    assert.ok(Math.abs(lines.at(-1))<.04);
  }
});

function axisTrace(rate, lag, gentle, axis, from, move, duration, noise=.39, rest={x:0,y:0,z:0}) {
  const observer = presentationEye();
  const config = {...cfg, gentle, evenTravel:true};
  const trace = [];
  let count = 0;
  for (let i=0; i*dt<duration; i++) {
    const now = i*dt;
    while (count*1000/rate+lag <= now) {
      const time = count*1000/rate;
      const raw = {...rest,valid:true,world:true,time};
      raw[axis] = from + move(time) + noise*(.69*Math.sin(count*1.19)+.41*Math.cos(count*.796));
      observer.receive(raw,now,config);
      count++;
    }
    const pose = observer.sample(now,dt,config);
    if (now >= 1100) trace.push(pose.eye[axis]-cfg[{x:'eyeX',y:'eyeY',z:'eyeZ'}[axis]]-from);
  }
  return trace;
}

function sameAcrossAxes(traces, key) {
  for (const axis of ['y','z']) {
    const worst = Math.max(...traces.x.map((v,i)=>Math.abs(v-traces[axis][i])));
    assert.ok(worst<1e-9,'Axis '+axis+' differs from x by '+worst+' at '+key);
  }
}

test('Even head travel moves the view by one rule on every axis in every head travel setting, at modeled and measured camera delay, away from the tracked edges and into them',()=>{
  const edges={x:[-115,115],y:[-110,420],z:[-230,330]};
  const center=axis=>(edges[axis][0]+edges[axis][1])/2;
  for (const gentle of [true,false]) for (const [rate,lag] of [[60,48],[60,75],[30,63],[30,88]]) for (const sign of [-1,1]) {
    for (const [distance,speed] of [[5,40],[15,60],[50,100]]) {
      const move=t=>sign*distance*ease((t-1500)/(1000*distance/speed));
      const traces={}, clean={};
      for (const axis of axes) {
        traces[axis]=axisTrace(rate,lag,gentle,axis,center(axis),move,5200);
        clean[axis]=axisTrace(rate,lag,gentle,axis,center(axis),move,5200,0);
      }
      sameAcrossAxes(traces,[gentle,rate,lag,sign,distance]);
      sameAcrossAxes(clean,[gentle,rate,lag,sign,distance,'clean']);
      const end=clean.x.at(-1)*sign;
      if (gentle) assert.ok(end>.219*distance && end<.676*distance,'Share '+[rate,lag,sign,distance,end]);
      else assert.ok(Math.abs(end-distance)<.01*distance,'Full travel '+[rate,lag,sign,distance,end]);
    }
    for (const room of [40,110]) {
      const traces={};
      for (const axis of axes) {
        const edge=edges[axis][Number(sign>0)];
        traces[axis]=axisTrace(rate,lag,gentle,axis,edge-sign*room,t=>sign*room*ease((t-1500)/(1000*room/120)),5200);
      }
      sameAcrossAxes(traces,[gentle,rate,lag,sign,'edge',room]);
    }
  }
});

test('Even head travel never speeds past the viewer on any axis or diagonal at any lean speed, at modeled and measured camera delay, or erases slow, purposeful travel',()=>{
  const config={...cfg,gentle:true,evenTravel:true};
  const speeds=[2.9,18,...Array.from({length:24},(_,i)=>5*(i+1))];
  const floatRounding=1e-9;
  for (const [rate,lag] of [[60,48],[60,75],[30,63],[30,88]]) for (const axis of ['x','y','z','xz','xy']) for (const speed of speeds) for (const side of [-1,1]) {
    const lean=excursion(rate,axis,side*32,0,side*24,speed,roomy,lag,config);
    assert.ok(lean.step<=speed*dt/1000+floatRounding,'View outran a lean '+[axis,rate,lag,speed,side,lean.step*1000/(speed*dt)]);
    assert.ok(lean.end*side>14.4 && lean.end*side<20,'Travel '+[axis,rate,lag,speed,side,lean.end]);
    assert.ok(Math.abs(lean.home)<.04);
  }
});

test('Even head travel releases a held step over several frames when the head stops right after a held jump, on every axis, and still arrives',()=>{
  const config={...cfg,gentle:true,evenTravel:true};
  const sidewaysStopStepBeforeEvenTravel={30:1.678,60:1.977};
  for (const rate of [30,60]) for (const axis of axes) {
    const period=1000/rate;
    const largestStep=frames=>Math.max(...frames.slice(1).map(([,x],i)=>Math.abs(x-frames[i][1])));
    const jump=after=>seatedPath(rate,axis,3500,t=>t<1500?0:t<1500+period?12:24+after*Math.min(1,(t-1500-period)/period),config,roomy);
    const slow=distance=>seatedPath(rate,axis,3500,t=>distance*ease((t-1500)/500),config,roomy).at(-1)[1];
    const stop=jump(0), go=jump(12);
    assert.ok(largestStep(stop)<=sidewaysStopStepBeforeEvenTravel[rate],'Stop after a held jump '+[rate,axis,largestStep(stop)]);
    assert.ok(Math.abs(stop.at(-1)[1]-slow(24))<.01,'Released travel '+[rate,axis,stop.at(-1)[1],slow(24)]);
    assert.ok(Math.abs(go.at(-1)[1]-slow(36))<.01,'Continued travel '+[rate,axis,go.at(-1)[1],slow(36)]);
  }
});

test('Even head travel from a real seat gives every axis the same share of a lean from 15 to 150 mm in every head travel setting until a tracked edge binds',()=>{
  const rest={x:0,y:140,z:100};
  const edges={x:[-115,115],y:[-110,420],z:[-230,330]};
  for (const gentle of [true,false]) for (const [rate,lag] of [[60,48],[60,75],[30,63],[30,88]]) for (const sign of [-1,1]) {
    for (const distance of [15,22,30,50,75,100,125,150]) {
      const duration=1500+10*distance+2500;
      const move=t=>sign*distance*ease((t-1500)/(10*distance));
      const traces={};
      for (const axis of axes) traces[axis]=axisTrace(rate,lag,gentle,axis,rest[axis],move,duration,.39,rest);
      const evenShare=.675;
      const reach=(gentle?evenShare:1)*distance;
      const bound=axes.filter(axis=>!(rest[axis]+reach<=edges[axis][1] && rest[axis]-reach>=edges[axis][0]));
      const key=[gentle,rate,lag,sign,distance];
      if (!bound.length) sameAcrossAxes(traces,key);
      else {
        const free=axes.filter(axis=>!bound.includes(axis));
        for (const axis of free) assert.ok(Math.max(...traces[free[0]].map((v,i)=>Math.abs(v-traces[axis][i])))<1e-9,'Unbound axes differ at '+key);
        for (const axis of bound) assert.ok(Math.abs(rest[axis]+traces[axis].at(-1)-edges[axis][Number(sign>0)])<.01,'Bound axis '+axis+' off its edge at '+key);
      }
    }
  }
});

test('Even head travel releases a held step as smoothly after a sample that dips back or carries camera noise as after a still stop, on every axis',()=>{
  const config={...cfg,gentle:true,evenTravel:true};
  const sidewaysStopStepBeforeEvenTravel={30:1.678,60:1.977};
  const largestStep=frames=>Math.max(...frames.slice(1).map(([,v],i)=>Math.abs(v-frames[i][1])));
  for (const [rate,lag] of [[60,48],[60,75],[30,63],[30,88]]) for (const axis of axes) for (const side of [-1,1]) {
    const period=1000/rate;
    const held=(dip,noise=0)=>seatedPath(rate,axis,3500,t=>side*(t<1500?0:t<1500+period?12:t<1500+2*period?24:24+dip+noise*(.69*Math.sin(t*.0714)+.41*Math.cos(t*.0478))),config,roomy,lag);
    for (const [dip,noise] of [[0,0],[.001,0],[-.001,0],[-.01,0],[-.1,0],[-.39,0],[0,.39]]) {
      const step=largestStep(held(dip,noise));
      assert.ok(step<=sidewaysStopStepBeforeEvenTravel[rate],'Held step released at once '+[rate,lag,axis,side,dip,noise,step]);
    }
  }
});
