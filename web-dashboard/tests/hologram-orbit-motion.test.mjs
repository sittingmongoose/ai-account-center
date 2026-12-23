import assert from 'node:assert/strict';
import test from 'node:test';
import {presentationEye} from '../../ios-app/Renderer/presentation-eye.js';

const baseConfig={mode:'duo',auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350};
const seats=[
  {x:0,y:330,z:440,angle:125,up:.72,forward:0,direction:1},
  {x:-44,y:400,z:450,angle:133,up:0,forward:1,direction:-1},
  {x:21,y:420,z:560,angle:135,up:.72,forward:-.52,direction:1},
];
const ease=t=>.5-.5*Math.cos(Math.PI*Math.max(0,Math.min(1,t)));

function pct(values,q) {
  const s=[...values].sort((a,b)=>a-b);
  return s.length?s[Math.min(s.length-1,Math.floor(q*(s.length-1)))]:0;
}

function runOrbit({seat=seats[1],radius=55,hz=.5,rateFn=()=>60,noise=.39,jitter=11,mixed=false,dropAt=null,spikeAt=null,gentle=true,restoreAt=null,duration=null}) {
  const config={...baseConfig,angle:seat.angle,gentle};
  const start=1400;
  const total=duration??3000/hz;
  const angular=seat.direction*2*Math.PI*hz/1000;
  const point=t=>{
    const phase=angular*Math.max(0,t-start);
    const dist=radius*Math.min(1,Math.max(0,(t-start+750)/750));
    const across=dist*Math.cos(phase);
    return [seat.x+dist*Math.sin(phase),seat.y+seat.up*across,seat.z+seat.forward*across];
  };
  let filter=presentationEye();
  let now=0,ci=0,capTime=0,arrival=88,restored=false;
  let prior=null,prevRate=null,prevAcc=null;
  let stalls=0,rushes=0,minX=Infinity,maxX=-Infinity,minD=Infinity,maxD=-Infinity;
  let s=0,c=0,x=0,ss=0,sc=0,cc=0,xs=0,xc=0,count=0;
  const imp=[],jerk=[];
  const displayPattern=mixed?[1000/120,1000/80,1000/120,1000/120,1000/80]:[1000/120];
  let fi=0;
  while(now<start+total) {
    const dt=displayPattern[fi%displayPattern.length];
    now+=dt;
    fi++;
    while(arrival<=now) {
      if(!dropAt || !dropAt(capTime,ci)) {
        const raw=point(capTime).map((v,i)=>v+noise*(.69*Math.sin(ci*(1.19+.31*i)+i)+.41*Math.cos(ci*.796-.6*i)+.16*Math.sin(ci*.117)));
        if(spikeAt && spikeAt(capTime,ci)) raw[0]+=19;
        filter.receive({x:raw[0],y:raw[1]-config.eyeY,z:raw[2]-config.eyeZ,time:capTime,valid:true,world:true},arrival,config);
      }
      ci++;
      const rate=rateFn(capTime,ci);
      capTime+=1000/rate;
      const delay=88+jitter*(.59*Math.sin(ci*.47)+.4*Math.cos(ci*1.72)+.25*Math.sin(ci*2.74));
      arrival=Math.max(arrival+.4,capTime+delay);
    }
    if(restoreAt!==null && !restored && now>=restoreAt) {
      const next=presentationEye();
      next.restore(JSON.parse(JSON.stringify(filter.capture())));
      filter=next;
      restored=true;
    }
    const visible=now+12;
    const {eye}=filter.sample(visible,dt,config);
    if(now<start+550) continue;
    const cur=[eye.x,eye.y,eye.z];
    if(prior) {
      const rateVec=cur.map((v,i)=>(v-prior[i])/dt);
      const before=point(visible-dt);
      const refRate=Math.hypot(...point(visible).map((v,i)=>v-before[i]))/dt;
      if(prevRate && refRate>1e-9) {
        const frac=Math.hypot(...rateVec)/refRate;
        if(frac<.12) stalls++;
        if(frac>1.4) rushes++;
        const acc=rateVec.map((v,i)=>(v-prevRate[i])/refRate);
        imp.push(Math.hypot(...acc));
        if(prevAcc) jerk.push(Math.hypot(...acc.map((v,i)=>v-prevAcc[i])));
        prevAcc=acc;
      }
      prevRate=rateVec;
    }
    minX=Math.min(minX,eye.x);
    maxX=Math.max(maxX,eye.x);
    const dProj=seat.up*(eye.y-seat.y)+seat.forward*(eye.z-seat.z);
    minD=Math.min(minD,dProj);
    maxD=Math.max(maxD,dProj);
    const phase=angular*(visible-start);
    const sine=Math.sin(phase),cosine=Math.cos(phase),shift=eye.x-seat.x;
    s+=sine;c+=cosine;x+=shift;ss+=sine*sine;sc+=sine*cosine;cc+=cosine*cosine;xs+=shift*sine;xc+=shift*cosine;
    count++;
    prior=cur;
  }
  ss-=s*s/count;sc-=s*c/count;cc-=c*c/count;xs-=x*s/count;xc-=x*c/count;
  const phaseLag=Math.atan2(sc*xs-ss*xc,cc*xs-sc*xc)/angular;
  const dNorm=Math.hypot(seat.up,seat.forward);
  return {
    stalls,rushes,
    imp95:pct(imp,.95),imp99:pct(imp,.99),impMax:Math.max(...imp),
    jerk95:pct(jerk,.95),
    reachX:(maxX-minX)/(2*radius),
    reachD:(maxD-minD)/(2*radius*dNorm*dNorm),
    phaseLag,
  };
}

