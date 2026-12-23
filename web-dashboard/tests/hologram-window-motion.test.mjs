import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { createProjection, defaults } from '../hologram/projection.js';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import { windowEye } from '../hologram/window-eye.js';
import { viewer } from './fixtures/hologram-viewer.mjs';

const config = {...defaults,mode:'duo',angle:125.09,auto:true,tabletop:true,gentle:true,viewResponse:'window'};
const panel = {width:669,height:951,bufferWidth:1878,bufferHeight:2670};
const rest = {x:-18,y:400,z:382};
const ease = t => t<=0 ? 0 : t>=1 ? 1 : .5-.5*Math.cos(t*Math.PI);
const extent = a => Math.max(...a)-Math.min(...a);
const differences = a => a.slice(1).map((v,i) => v-a[i]);
const peak = a => Math.max(...a.map(Math.abs));
const rms = a => Math.sqrt(a.reduce((s,v) => s+v*v,0)/a.length);

function replay(hz, motion, options={}) {
  const {seat=rest,screen=120,seconds=6,settings=config,duplicateAt,missing,rate} = options;
  const observer = presentationEye();
  const rows = [];
  const dt = 1000/screen;
  let time=0, n=0, copy;
  for (let i=0; i<seconds*screen; i++) {
    const now=i*dt;
    while (true) {
      const camera = rate?.(time) ?? hz;
      const latency = camera>45 ? 74+6*Math.sin(n*1.25)+4*Math.sin(n*.48) : 89+10*Math.sin(n*1.25)+3*Math.sin(n*.48);
      if (time+latency>now) break;
      const [x,y,z] = motion(time,n);
      const sample={x:seat.x-settings.eyeX+x,y:seat.y-settings.eyeY+y,z:seat.z-settings.eyeZ+z,
        time,world:true,valid:!missing?.(time,n)};
      observer.receive(sample,now,settings);
      copy?.receive(sample,now,settings);
      n++;
      time+=1000/camera;
    }
    const frame=observer.sample(now,dt,settings);
    if (copy) assert.deepEqual(copy.sample(now,dt,settings),frame);
    if (i===duplicateAt) {
      copy=presentationEye();
      copy.restore(JSON.parse(JSON.stringify(observer.capture())));
    }
    rows.push({...frame.eye,now,held:frame.held,valid:frame.valid,time:frame.time});
  }
  return rows;
}

const sight=viewer(config,rest);

function sweep(t,n,side=-1,noise=1) {
  const x=side*69*(ease((t-1200)/480)-ease((t-5190)/510));
  const y=-67*ease((t-1750)/520)+134*ease((t-2630)/950)-134*ease((t-3690)/880)+67*ease((t-4630)/560);
  return sight.offset(x+noise*(.6*Math.sin(n*1.78)+1.45*Math.sin(n*.5)),y+.4*noise*Math.cos(n*1.29),.5*noise*Math.sin(n*.51));
}

test('Turning upward on either side does not pull a fixed horizontal pose, including a 60 to 30 Hz rate change', () => {
  for(const hz of [30,60]) for (const side of [-1,1]) {
    const rate=t=>t>3180 && t<4130 ? 30 : hz;
    const exact=replay(hz,(t,n)=>sweep(t,n,side,0),{rate,duplicateAt:360});
    const fixed=exact.filter(p=>p.now>=2500 && p.now<=4550);
    const left=fixed.map(p=>p.x);
    assert.ok(extent(left)<.01,`Unwanted horizontal motion ${extent(left)}`);
    assert.ok((left[0]-rest.x)*side>15 && (left[0]-rest.x)*side<28);
    const moving=replay(hz,(t,n)=>sweep(t,n,side),{rate}).filter(p=>p.now>=2500 && p.now<=4550);
    const x=moving.map(p=>p.x), y=moving.map(p=>sight.read(p).climb);
    const acceleration=differences(differences(y));
    assert.ok(extent(x)<1.6,`Lateral noise ${extent(x)}`);
    assert.ok(extent(y)>32 && extent(y)<58,`Vertical travel ${extent(y)}`);
    assert.ok(peak(acceleration)<.12 && rms(differences(acceleration))<.025,`Reversal ${peak(acceleration)}`);
  }
});

