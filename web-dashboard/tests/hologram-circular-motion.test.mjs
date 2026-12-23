import assert from 'node:assert/strict';
import test from 'node:test';
import {presentationEye} from '../../ios-app/Renderer/presentation-eye.js';

const seats=[
  {x:0,y:330,z:440,angle:125,up:.72,forward:0,direction:1},
  {x:-44,y:400,z:450,angle:133,up:0,forward:1,direction:-1},
  {x:21,y:420,z:560,angle:135,up:.72,forward:-.52,direction:1},
];

function circle(seat,radius,hz,rate,noise,jitter,restore) {
  const config={mode:'duo',auto:true,tabletop:true,eyeX:0,eyeY:260,eyeZ:350,angle:seat.angle,gentle:true};
  const step=1000/120;
  const period=1000/rate;
  const start=1400;
  const angular=seat.direction*2*Math.PI*hz/1000;
  const duration=3000/hz;
  function position(time) {
    const phase=angular*Math.max(0,time-start);
    const distance=radius*Math.min(1,Math.max(0,(time-start+750)/750));
    const across=distance*Math.cos(phase);
    return [seat.x+distance*Math.sin(phase),seat.y+seat.up*across,seat.z+seat.forward*across];
  }
  let filter=presentationEye();
  let index=0,arrival=88,prior,velocity,restored=false;
  let stalls=0,rushes=0,min=Infinity,max=-Infinity;
  let s=0,c=0,x=0,ss=0,sc=0,cc=0,xs=0,xc=0,count=0;
  const changes=[];
  for(let frame=0;frame*step<start+duration;frame++){
    const now=frame*step;
    while(arrival<=now) {
      const time=index*period;
      const [x,y,z]=position(time).map((v,i)=>v+noise*(.69*Math.sin(index*(1.19+.31*i)+i)+.41*Math.cos(index*.796-.6*i)+.16*Math.sin(index*.117)));
      filter.receive({x,y:y-config.eyeY,z:z-config.eyeZ,time,valid:true,world:true},arrival,config);
      index++;
      const delay=88+jitter*(.59*Math.sin(index*.47)+.4*Math.cos(index*1.72)+.25*Math.sin(index*2.74));
      arrival=Math.max(arrival+.4,index*period+delay);
    }
    if(restore && !restored && now>start+duration*.55){
      const next=presentationEye();
      next.restore(filter.capture());
      filter=next;
      restored=true;
    }
    const visible=now+12;
    const {eye}=filter.sample(visible,step,config);
    if(now<start+550) continue;
    const current=[eye.x,eye.y,eye.z];
    if(prior) {
      const movement=current.map((v,i)=>v-prior[i]);
      if(velocity) {
        const before=position(visible-step);
        const norm=Math.hypot(...position(visible).map((v,i)=>v-before[i]));
        const fraction=Math.hypot(...movement)/norm;
        if(fraction<.12) stalls++;
        if(fraction>1.4) rushes++;
        changes.push(Math.hypot(...movement.map((v,i)=>v-velocity[i]))/norm);
      }
      velocity=movement;
    }
    min=Math.min(min,eye.x);
    max=Math.max(max,eye.x);
    const phase=angular*(visible-start);
    const sine=Math.sin(phase), cosine=Math.cos(phase),shift=eye.x-seat.x;
    s+=sine;
    c+=cosine;
    x+=shift;
    ss+=sine*sine;
    sc+=sine*cosine;
    cc+=cosine*cosine;
    xs+=shift*sine;
    xc+=shift*cosine;
    count++;
    prior=current;
  }
  ss-=s*s/count;
  sc-=s*c/count;
  cc-=c*c/count;
  xs-=x*s/count;
  xc-=x*c/count;
  const phaseLag=Math.atan2(sc*xs-ss*xc,cc*xs-sc*xc)/angular;
  changes.sort((a,b)=>a-b);
  return {radius,hz,rate,seat,stalls,rushes,samples:changes.length,p99:changes[Math.floor(.99*(changes.length-1))],
    reach:(max-min)/(2*radius),phaseLag};
}

for(const rate of [30,60]) {
  test('A circular lean at '+rate+' Hz crosses each axis without halting, snapping or flattening the view',()=>{
    for(const seat of seats) for(const [radius,hz] of [[27,.39],[55,.5]]) {
      const sample=circle(seat,radius,hz,rate,.39,11,false);
      const reason=JSON.stringify(sample);
      assert.equal(sample.stalls,0,reason);
      assert.equal(sample.rushes,0,reason);
      assert.ok(sample.p99<.3 && sample.reach>.58 && sample.reach<.95,reason);
      assert.ok(sample.phaseLag>50 && sample.phaseLag<185,reason);
    }
  });

  test('Small circles at '+rate+' Hz keep moving through a quiet axis without amplifying noise',()=>{
    for(const seat of seats) {
      const sample=circle(seat,11,.28,rate,.39,11,false);
      const reason=JSON.stringify(sample);
      assert.ok(sample.stalls/sample.samples<.005 && sample.rushes===0,reason);
      assert.ok(sample.p99<.3 && sample.reach>.18 && sample.reach<.48,reason);
    }
  });

  test('The smooth path is continuous through scene transfer at '+rate+' Hz',()=>{
    const uninterrupted=circle(seats[1],55,.5,rate,0,0,false);
    assert.equal(uninterrupted.stalls,0,JSON.stringify(uninterrupted));
    assert.equal(uninterrupted.rushes,0,JSON.stringify(uninterrupted));
    assert.deepEqual(circle(seats[1],55,.5,rate,0,0,true),uninterrupted);
  });
}

test('A continuing circle has no catch-up pulse with alternating lateral and depth motion',()=>{
  for(const rate of [30,60]) {
    const trials=[];
    for (const seat of seats) for (const [radius,hz] of [[24,.4],[32,.435],[40,.54],[51,.455],[65,.47]]) {
      const sample=circle(seat,radius,hz,rate,.39,11,false);
      assert.equal(sample.stalls+sample.rushes,0,JSON.stringify(sample));
      assert.ok(sample.reach>.58 && sample.reach<.95 && sample.phaseLag<155,JSON.stringify(sample));
      trials.push(sample.p99);
    }
    const mean=trials.reduce((sum,v)=>sum+v,0)/trials.length;
    assert.ok(mean<.18,rate+' Hz, mean p99 change '+mean);
  }
});