test('Gentle 60 Hz mixed-cadence circular motion suppresses jitter and phase-clipping impulses without adding lag or damping gain',()=>{
  for(const seat of seats) {
    const mixed=runOrbit({seat,radius:55,hz:.5,rateFn:()=>60,noise:.39,jitter:11,mixed:true});
    const steady=runOrbit({seat,radius:55,hz:.5,rateFn:()=>60,noise:.39,jitter:11,mixed:false});
    assert.equal(mixed.stalls,0,JSON.stringify(mixed));
    assert.equal(mixed.rushes,0,JSON.stringify(mixed));
    assert.ok(mixed.imp95<.085 && mixed.imp99<.11 && mixed.jerk95<.075,JSON.stringify(mixed));
    assert.ok(steady.imp95<.07 && steady.jerk95<.06,JSON.stringify(steady));
    assert.ok(mixed.reachX>.71 && mixed.reachD>.66,JSON.stringify(mixed));
    assert.ok(steady.phaseLag<129.5 && mixed.phaseLag<129.5,JSON.stringify({steady,mixed}));
  }
});

test('Neighbor: gentle rest noise stays quiet and clean 120 Hz circle preserves full gentle gain',()=>{
  const seat=seats[0];
  const config={...baseConfig,angle:seat.angle,gentle:true};
  const filter=presentationEye();
  const dt=1000/120;
  let ci=0,maxRest=0;
  for(let i=0;i<360;i++) {
    const now=i*dt;
    while(ci*(1000/60)+72<=now) {
      const t=ci*(1000/60);
      const n=.39*(.69*Math.sin(ci*1.19)+.41*Math.cos(ci*.796));
      filter.receive({x:seat.x+n,y:seat.y-260-n,z:seat.z-350+n,time:t,valid:true,world:true},now,config);
      ci++;
    }
    const {eye}=filter.sample(now+12,dt,config);
    if(now>1200) maxRest=Math.max(maxRest,Math.hypot(eye.x-seat.x,eye.y-seat.y,eye.z-seat.z));
  }
  assert.ok(maxRest<.26,'Rest noise drift '+maxRest);
  const clean=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>60,noise:0,jitter:0,mixed:false});
  assert.ok(clean.imp95<.04 && clean.reachX>.71 && clean.reachD>.66,JSON.stringify(clean));
});