function onGlass(eye) {
  const passes=createProjection().update({...panel,config,eye});
  const {growth=1}=eye;
  const mark=(x,y,z,i=0)=>new Vector3(x,y,z).project(passes[i].camera);
  const planted=(x,y,z,i)=>mark(x/growth,y/growth,z/growth,i);
  return {width:(mark(16,40,15).x-mark(6,40,15).x)*config.widthMm/2, height:planted(6,40,15).y*config.heightMm/4,
    foot:planted(21,0,36,1), floor:mark(21,0,36,1)};
}

test('Leaning toward the Duo grows the foreground by an eighth with less translation than the real distance, and floor contacts stay put in the grown world', () => {
  const lean=t=>sight.offset(0,0,-150*ease((t-1000)/730)+270*ease((t-2400)/1140)-120*ease((t-4200)/650));
  const moments=rows=>[.9,2.3,4.1,5.9].map(t=>onGlass(rows[Math.round(t*120)]));
  for(const hz of [30,60]) {
    const [base,near,far,back]=moments(replay(hz,lean));
    const [seated,closer,farther]=moments(replay(hz,lean,{settings:{...config,gentle:false}}));
    const sizes=[near,far].map(shown=>shown.width/base.width);
    assert.ok(sizes[0]>1.12 && sizes[0]<1.16 && sizes[1]>.88 && sizes[1]<.92,`A 150 mm lean and a 120 mm retreat showed ${sizes}`);
    assert.ok(Math.abs(near.floor.x/base.floor.x-1.12)<.002 && Math.abs(far.floor.x/base.floor.x-1.12**-.8)<.002,'the table grows with the world');
    for(const [shown,real] of [[near,closer],[far,farther]]) {
      assert.ok(Math.abs(shown.height-base.height)<.6*Math.abs(real.height-seated.height),`Vertical slide ${shown.height-base.height}`);
    }
    assert.ok(Math.abs(near.height-base.height)<3.5,`Vertical slide ${near.height-base.height}`);
    for(const frame of [near,far,back]) {
      assert.ok(Math.abs(frame.foot.x-base.foot.x)<1e-8);
      assert.ok(Math.abs(frame.foot.y-base.foot.y)<1e-8);
    }
    assert.ok(Math.abs(back.width/base.width-1)<.0012 && Math.abs(back.height-base.height)<.001);
  }
});

test('Full travel retains physical endpoints and smooths unevenly delivered samples without adding a second swing', () => {
  for (const hz of [30,60]) {
    const rows=replay(hz,t=>[0,68*ease((t-1020)/530),0],{settings:{...config,gentle:false}});
    const y=rows.filter(p=>p.now>940).map(p=>p.y);
    assert.ok(Math.abs(y.at(-1)-rest.y-68)<.01);
    assert.ok(peak(differences(differences(y)))<.35);
    assert.ok(Math.max(...y)-y.at(-1)<2.5);
    const half=rows.find(p=>p.y>=rest.y+34);
    assert.ok(half.now-1285<150,`Midpoint delay ${half.now-1285}`);
  }
});

test('One bad capture cannot move the window, and a deliberate step still reaches its destination', () => {
  const whole=sight.read({...rest,z:rest.z+28});
  for(const hz of [30,60]) for(const gentle of [true,false]) {
    const settings={...config,gentle};
    const rows=replay(hz,(t,n)=>[n===hz*2 ? 65 : 0,n===hz*2 ? -42 : 0,t>=3000 ? 28 : 0],{settings});
    for(const axis of ['x','y']) {
      const values=rows.filter(p=>p.now>1600 && p.now<2750).map(p=>p[axis]);
      assert.ok(extent(values)<1.5,`Bad frame ${axis} ${hz} ${extent(values)}`);
    }
    const {climb,lean}=sight.read(rows.at(-1));
    assert.ok(Math.abs(lean-(gentle ? .5 : 1)*whole.lean)<.01 && Math.abs(climb-(gentle ? .32 : 1)*whole.climb)<.01,`${lean} mm in and ${climb} mm up`);
    assert.ok(peak(differences(rows.filter(p=>p.now>2000).map(p=>p.z)))<3.6);
  }
});

test('The sightline coasts to a stop after a short, fast lean and recovers a held pose without a jump',()=>{
  for (const hz of [30,60]) {
    const settings={...config,gentle:false};
    const rows=replay(hz,t=>[-68*ease((t-1020)/330)+56*ease((t-2400)/400),0,0],
      {settings,missing:t=>t>=2220 && t<3160,duplicateAt:323});
    const x=rows.filter(p=>p.now>1000 && p.now<2170).map(p=>p.x);
    assert.ok(rest.x-68-Math.min(...x)<2.5,`Fast stop overshoot ${rest.x-68-Math.min(...x)}`);
    const gap=rows.filter(p=>p.now>2450 && p.now<3200);
    assert.ok(gap.every(p=>p.held));
    assert.ok(gap.filter(p=>p.now>2650).every(p=>!p.valid));
    assert.ok(extent(gap.map(p=>p.x))<1e-7);
    assert.ok(peak(differences(rows.filter(p=>p.now>3100).map(p=>p.x)))<3.2);
    assert.ok(Math.abs(rows.at(-1).x-(rest.x-12))<1e-6);
  }
});

test('Switching to hand control and recalibrating preserve the previous seat until the new measurement settles',()=>{
  const p=presentationEye();
  for(let n=0;n<100;n++) {
    const time=n*1000/60;
    p.receive({time,x:rest.x,y:140,z:32,valid:true},time+75,config);
    p.sample(time+75,1000/60,config);
  }
  assert.deepEqual(p.reference(config),rest);
  assert.deepEqual(p.manual(config),rest);
  assert.deepEqual(p.reference(config),rest);
  p.reset(config);
  assert.deepEqual(p.reference(config),rest);
  for(let n=0;n<75;n++) {
    const time=2000+n*1000/60;
    p.receive({time,x:24,y:85,z:-50,valid:true},time+75,config);
    const row=p.sample(time+75,1000/60,config);
    if(!n) {
      assert.deepEqual(row.eye,rest);
      assert.deepEqual(p.reference(config),rest);
    }
  }
  assert.deepEqual(p.reference(config),{x:24,y:345,z:300});
});

test('Flat webcam tracking uses the measured display center at 60 Hz with no artificial vertical shift on a lean',()=>{
  const settings={...config,mode:'flat',window:true,eyeY:0,eyeZ:550,widthMm:290.53,heightMm:188.93};
  const seat={x:0,y:0,z:550};
  const rows=replay(30,t=>[-68*ease((t-900)/380),0,-135*ease((t-1600)/480)],{seat,screen:60,settings});
  assert.ok(rows.at(-1).x<-29 && rows.at(-1).x>-36);
  assert.ok(rows.at(-1).z<361 && rows.at(-1).z>342);
  assert.ok(rows.every(p=>p.y===0));
});

test('A rejected jump in a moving sequence does not start another registration or pause the turn',()=>{
  for(const hz of [30,60]) {
    const settings={...config,gentle:false};
    const move=t=>-86*ease((t-1500)/900);
    const clean=replay(hz,t=>[move(t),0,0],{settings});
    const rough=replay(hz,(t,n)=>[move(t),n===2*hz?70:0,0],{settings,duplicateAt:253});
    const difference=rough.map((v,n)=>Math.abs(v.x-clean[n].x));
    assert.ok(Math.max(...difference)<2,`Rejected jump interrupted turn by ${Math.max(...difference)}`);
    assert.deepEqual(rough.map(v=>v.y),clean.map(v=>v.y));
    assert.ok(rough.every(v=>v.now<1000 || v.y===rest.y));
  }
});