test('Gentle 60->30 Hz and 30->60 Hz transitions stay phase-aligned without a cadence-switch step jump',()=>{
  const steady60=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>60,mixed:false});
  const steady30=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,mixed:false});
  assert.ok(Math.abs(steady60.phaseLag-steady30.phaseLag)<2.5,JSON.stringify({steady60,steady30}));
  const down=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:t=>t<3500?60:30,mixed:true});
  const up=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:t=>t<3500?30:60,mixed:false});
  assert.equal(down.stalls+down.rushes,0,JSON.stringify(down));
  assert.equal(up.stalls+up.rushes,0,JSON.stringify(up));
  assert.ok(down.impMax<.14 && down.imp95<.095 && down.jerk95<.075,JSON.stringify(down));
  assert.ok(up.impMax<.13 && up.imp95<.075 && up.jerk95<.05,JSON.stringify(up));
});

test('Neighbor: capture and restore preserve exact continuity across a 60->30 Hz transition',()=>{
  const plain=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:t=>t<3500?60:30,noise:0,jitter:0,mixed:true});
  const restored=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:t=>t<3500?60:30,noise:0,jitter:0,mixed:true,restoreAt:3560});
  assert.deepEqual(restored,plain);
});

test('Gentle frame-loss gaps at 60 Hz and 30 Hz coast smoothly without stalling or teleporting on recovery',()=>{
  const drop60=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>60,dropAt:(_,i)=>i>=180 && i<182});
  const drop30a=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,dropAt:(_,i)=>i===100});
  const drop30b=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,dropAt:(_,i)=>i>=100 && i<102});
  assert.equal(drop60.stalls+drop60.rushes,0,JSON.stringify(drop60));
  assert.equal(drop30a.stalls+drop30a.rushes,0,JSON.stringify(drop30a));
  assert.equal(drop30b.stalls+drop30b.rushes,0,JSON.stringify(drop30b));
  assert.ok(drop60.impMax<.11,JSON.stringify(drop60));
  assert.ok(drop30a.impMax<.12,JSON.stringify(drop30a));
  assert.ok(drop30b.impMax<.28,JSON.stringify(drop30b));
});

test('Neighbor: occlusion past 145 ms still holds last pose and requires two agreeing poses to rejoin',()=>{
  const seat=seats[1];
  const config={...baseConfig,angle:seat.angle,gentle:true};
  const filter=presentationEye();
  const dt=1000/120;
  let held=null,accepted=0,prev=null,rejoined=false;
  for(let i=0;i<420;i++) {
    const now=i*dt;
    const lost=i>=200 && i<260;
    if(i%4===0 && !lost) {
      const t=now-63;
      const dx=i<200?36*ease((t-400)/450):-22;
      filter.receive({x:seat.x+dx,y:seat.y-260,z:seat.z-350,time:t,valid:true,world:true},now,config);
      if(i>=260) accepted++;
    }
    const pose=filter.sample(now,dt,config);
    if(i===235) held=pose.eye;
    if(i>=235 && accepted<2) assert.equal(pose.fresh,false);
    if(i===260) assert.deepEqual(pose.eye,held);
    if(accepted>=2) {
      rejoined=true;
      assert.equal(pose.fresh,true);
      assert.ok(Math.abs(pose.eye.x-prev.x)<2.6);
    }
    prev=pose.eye;
  }
  assert.equal(rejoined,true);
});