const laptop={...config,mode:'flat',window:true,eyeY:0,eyeZ:550,widthMm:290.53,heightMm:188.93,headShare:.7};
const quickCircle=t=>{
  const grown=ease((t-900)/900), turn=2*Math.PI*(t-900)/1000;
  return [130*grown*Math.sin(turn),130*grown*Math.cos(turn),0];
};
const circling=(settings,seat,screen,extra=()=>[0,0,0])=>
  replay(30,(t,n)=>quickCircle(t).map((v,i)=>v+extra(t,n)[i]),{seat,screen,settings,seconds:7});

test('A big quick circle keeps moving, with no pause and no catching up',t=>{
  for(const [name,settings,seat,screen] of [['laptop',laptop,{x:0,y:0,z:550},60],['folded',config,rest,120],
    ['folded full travel',{...config,gentle:false},rest,120]]) {
    const rows=circling(settings,seat,screen).filter(p=>p.now>2300);
    const steps=rows.slice(1).map((p,i)=>Math.hypot(p.x-rows[i].x,p.y-rows[i].y,p.z-rows[i].z));
    const usual=steps.slice().sort((a,b)=>a-b)[steps.length>>1];
    const slowest=Math.min(...steps)/usual, fastest=Math.max(...steps)/usual;
    t.diagnostic(name+' slowest '+slowest.toFixed(2)+' fastest '+fastest.toFixed(2));
    assert.ok(rows.every(p=>!p.held),name+' lost a face that never left');
    assert.ok(slowest>.5 && fastest<1.6,name+' paused and caught up: '+[slowest,fastest]);
  }
});

test('A face that shows up elsewhere during a quick circle is still refused',()=>{
  for(const [settings,seat,screen] of [[laptop,{x:0,y:0,z:550},60],[{...config,gentle:false},rest,120]]) {
    const clean=circling(settings,seat,screen);
    for(const away of [[90,0,0],[-60,60,0],[0,0,-120]]) {
      const rough=circling(settings,seat,screen,(t,n)=>n===105 ? away : [0,0,0]);
      const pulled=Math.max(...rough.map((p,i)=>Math.hypot(p.x-clean[i].x,p.y-clean[i].y,p.z-clean[i].z)));
      assert.ok(pulled<20,'A stray face '+away+' pulled the view '+pulled+' mm');
    }
  }
});

test('No loss event, late or new, cancels a valid capture',()=>{
  const observer=presentationEye(), alone=presentationEye();
  for(const t of [600,617,633,650]) for(const eye of [observer,alone]) eye.receive({time:t,x:3,y:15,z:27,valid:true},t+74,config);
  observer.receive({time:617,valid:false},726,config);
  const reading=observer.sample(732,8,config);
  assert.equal(reading.valid,true);
  assert.equal(reading.time,650);
  assert.deepEqual(reading,alone.sample(732,8,config));
  observer.receive({time:666,valid:false},740,config);
  assert.deepEqual(observer.sample(742,10,config),alone.sample(742,10,config));
  assert.equal(observer.sample(1071,10,config).valid,false);
});

test('A recentred Mac view stands the same at its new seat, whatever lean it showed before',()=>{
  const settings={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.93};
  const poses=30, interval=1000/poses;
  const standing=(...leans)=>{
    const observer=windowEye();
    let now=0, frame;
    for(const lean of leans) {
      observer.reset();
      for(let i=0;i<poses;i++) {
        now+=interval;
        observer.receive({x:0,y:0,z:lean*Math.min(i/18,1),time:now-12,valid:true},now,settings);
      }
      frame=observer.sample(now,poses*interval,settings);
    }
    return frame.eye;
  };
  for(const before of [-140,-3,3,140]) {
    assert.deepEqual(standing(before,0),standing(0));
    assert.ok(Math.abs(standing(0,before).z-standing(0).z)>1);
  }
});