test('Gentle 30 Hz circular motion avoids chord-lag kinks and straight stops keep overshoot and recoil low',()=>{
  const c30=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,noise:.39,jitter:11,mixed:false});
  const clean27=runOrbit({seat:seats[1],radius:27,hz:.39,rateFn:()=>30,noise:0,jitter:0,mixed:false});
  assert.ok(c30.imp95<.088 && c30.jerk95<.065,JSON.stringify(c30));
  assert.ok(clean27.impMax<.045 && clean27.imp95<.02,JSON.stringify(clean27));
  let maxOver=0,maxRecoil=0;
  for(const rate of [60,30]) for(const axis of ['x','y','z']) for(const [dist,dur] of [[24,335],[48,400]]) {
    const seat=seats[0];
    const config={...baseConfig,angle:seat.angle,gentle:true};
    const filter=presentationEye();
    const dt=1000/120,per=1000/rate,lag=rate===30?85:72;
    let ci=0;
    const out=[];
    for(let i=0;i<420;i++) {
      const now=i*dt;
      while(ci*per+lag<=now) {
        const t=ci*per;
        const s={x:seat.x,y:seat.y-260,z:seat.z-350,time:t,valid:true,world:true};
        s[axis]+=dist*(ease((t-750)/dur)-ease((t-2050)/dur));
        filter.receive(s,now,config);
        ci++;
      }
      out.push({now:now+12,p:filter.sample(now+12,dt,config).eye[axis]-seat[axis]});
    }
    const held=out.find(o=>o.now>=1950).p;
    const peak=Math.max(...out.filter(o=>o.now>=750 && o.now<2000).map(o=>o.p));
    const minHold=Math.min(...out.filter(o=>o.now>=750+dur+140 && o.now<2000).map(o=>o.p));
    maxOver=Math.max(maxOver,peak-held);
    maxRecoil=Math.max(maxRecoil,held-minHold);
  }
  assert.ok(maxOver<.12 && maxRecoil<.25,JSON.stringify({maxOver,maxRecoil}));
});

test('Neighbor: single stray 19 mm outlier during a gentle circle is clamped without derailing reach',()=>{
  const plain=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,noise:0,jitter:0});
  const spiked=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,noise:0,jitter:0,spikeAt:(_,i)=>i===105});
  assert.ok(spiked.impMax<1.2 && Math.abs(spiked.reachX-plain.reachX)<.05,JSON.stringify({plain,spiked}));
  const seat=seats[0];
  const config={...baseConfig,angle:seat.angle,gentle:true};
  const filter=presentationEye();
  const dt=1000/120;
  let ci=0,maxRestSpike=0;
  for(let i=0;i<300;i++) {
    const now=i*dt;
    while(ci*(1000/30)+63<=now) {
      const t=ci*(1000/30);
      filter.receive({x:seat.x+(ci===55?19:0),y:seat.y-260,z:seat.z-350,time:t,valid:true,world:true},now,config);
      ci++;
    }
    const {eye}=filter.sample(now,dt,config);
    if(now>1400) maxRestSpike=Math.max(maxRestSpike,Math.abs(eye.x-seat.x));
  }
  assert.ok(maxRestSpike<.4,'Rest spike '+maxRestSpike);
});

test('Measured mixed-cadence circular motion cuts cadence-oscillation jerk without losing 1:1 gain or low latency',()=>{
  const m60=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>60,noise:.39,jitter:11,mixed:true,gentle:false});
  const m30=runOrbit({seat:seats[1],radius:55,hz:.5,rateFn:()=>30,noise:.39,jitter:11,mixed:true,gentle:false});
  assert.ok(m60.imp95<.645 && m60.jerk95<.78,JSON.stringify(m60));
  assert.ok(m30.imp95<.76 && m30.jerk95<1.18,JSON.stringify(m30));
  assert.ok(m60.reachX>=1 && m60.reachD>=1 && m60.phaseLag<18,JSON.stringify(m60));
});

test('Neighbor: measured straight ramp lands 1:1 on the head without steady-state attenuation',()=>{
  const seat=seats[0];
  const config={...baseConfig,angle:seat.angle,gentle:false};
  const filter=presentationEye();
  const dt=1000/120;
  let ci=0,end=0;
  for(let i=0;i<510;i++) {
    const now=i*dt;
    while(ci*(1000/60)+48<=now) {
      const t=ci*(1000/60);
      const dx=48*Math.max(0,Math.min(1,(t-1500)/192));
      filter.receive({x:seat.x+dx,y:seat.y-260,z:seat.z-350,time:t,valid:true,world:true},now,config);
      ci++;
    }
    end=filter.sample(now,dt,config).eye.x-seat.x;
  }
  assert.ok(Math.abs(end-48)<.02,'Measured end '+end);
});
