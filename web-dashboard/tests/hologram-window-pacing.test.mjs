import assert from 'node:assert/strict';
import test from 'node:test';
import { defaults, seatBounds } from '../hologram/eye.js';
import { windowEye } from '../hologram/window-eye.js';
import { viewer } from './fixtures/hologram-viewer.mjs';

const laptop={hz:60,delay:87,share:.49,lean:1.5,steadied:.5,pixels:2560/290.53,config:{...defaults,window:true,auto:true,eyeY:0,eyeZ:550}};
const displays=[
  laptop,
  {...laptop,share:.3675,config:{...laptop.config,headShare:.3675}},
  {hz:120,delay:46,share:.256,lean:.5,steadied:0,pixels:1878/110.93,config:{...defaults,mode:'duo',auto:true,viewResponse:'window',headShare:.256}},
  {hz:120,delay:46,share:.55,lean:.5,steadied:0,pixels:1878/110.93,config:{...defaults,mode:'duo',auto:true,viewResponse:'window',headShare:.55}},
  {hz:120,delay:32,share:.32,lean:.5,steadied:0,pixels:1878/110.93,config:{...defaults,mode:'duo',auto:true,viewResponse:'window'}},
];
const mean=a=>a.reduce((sum,x)=>sum+x,0)/a.length;
const rms=a=>Math.sqrt(mean(a.map(x=>x*x)));
const clamp=x=>Math.max(0,Math.min(1,x));
const ease=x=>.5-.5*Math.cos(Math.PI*clamp(x));
const circle=(radius,hz)=>time=>{
  const angle=2*Math.PI*hz*(Math.min(4200,time)-600)/1000;
  const r=radius*ease(time/600);
  return [r*Math.cos(angle),r*Math.sin(angle),0];
};
const traverse=t=>-ease((t-780)/650)+2*ease((t-1700)/1080)-ease((t-3380)/640);
const paths={
  slow:circle(32,.3),
  fast:circle(52,.82),
  turn:t=>[-60*ease(t/560),-50*ease((t-610)/520)+100*ease((t-1130)/720)
    -100*ease((t-1850)/720)+100*ease((t-2570)/720)-100*ease((t-3290)/720),0],
  stop:t=>[-60*ease(t/560),Math.min(48,Math.max(-48,(t-1560)*.2))-96*clamp((t-2700)/480),0],
  side:t=>[72*traverse(t),0,0],
  lean:t=>[0,0,90*traverse(t)],
  rest:()=>[0,0,0],
};

function replay({hz,delay,config},path,phase,{noise=0,stress=false,jitter,calibrated=false,leadMs,device=false}={}) {
  const tracker=windowEye(),dt=1000/hz,rows=[],sight=viewer(config);
  const uniform=jitter!==undefined;
  let previous=0,arrival=0,n=0,latest,home;
  for (let i=0;i<hz*(uniform ? 2 : 5.2);i++) {
    const now=(i+phase+.065*Math.sin(i*.39)+.03*Math.cos(i*.91))*dt;
    const dispatch=now-(leadMs??dt*(.8+.15*Math.sin(i*.23)));
    for (;;) {
      const capture=n*1000/29.96+(uniform ? 0 : .8*Math.sin(n*.8));
      const variation=uniform ? jitter*Math.sin(n*.7) : 6*Math.sin(n*.79)+3*Math.cos(n*1.43);
      const delivery=Math.max(arrival+.1,capture+delay+variation+(stress && n===53 ? 30 : 0));
      if (delivery>dispatch) break;
      if (!stress || n!==86) {
        const [x,y,z]=path(capture);
        latest=capture+(uniform ? 0 : .55*Math.sin(n*1.62));
        const amount=calibrated && n===0 ? 0 : noise;
        const head=[x+amount*.55*Math.sin(n*1.77),y+amount*.48*Math.cos(n*1.37),z+amount*.63*Math.sin(n*.78)];
        const [px,py,pz]=device ? head : sight.offset(...head);
        tracker.receive({time:latest,valid:true,world:true,x:px,y:py,z:pz},delivery,config);
        home??=device ? head : sight.measure(px,py,pz);
        arrival=delivery;
      }
      n++;
    }
    const pose=tracker.sample(now,now-previous,config);
    previous=now;
    if (now<950) continue;
    assert.ok(pose.valid && pose.fresh && !pose.held);
    assert.equal(pose.time,latest);
    const shift=[pose.eye.x-config.eyeX,pose.eye.y-config.eyeY,pose.eye.z-config.eyeZ];
    rows.push([now,...(device ? shift : sight.measure(...shift))]);
  }
  return Object.assign(rows,{home});
}

function onGlass({config},rows) {
  const {reach}=viewer(config), half=config.widthMm*.45;
  return [-60,60].flatMap(height=>rows.map(([,side,climb,lean])=>{
    const scale=(reach+lean)/(reach+lean-height), seated=reach/(reach-height);
    return Math.hypot(side*(1-scale)+half*(scale-seated),climb*(1-scale));
  }));
}

function differences(rows,dt) {
  return rows.slice(1).map(([t,x,y,z],i)=>{
    const [s,a,b,c]=rows[i], scale=dt/(t-s);
    return [(s+t)/2,(x-a)*scale,(y-b)*scale,(z-c)*scale];
  });
}

function lag(rows,path,axis) {
  function error(ms) {
    let cross=0,power=0;
    for (const row of rows) {
      const expected=path(row[0]-ms)[axis-1];
      cross+=row[axis]*expected;
      power+=expected*expected;
    }
    return -cross*cross/power;
  }
  let low=0,high=250;
  for (let i=0;i<15;i++) {
    const a=(2*low+high)/3,b=(low+2*high)/3;
    if (error(a)<error(b)) high=b;
    else low=a;
  }
  return (high+low)/2;
}

const magnitudes=rows=>rows.map(([,x,y,z])=>Math.hypot(x,y,z));
function metrics(display,name,phase,stress) {
  const path=paths[name],dt=1000/display.hz;
  const clean=replay(display,path,phase,{stress});
  const noisy=replay(display,path,phase,{stress,noise:1});
  const moving=noisy.filter(r=>r[0]<4200);
  const steps=differences(moving,dt),changes=differences(steps,dt);
  const residual=noisy.map((row,i)=>row.map((v,k)=>k ? v-clean[i][k] : v));
  const bias=[1,2,3].map(axis=>mean(residual.map(r=>r[axis])));
  const shake=residual.map(([,x,y,z])=>Math.hypot(x-bias[0],y-bias[1],z-bias[2]));
  const out={
    shakeMm:rms(shake.slice(0,moving.length)),
    settledShakeMm:rms(shake.slice(-display.hz/2)),
    stepChangeMm:rms(magnitudes(changes)),
    jerkMm:rms(magnitudes(differences(changes,dt))),
  };
  if (name==='rest') return {...out,driftMm:rms(moving.map(([,side,climb])=>Math.hypot(side,climb))),glassMm:rms(onGlass(display,moving))};
  const axis=name==='lean' ? 3 : name==='side' ? 1 : 2;
  const travel=clean.slice(0,moving.length).map(r=>r[axis]);
  out.travelMm=Math.max(...travel)-Math.min(...travel);
  out.lagMs=lag(moving,path,axis);
  if (name==='stop') out.overMm=Math.max(...travel)-clean.find(r=>r[0]>2500)[axis];
  if (name==='turn' || name==='stop') out.lateralMm=rms(residual.map(r=>r[1]-bias[0]));
  if (name==='slow' || name==='fast') {
    const speeds=magnitudes(steps),average=mean(speeds);
    out.speedCv=rms(speeds.map(v=>v/average-1));
  }
  return out;
}

for (const display of displays) {
  const {hz,delay}=display;
  const clock=hz+' Hz'+(display.config.headShare ? ' with calibrated lean' : '');
  for (const speed of [.04,.16]) for (const jitter of [0,7]) {
    test('29.96 Hz glide at '+speed*1000+' mm/s, '+jitter+' ms delivery jitter on '+clock,t=>{
      const errors=[],lags=[];
      for (const phase of [0,.25,.5,.75]) {
        const rows=replay(display,time=>[0,(time-600)*speed,0],phase,{jitter});
        for (const [,,v] of differences(rows,1)) errors.push(v/speed-1);
        for (const [now,,y] of rows) lags.push(now-600-y/speed);
      }
      t.diagnostic(JSON.stringify({hz,speed,jitter,speedRms:rms(errors),lagMs:mean(lags)}));
      assert.ok(rms(errors)<.05,'RMS speed error '+rms(errors));
      assert.ok(lags.every(ms=>ms>delay && ms<delay+90));
    });
  }
  for (const [axis,channel] of ['sideways','vertical','approach'].entries()) {
    test('Gentle keeps pace across the seated position during a steady '+channel+' pass on '+clock,t=>{
      const settings={...display,config:{...display.config,gentle:true}};
      for (const speed of [.16,.36,-.24]) {
        const radius=48;
        const path=time=>{
          const center=1330,half=radius/Math.abs(speed);
          const value=time<center-half ? -Math.sign(speed)*radius*ease(time/650)
            : Math.min(radius,Math.max(-radius,(time-center)*speed));
          return [0,1,2].map(k=>k===axis ? value : 0);
        };
        const trials=[];
        for (const phase of [0,.25,.5,.75]) {
          const rows=replay(settings,path,phase,{jitter:0});
          const crossing=rows.findIndex(row=>row[axis+1]*speed>0);
          assert.ok(crossing>0);
          const midpoint=rows[crossing][0];
          const segment=rows.filter(row=>Math.abs(row[0]-midpoint)<24/Math.abs(speed));
          const rates=differences(segment,1).map(row=>row[axis+1]/speed);
          const first=Math.min(...rates),last=Math.max(...rates);
          trials.push({speed,phase,first,last,ratio:first/last,latency:midpoint-1330});
          assert.ok(rates.length>=6 && first>0 && first/last>.70,JSON.stringify(trials.at(-1)));
          assert.ok(midpoint-1330<165);
        }
        t.diagnostic(JSON.stringify({hz,channel,speed,worst:Math.min(...trials.map(r=>r.ratio))}));
      }
    });
  }
  test('A registered seat stays still when noisy readings follow initial calibration at '+clock,()=>{
    const settings={...display,config:{...display.config,gentle:true}};
    for (const stress of [false,true]) for(const phase of [0,.2,.4,.6,.8]) {
      const readings=replay(settings,paths.rest,phase,{noise:1,stress,calibrated:true});
      const across=rms(readings.map(([,side,climb])=>Math.hypot(side,climb)));
      assert.ok(across<.06,'Still eye drift '+across+' mm RMS');
      const picture=rms(onGlass(settings,readings));
      assert.ok(picture<.02,'The picture of a still seat drifted '+picture+' mm RMS');
    }
  });
  for (const gentle of [false,true]) for (const stress of [false,true]) {
    const label=clock+' '+(gentle ? 'gentle' : 'full')+(stress ? ' with a late and a lost frame' : ' with continuous capture');
    test('29.96 Hz motion and rest on '+label,t=>{
      const settings={...display,config:{...display.config,gentle}};
      for (const name of Object.keys(paths)) {
        const trials=[0,.2,.4,.6,.8].map(phase=>metrics(settings,name,phase,stress));
        const result=Object.fromEntries(Object.keys(trials[0]).map(k=>[k,mean(trials.map(row=>row[k]))]));
        t.diagnostic(JSON.stringify({hz,gentle,stress,name,...result}));
        for (const row of trials) {
          assert.ok(Object.values(row).every(Number.isFinite));
          assert.ok(row.settledShakeMm<1 && row.shakeMm<2);
          if (name==='rest') assert.ok(row.driftMm<1);
          else assert.ok(row.lagMs>delay && row.lagMs<150 && row.travelMm>10);
          if (name==='stop') assert.ok(row.overMm<6);
          if (name==='turn' || name==='stop') assert.ok(row.lateralMm<1);
          if (name==='slow' || name==='fast') assert.ok(row.speedCv<.5);
          if (gentle && name==='fast') assert.ok(row.speedCv<.16,`Circle speed varied by ${row.speedCv}`);
          if (gentle && name==='rest') {
            assert.ok(row.glassMm<.08,'The picture at rest moved '+row.glassMm+' mm RMS');
            assert.ok(Math.abs(row.driftMm-.48*(1-display.share))<.06);
          }
          if (gentle && name==='stop') assert.ok(row.overMm<2.2,`Stop overshoot ${row.overMm} mm`);
        }
      }
    });
  }
}

test('Serialized tracking without prediction fields still follows the next capture and expires',()=>{
  const tracker=windowEye(),restored=windowEye(),{config}=displays[0];
  function receive(eye,n) {
    eye.receive({time:n*32,x:n*4,y:0,z:0,valid:true,world:true},n*32+87,config);
  }
  for (let n=0;n<12;n++) {
    receive(tracker,n);
    tracker.sample(n*32+96,16,config);
    tracker.sample(n*32+112,16,config);
  }
  const saved=JSON.parse(JSON.stringify(tracker.capture()));
  for (const point of saved.points) {
    delete point.estimate;
    delete point.delay;
  }
  for (const channel of Object.values(saved.channels)) delete channel.glide;
  restored.restore(saved);
  for (let now=480;now<=960;now+=16) {
    if (now===496) for (const eye of [tracker,restored]) receive(eye,12);
    const pose=tracker.sample(now,16,config);
    assert.deepEqual(restored.sample(now,16,config),pose);
    if (now===496) assert.equal(pose.time,384);
    if (now===960) assert.ok(pose.held && !pose.valid && !pose.fresh);
  }
});

test('A saved Gentle session from before speed estimation resumes without an invalid viewpoint',()=>{
  const config={...displays[0].config,gentle:true};
  const previous=windowEye(),restored=windowEye();
  for(let n=0;n<20;n++) {
    previous.receive({time:32*n,x:0,y:0,z:0,valid:true},32*n+80,config);
    previous.sample(32*n+100,32,config);
  }
  const snapshot=JSON.parse(JSON.stringify(previous.capture()));
  for (const c of Object.values(snapshot.channels)) {
    delete c.recentSpeed;
    delete c.sustainedSpeed;
  }
  restored.restore(snapshot);
  for(let n=20;n<40;n++){
    for(const player of [previous,restored]) {
      player.receive({time:32*n,x:n-20,y:30*Math.sin((n-20)/4),z:2*(n-20),valid:true},32*n+80,config);
    }
    const v=restored.sample(32*n+100,32,config);
    assert.ok(Object.values(v.eye).every(Number.isFinite));
    assert.deepEqual(v,previous.sample(32*n+100,32,config));
  }
});

function steadyCapture({config,hz,delay},phase,start,end,path,device=false) {
  const tracker=windowEye(),sight=viewer(config);
  const dt=1000/hz;
  const rows=[];
  let capture=0;
  for(let frame=0;frame*dt<=end;frame++) {
    const now=(frame+phase)*dt;
    while(capture*1000/30+delay<=now) {
      const time=capture++*1000/30;
      const [x,y,z]=device ? path(time) : sight.offset(...path(time));
      tracker.receive({valid:true,world:true,time,x,y,z},time+delay,config);
    }
    const pose=tracker.sample(now,dt,config);
    if(now<start) continue;
    assert.ok(pose.valid && pose.fresh && !pose.held);
    const shift=[pose.eye.x-config.eyeX,pose.eye.y-config.eyeY,pose.eye.z-config.eyeZ];
    rows.push([now,...(device ? shift : sight.measure(...shift))]);
  }
  return rows;
}

function turningCircle(display,radius,speed,phase) {
  const cycle=1000*2*Math.PI/speed;
  const rows=steadyCapture(display,phase,2000,2000+2*cycle,time=>{
    const t=speed*time/1000;
    const reach=radius*ease(time/900);
    return [reach*Math.cos(t),reach*Math.sin(t),0];
  });
  const breathing=Math.max(...onGlass(display,rows.map(([now,,,lean])=>[now,0,0,lean])))*display.pixels;
  assert.ok(breathing<.3,'A circle at one distance moved the picture in and out by '+breathing+' pixels');
  const latency=mean(rows.map(([now,x,y])=>{
    const angle=speed*now/1000;
    return 1000*Math.atan2(x*Math.sin(angle)-y*Math.cos(angle),x*Math.cos(angle)+y*Math.sin(angle))/speed;
  }));
  const steps=magnitudes(differences(rows,1000/display.hz));
  const average=mean(steps);
  const travel=mean(magnitudes(rows))/radius;
  const variation=rms(steps.map(v=>v/average-1));
  return {variation,travel,latency};
}

function leanAndHold(display,from,to,seconds,phase) {
  const {delay}=display;
  const start=1530, stop=start+seconds*1000;
  const poses=steadyCapture(display,phase,start+delay,stop+2000,time=>
    [0,0,from*ease((time-300)/650)+(to-from)*ease((time-start)/(stop-start))]);
  const travel=poses.map(([,,,lean])=>lean*Math.sign(to-from));
  const settled=travel.at(-1);
  return {settled,overshoot:Math.max(...travel)-settled};
}

for(const display of displays.filter(d=>d.config.headShare)) {
  const config={...display.config,gentle:true};
  const settings={...display,config};
  test('Gentle holds a steady pace around a constant depth circle at '+display.hz+' Hz',t=>{
    const samples=[];
    for(const radius of [48,72]) for(const speed of [3,4,5]) for(const phase of [0,.25,.5,.75]) {
      const sample=turningCircle(settings,radius,speed,phase);
      samples.push(sample);
      assert.ok(Math.abs(sample.travel-display.share)<.03,'The circle showed '+sample.travel+' of the head movement');
      assert.ok(sample.latency>display.delay && sample.latency<150);
    }
    const variation=mean(samples.map(s=>s.variation));
    const worst=Math.max(...samples.map(s=>s.variation));
    t.diagnostic(JSON.stringify({variation,worst,meanLatency:mean(samples.map(s=>s.latency))}));
    assert.ok(variation<.04 && worst<.06,'Circle speed varies by '+variation+' on average and '+worst+' at worst');
  });
  test('A forward or backward lean moves the view by its full gain at '+display.hz+' Hz',t=>{
    const errors=[];
    for(const sign of [-1,1]) for(const phase of [0,.33,.67]) for(const distance of [1,8,20,40,80,120]) {
      errors.push(leanAndHold(settings,0,sign*distance,.8,phase).settled-display.lean*distance);
    }
    const worst=Math.max(...errors.map(Math.abs));
    t.diagnostic(JSON.stringify({worst}));
    assert.ok(worst<.01,'A lean ended '+worst+' mm from its gain');
  });
  test('Gentle limits recoil after crossing the seat and stopping at '+display.hz+' Hz',t=>{
    const overshoots=[];
    for(const phase of [0,.33,.67]) for(const from of [-90,-50,50,90]) {
      for(const distance of [0,6,12,18,24,30,50]) for(const speed of [170,300,440]) {
        const to=-Math.sign(from)*distance;
        const seconds=Math.max(.28,Math.PI*.5*Math.abs(to-from)/speed);
        const {overshoot}=leanAndHold(settings,from,to,seconds,phase);
        overshoots.push(overshoot);
      }
    }
    const peak=Math.max(...overshoots);
    t.diagnostic(JSON.stringify({stops:overshoots.length,peak}));
    assert.ok(peak<6,'The viewpoint rebounded '+peak+' mm after stopping');
  });
  test('Gentle settles at the new distance after a lean on a '+display.hz+' Hz display',t=>{
    const spans=[], errors=[];
    for(const distance of [-95,-45,-24,-8,0,8,24,45,95]) {
      const path=time=>[0,0,distance*ease((time-890)/1100)];
      for(const phase of [0,.25,.5,.75]) {
        const rows=replay(settings,path,phase,{noise:1,calibrated:true});
        const held=rows.filter(r=>r[0]>3400).map(([,,,lean])=>lean);
        assert.ok(held.length>display.hz);
        errors.push(Math.abs(mean(held)-display.lean*distance));
        spans.push(Math.max(...held)-Math.min(...held));
      }
    }
    const peak=Math.max(...spans);
    t.diagnostic(JSON.stringify({holds:spans.length,peak}));
    assert.ok(peak<1,'After stopping the depth still varied by '+peak+' mm');
    assert.ok(Math.max(...errors)<.1,'The view settled '+Math.max(...errors)+' mm from its gain');
  });
}

test('A level lean through the seat never reverses vertical motion after a change in viewing height',t=>{
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const settings={...display,config:{...display.config,gentle:true}};
  const dt=1000/display.hz;
  let worst=0, total=0;
  for(const height of [0,12,32,64,92]) for(const sign of [-1,1]) {
    for(const phase of [0,.25,.5,.75]) for(const speed of [.08,.16,.28,.42]) {
      const center=2600, start=center+display.delay+30;
      const path=time=>{
        const position=ease(time/750);
        const distance=Math.max(-90,Math.min(90,(time-center)*speed));
        return [-45*position,height*position,sign*position*distance];
      };
      const poses=steadyCapture(settings,phase,start-25/speed,start+25/speed,path,true);
      assert.ok(poses.length>12);
      const velocities=differences(poses,dt);
      for(const [,,y,z] of velocities) {
        assert.ok(sign*y>0 && sign*z>0,'Level lean reversed after '+height+' mm vertical travel');
      }
      const changes=differences(velocities,dt);
      for(const [,,y,z] of changes) worst=Math.max(worst,Math.hypot(y,z)/(speed*dt));
      total++;
    }
  }
  t.diagnostic(JSON.stringify({crossings:total,worst}));
  assert.ok(worst<.1,'Change in pace over one display frame '+worst);
});

test('A sideways pass shows the same change in distance as a straight lean',t=>{
  const laptop=displays.find(d=>d.config.window && d.config.headShare);
  const settings={...laptop,config:{...laptop.config,gentle:true}};
  const passes=[], leans=[], atDepth=[], depth=48*laptop.lean, held=40*laptop.lean;
  for (const dir of [-1,1]) for(const phase of [0,.25,.5,.75]) {
    const across=time=>{
      const step=traverse(time);
      return [120*step,12*step,dir*24*step];
    };
    const compare=time=>[0,0,dir*24*traverse(time)];
    const extent=path=>{
      const z=steadyCapture(settings,phase,740,4790,path).map(row=>row[3]);
      return Math.max(...z)-Math.min(...z);
    };
    const lateral=extent(across),forward=extent(compare);
    passes.push(lateral);
    leans.push(forward);
    assert.ok(Math.abs(lateral-depth)<1.5 && Math.abs(forward-depth)<1.5,
      'Head movement of 48 mm in depth showed '+lateral+' mm in a pass and '+forward+' mm when leaning');
    for(const alreadyNear of [true,false]){
      const path=time=>{
        const first=ease((time-660)/880), second=ease((time-2250)/1030);
        return [120*(alreadyNear ? second : first),0,dir*40*(alreadyNear ? first : second)];
      };
      const samples=replay(settings,path,phase,{noise:1,calibrated:true});
      const after=samples.filter(([ms])=>ms>=3900).map(row=>dir*row[3]);
      const distance=mean(after);
      atDepth.push(distance);
      assert.ok(Math.abs(distance-held)<.1,'A separate off-axis lean moved '+distance+' mm');
      if(alreadyNear) {
        const along=samples.filter(([ms])=>ms>=1950).map(row=>row[3]);
        const change=Math.max(...along)-Math.min(...along);
        assert.ok(change<1.5,'Changing seats disturbed an existing lean by '+change+' mm');
      }
    }
  }
  t.diagnostic(JSON.stringify({sideways:mean(passes),straight:mean(leans),held:mean(atDepth)}));
});

test('Turning Gentle off clears the direction of an earlier pass before the next lean',()=>{
  const laptop=displays.find(d=>d.config.window && d.config.headShare);
  function resume(side) {
    const tracker=windowEye(),dt=1000/laptop.hz;
    const values=[];
    for(let i=0;i<415;i++) {
      const time=i*dt, gentle=time<1900 || time>=4600;
      const config={...laptop.config,gentle};
      if(i%2===0) {
        const at=time-laptop.delay;
        const offset=ease((at-400)/900)-ease((at-2100)/850);
        const z=30*offset-40*ease((at-4750)/860);
        tracker.receive({time:at,x:side*offset,y:0,z,valid:true,world:true},time,config);
      }
      const result=tracker.sample(time,dt,config);
      if(time>=4900) values.push(result.eye.z);
    }
    return values;
  }
  const direct=resume(0),diagonal=resume(118);
  const difference=Math.max(...direct.map((z,i)=>Math.abs(z-diagonal[i])));
  assert.ok(difference<.01,'A previous motion changed the next lean by '+difference+' mm');
});

function follows({share,lean},config) {
  const {measure,offset}=viewer(config);
  return (...head)=>{
    const [side,climb,depth]=measure(...head);
    return offset(share*side,share*climb,lean*depth);
  };
}

function foldedLean(phase,action,origins,device=false) {
  const source=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const setup={...source,config:{...source.config,gentle:true,...origins}};
  return replay(setup,action,phase,{noise:1,calibrated:true,device});
}

test('A folded sweep with distance drift shows the same depth travel as a straight lean',t=>{
  const errors=[], {lean}=displays.find(d=>d.config.mode==='duo');
  for(const phase of [0,.25,.5,.75]) for(const sign of [-1,1]) for(const dir of [-1,1]){
    const extent=(x,y)=>{
      const path=ms=>[x*traverse(ms),y*traverse(ms),dir*20*traverse(ms)];
      const z=foldedLean(phase,path).map(r=>r[3]);
      return Math.max(...z)-Math.min(...z);
    };
    errors.push(...[extent(0,0),extent(sign*100,0),extent(0,sign*24),extent(sign*100,sign*60)].map(depth=>Math.abs(depth/lean-40)));
  }
  t.diagnostic(JSON.stringify({worst:Math.max(...errors)}));
  assert.ok(Math.max(...errors)<2.5,'Folded depth travel differed from the head by '+Math.max(...errors)+' mm');
});

test('Folded lean remains available at either side and does not drift after a change of seat',t=>{
  const reached=[], moved=[], {lean:gain}=displays.find(d=>d.config.mode==='duo');
  for(const phase of [0,.25,.5,.75]) for(const sign of [-1,1]) for(const dir of [-1,1]) for(const first of [true,false]){
    const path=ms=>{
      const a=ease((ms-620)/990), b=ease((ms-2360)/1050);
      return [sign*118*(first ? b : a),0,dir*40*(first ? a : b)];
    };
    const poses=foldedLean(phase,path);
    const hold=poses.filter(r=>r[0]>=4100).map(r=>r[3]*dir);
    const lean=mean(hold)/gain;
    reached.push(lean);
    assert.ok(Math.abs(lean-40)<.1,'A folded 40 mm lean moved '+lean+' mm after a sideways change');
    if(first) {
      const z=poses.filter(r=>r[0]>=2110).map(r=>r[3]);
      const drift=(Math.max(...z)-Math.min(...z))/gain;
      moved.push(drift);
      assert.ok(drift<1.8,'A folded horizontal change disturbed an established lean by '+drift+' mm');
    }
  }
  t.diagnostic(JSON.stringify({sideSeats:[Math.min(...reached),Math.max(...reached)],shift:Math.max(...moved)}));
});

test('A folded approach from an elevated seat retains its share of the distance change out to either side of the center',t=>{
  let error=0, maximum=0;
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  for(const origin of [{eyeY:320,eyeZ:400},{eyeY:395,eyeZ:405},{eyeY:450,eyeZ:380}]) {
    for(const dir of [-1,1]) for(const phase of [0,.25,.5,.75]) {
      const distance=side=>{
        const path=ms=>[side*ease((ms-600)/1120),0,dir*60*ease((ms-2370)/1380)];
        const held=foldedLean(phase,path,origin,true).filter(([ms])=>ms>4250);
        const radius=held.map(([,x,y,z])=>Math.hypot(origin.eyeY+y,origin.eyeZ+z));
        return dir*(mean(radius)-Math.hypot(origin.eyeY,origin.eyeZ));
      };
      const direct=distance(0);
      const [,rise,run]=follows(display,{...display.config,...origin})(0,0,dir*60);
      const real=dir*(Math.hypot(origin.eyeY+rise,origin.eyeZ+run)-Math.hypot(origin.eyeY,origin.eyeZ));
      for(const side of [-110,0,110]){
        const reach=distance(side);
        error=Math.max(error,Math.abs(reach-real));
        maximum=Math.max(maximum,Math.abs(reach-direct));
      }
    }
  }
  t.diagnostic(JSON.stringify({error,sideDifference:maximum}));
  assert.ok(error<.5 && maximum<.5,'A level 60 mm lean missed its share of the change in distance by '+error+' mm');
});

for (const display of displays.filter(d=>d.config.headShare)) {
  const settings={...display,config:{...display.config,gentle:true}};
  const {hz}=display, dt=1000/hz;

  test('A noisy diagonal lean keeps its depth without abrupt sideways or vertical steps at '+hz+' Hz',t=>{
    const jumps=[],lags=[],ranges=[];
    for (const phase of [0,.25,.5,.75]) for (const sign of [-1,1]) for (const height of [18,28,44]) {
      const lean=time=>{
        const position=traverse(time);
        return [10*position,sign*height*position,-120*position];
      };
      const rows=replay(settings,lean,phase,{noise:1,calibrated:true});
      const moving=rows.filter(([time])=>time>=1075 && time<4120);
      const velocity=differences(moving,dt);
      const acceleration=differences(velocity,dt);
      const jerk=differences(acceleration,dt).map(([,x,y])=>Math.hypot(x,y)).sort((a,b)=>a-b);
      jumps.push(jerk[Math.floor(.99*(jerk.length-1))]);
      lags.push(lag(moving,lean,3));
      const depth=moving.map(row=>row[3]);
      ranges.push(Math.max(...depth)-Math.min(...depth));
    }
    t.diagnostic(JSON.stringify({trials:jumps.length,meanP99:mean(jumps),maxLag:Math.max(...lags),minTravel:Math.min(...ranges)}));
    assert.ok(lags.every(ms=>ms>display.delay && ms<150));
    assert.ok(ranges.every(mm=>Math.abs(mm/display.lean-240)<6),'A 240 mm lean showed '+Math.min(...ranges)+' to '+Math.max(...ranges)+' mm');
    const raised=90, shake=mean(jumps)*raised/(viewer(settings.config).reach-raised)*display.pixels;
    assert.ok(shake<.25,'Near-peak shake of a feature raised 90 mm '+shake+' pixels per frame cubed');
  });

  test('Stopping a strong lean limits spring back without reducing the held position at '+hz+' Hz',t=>{
    const travel=100, excess=[],ranges=[],recoil=[];
    for (const sign of [-1,1]) for (const phase of [0,.25,.5,.75]) for (const speed of [.09,.18,.26,.35,.42]) {
      const path=time=>[0,0,sign*travel*clamp((time-1030)*speed/travel)];
      const depth=replay(settings,path,phase).map(row=>row[3]*sign);
      const held=mean(depth.slice(-hz/2));
      const peak=Math.max(...depth);
      ranges.push(held);
      excess.push(peak-held);
      recoil.push(held-Math.min(...depth.slice(depth.indexOf(peak))));
    }
    t.diagnostic(JSON.stringify({trials:excess.length,peak:Math.max(...excess),recoil:Math.max(...recoil),held:Math.min(...ranges)}));
    assert.ok(ranges.every(mm=>Math.abs(mm-display.lean*travel)<.01),'A 100 mm lean was held at '+Math.min(...ranges)+' to '+Math.max(...ranges)+' mm');
    assert.ok(Math.max(...recoil)<3);
    assert.ok(Math.max(...excess)<.1*display.lean*travel,'A sudden stop went '+Math.max(...excess)+' mm beyond the hold');
  });
}

for (const display of displays.filter(d=>d.config.headShare)) {
  const settings={...display,config:{...display.config,gentle:true}};
  const {hz}=display;
  const returnToSeat=t=>ease((t-600)/900)-ease((t-2100)/900);
  const axes=[[-54,0,0],[0,43,0],[0,0,72],[-65,-46,62],[54,27,-54]];

  test('A measured return to the same seat settles at the original viewpoint exactly at '+hz+' Hz',()=>{
    for (const motion of axes) for (const phase of [0,.25,.5,.75]) {
      const path=t=>motion.map(value=>value*returnToSeat(t));
      const rows=replay(settings,path,phase);
      assert.ok(rows.some(([,x,y,z])=>Math.hypot(x,y,z)>8));
      for (const row of rows.slice(-Math.floor(hz*.15))) assert.deepEqual(row.slice(1),[0,0,0]);
    }
  });

  test('A real final displacement survives settling and keeps its sign at '+hz+' Hz',()=>{
    for (const [x,y,z] of axes) for (const sign of [-1,1]) {
      const path=t=>[x*returnToSeat(t)+sign*.001*ease((t-3000)/600),y*returnToSeat(t),z*returnToSeat(t)];
      const travel=replay(settings,path,.5).at(-1)[1]*sign;
      assert.ok(travel>.0001 && travel<.001);
    }
  });
}

test('A folded lean keeps pointing through the middle of the upper pane at every angle, hinge and side',t=>{
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const errors=[], gains=[];
  for (const angle of [98,126,148]) for (const hinge of [.43,.5,.57]) {
    for (const mirror of [true,false]) for (const eyeX of [-65,0,65]) {
      const config={...display.config,angle,hinge,mirror,eyeX,eyeY:320,eyeZ:415,gentle:true};
      const tilt=(angle-90)*Math.PI/180;
      const midpoint=hinge*config.heightMm/2;
      const ray=distance=>{
        const [,x,y,z]=replay({...display,config},time=>[0,0,distance*ease((time-800)/1000)],0).at(-1);
        assert.ok(Math.abs(x)<1e-6 && Math.abs(y)<1e-6);
        const [,dy,dz]=viewer(config).offset(x,y,z);
        return [config.eyeY+dy-midpoint*Math.cos(tilt),config.eyeZ+dz+midpoint*Math.sin(tilt)];
      };
      const seat=ray(0), distance=Math.hypot(...seat);
      for (const lean of [-60,60]) {
        const moved=ray(lean), reach=Math.hypot(...moved);
        errors.push(16*Math.hypot(...seat.map((value,i)=>value/distance-moved[i]/reach)));
        gains.push(Math.abs(reach-distance-display.lean*lean));
      }
    }
  }
  t.diagnostic(JSON.stringify({comparisons:errors.length,errorAt16mm:Math.max(...errors),distance:Math.max(...gains)}));
  assert.ok(Math.max(...gains)<.01,'A 60 mm lean missed its gain by '+Math.max(...gains)+' mm');
  assert.ok(Math.max(...errors)<.001,'The lean moved the upper sightline '+Math.max(...errors)+' mm at 16 mm');
});

for (const display of displays.filter(d=>d.config.headShare)) {
  test('Sideways, vertical and forward passes share one delay at '+display.hz+' Hz',t=>{
    const settings={...display,config:{...display.config,gentle:true}};
    const delays=[1,2,3].map(axis=>{
      const path=time=>[1,2,3].map(k=>k===axis ? 90*traverse(time) : 0);
      return mean([0,.25,.5,.75].map(phase=>lag(replay(settings,path,phase),path,axis)));
    });
    const spread=Math.max(...delays)-Math.min(...delays);
    t.diagnostic(JSON.stringify({delays,spread}));
    assert.ok(spread<4,'Directions answer '+spread+' ms apart');
  });
}

test('A wide orbit shows the whole change in distance and leaves a held laptop lean alone',t=>{
  const display=displays.find(d=>d.config.window && d.config.headShare);
  const settings={...display,config:{...display.config,gentle:true}};
  const errors=[], drifts=[], gains=[];
  for (const phase of [0,.25,.5,.75]) for (const dir of [-1,1]) {
    const range=rows=>Math.max(...rows)-Math.min(...rows);
    const testPath=side=>time=>{
      const angle=2*Math.PI*(time-900)/3000;
      const placed=ease(time/900);
      return [side*placed*Math.cos(angle),.48*side*placed*Math.sin(angle),dir*48*placed*(1-Math.cos(angle))];
    };
    const travel=side=>range(steadyCapture(settings,phase,1600,7750,testPath(side)).map(row=>row[3]));
    errors.push(Math.abs(travel(140)-96*display.lean),Math.abs(travel(0)-96*display.lean));
    for(const distance of [40,90,140]) {
      const path=time=>[140*ease((time-2550)/1180),0,dir*distance*ease((time-620)/1250)];
      const samples=replay(settings,path,phase,{noise:1,calibrated:true}).filter(r=>r[0]>=2320);
      const depths=samples.map(r=>dir*r[3]);
      drifts.push(range(depths));
      gains.push(Math.abs(mean(depths)-display.lean*distance));
    }
  }
  t.diagnostic(JSON.stringify({orbit:Math.max(...errors),drift:Math.max(...drifts),lean:Math.max(...gains)}));
  assert.ok(Math.max(...errors)<3,'The orbit missed the change in distance by '+Math.max(...errors)+' mm');
  assert.ok(Math.max(...gains)<.2,'A lateral change of seat altered a real lean by '+Math.max(...gains)+' mm');
  assert.ok(Math.max(...drifts)<2,'A lateral move disturbed the held lean by '+Math.max(...drifts)+' mm');
});

test('A folded arc around the upper pane changes less range than an actual lean',t=>{
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const samples=[], pace=[];
  for (const [eyeY,eyeZ] of [[260,350],[395,405],[445,370]]) {
    for (const angle of [98,126.5,148]) for (const phase of [0,.5]) for (const direction of [-1,1]) {
      const config={...display.config,eyeY,eyeZ,angle,gentle:true};
      const tilt=(angle-90)*Math.PI/180;
      const half=config.heightMm*config.hinge/2;
      const y=eyeY-half*Math.cos(tilt), z=eyeZ+half*Math.sin(tilt);
      const radius=Math.hypot(y,z), start=Math.atan2(y,z);
      function measure(turn,lean) {
        const path=ms=>{
          const progress=traverse(ms)*direction;
          const a=start+turn*progress, distance=radius+lean*progress;
          return [-72*ease(ms/650),distance*Math.sin(a)-y,distance*Math.cos(a)-z];
        };
        const poses=replay({...display,config,delay:107},path,phase,{noise:1,calibrated:true,leadMs:16.43,device:true});
        const r=poses.map(([,,dy,dz])=>Math.hypot(y+dy,z+dz));
        const elevation=poses.map(([,,dy,dz])=>Math.atan2(y+dy,z+dz));
        const width=list=>Math.max(...list)-Math.min(...list);
        return [width(r),width(elevation)];
      }
      const [arcRange,opening]=measure(Math.PI/15,0);
      const [leanRange]=measure(0,40);
      samples.push(arcRange/leanRange);
      pace.push(opening/(2*Math.PI/15));
    }
  }
  const worst=Math.max(...samples);
  t.diagnostic(JSON.stringify({arcRange:mean(samples),worst,angle:[Math.min(...pace),Math.max(...pace)]}));
  assert.ok(Math.min(...pace)>.1 && Math.max(...pace)<.5,'The vertical look-around should remain visible');
  assert.ok(worst<1,'Turning through an arc changed range '+worst+' times as much as leaning');
});

test('An approach at the end of a folded turn still moves forward, and a retreat moves back',t=>{
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const travels=[], shifts=[], reversals=[];
  for (const [eyeY,eyeZ] of [[260,350],[395,405],[445,370]]) for (const angle of [98,126.5,148]) {
    const config={...display.config,eyeY,eyeZ,angle,gentle:true};
    const tilt=(angle-90)*Math.PI/180, center=config.heightMm*config.hinge/2;
    const y=eyeY-center*Math.cos(tilt), z=eyeZ+center*Math.sin(tilt);
    const radius=Math.hypot(y,z), start=Math.atan2(y,z);
    for (const phase of [0,.5]) for (const turn of [-1,1]) for (const sign of [-1,1]) for (const level of [true,false]) {
      const path=ms=>{
        const a=start+turn*.19*ease((ms-550)/940);
        const distance=sign*40*ease((ms-2270)/1020);
        const r=radius+(level ? 0 : distance);
        return [-70*ease((ms-300)/900),r*Math.sin(a)-y,r*Math.cos(a)-z+(level ? distance : 0)];
      };
      const samples=replay({...display,config,delay:107},path,phase,{noise:1,calibrated:true,leadMs:16.43,device:true});
      const range=([,,dy,dz])=>Math.hypot(y+dy,z+dz)-radius;
      const before=mean(samples.filter(([ms])=>ms>1950 && ms<2240).map(range));
      const after=samples.filter(([ms])=>ms>3850).map(range);
      const approach=samples.filter(([ms])=>ms>=2500 && ms<=3280).map(r=>sign*(range(r)-before));
      const view=follows(display,config), [,startY,startZ]=view(...path(2240)), [,endY,endZ]=view(...path(4400));
      const real=Math.hypot(y+endY,z+endZ)-Math.hypot(y+startY,z+startZ);
      travels.push(Math.abs(mean(after)-before-real));
      shifts.push(Math.max(...after)-Math.min(...after));
      reversals.push(Math.min(...approach));
    }
  }
  t.diagnostic(JSON.stringify({error:Math.max(...travels),hold:Math.max(...shifts),worstReversal:Math.min(...reversals)}));
  assert.ok(Math.max(...travels)<.5,'A 40 mm lean at the end of a turn missed its share of the change by '+Math.max(...travels)+' mm');
  assert.ok(Math.min(...reversals)>-2,'The scene first moved away from the new position');
  assert.ok(Math.max(...shifts)<3,'The view still moved after the lean stopped');
});

test('A diagonal lean across the folded view shows its share of the real change in distance',t=>{
  const base=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const config={...base.config,angle:126.5,gentle:true};
  const {measure}=viewer(config);
  const errors=[];
  for (const phase of [0,.25,.5,.75]) for (const dir of [-1,1]) {
    for (const side of [-120,-80,0,80,120]) for (const rise of [0,24,60]) {
      const path=ms=>[side,rise,dir*40].map(extent=>extent*traverse(ms));
      const poses=replay({...base,config,delay:107},path,phase,{noise:1,calibrated:true,leadMs:16.43,device:true});
      const leans=poses.map(([,x,y,z])=>measure(x,y,z)[2]);
      const real=2*base.lean*Math.abs(measure(side,rise,dir*40)[2]);
      errors.push(Math.abs(Math.max(...leans)-Math.min(...leans)-real));
    }
  }
  const worst=Math.max(...errors);
  t.diagnostic(JSON.stringify({passes:errors.length,worst}));
  assert.ok(worst<2.5*base.lean,'A diagonal lean missed its share of the change in distance by '+worst+' mm');
});

for (const display of displays.filter(d=>d.config.headShare)) {
  const settings={...display,config:{...display.config,gentle:true}};
  const {hz}=display;

  test('Gentle shows one fixed share of the head movement at every instant at '+hz+' Hz',t=>{
    const {config}=settings, gaps=[], depths=[];
    const motions=[...Object.values(paths),time=>[70*traverse(time),44*traverse(time+240),-80*traverse(time-160)]];
    for (const motion of motions) for (const phase of [0,.5]) for (const stress of [false,true]) {
      const options={noise:1,stress,device:true};
      const full=replay({...settings,config:{...config,gentle:false}},motion,phase,options);
      const calm=replay(settings,motion,phase,options);
      const {home}=full, sight=viewer(config,{x:config.eyeX+home[0],y:config.eyeY+home[1],z:config.eyeZ+home[2]});
      const fromSeat=row=>sight.measure(...home.map((start,k)=>row[k+1]-start));
      full.forEach((row,i)=>{
        const head=fromSeat(row), view=fromSeat(calm[i]);
        for (const k of [0,1]) gaps.push(Math.abs(view[k]-display.share*head[k]));
        depths.push(Math.abs(view[2]-display.lean*head[2]));
      });
    }
    const worst=Math.max(...gaps), deepest=Math.max(...depths);
    t.diagnostic(JSON.stringify({hz,worst,deepest}));
    assert.ok(worst<1e-9,'The share of the movement changed by '+worst+' mm while moving');
    assert.ok(deepest<=display.steadied*1.5+1e-9,'The gain of a lean fell behind by '+deepest+' mm');
  });

  test('The view follows the viewing distance by its gain from 35 to 80 cm at '+hz+' Hz',t=>{
    const errors=[];
    let backward=0;
    const folded=display.config.mode==='duo', {lean:gain,steadied}=display;
    const gained=z=>(gain-steadied)*z+steadied*Math.max(-150,Math.min(150,z));
    const seats=folded ? [[260,350],[395,405],[330,470]] : [[0,550],[60,620],[-40,480]];
    for (const [eyeY,eyeZ] of seats) for (const angle of folded ? [105,126.5,148] : [display.config.angle]) {
      const config={...settings.config,eyeY,eyeZ,angle};
      const sight=viewer(config);
      for (const [from,to] of [[750,370],[370,750],[800,350]]) for (const phase of [0,.5]) {
        const path=time=>[0,0,(from-sight.reach)*ease((time-200)/1100)+(to-from)*ease((time-1800)/1500)];
        const rows=steadyCapture({...settings,config},phase,1650,4300,path);
        for (const [now,,,lean] of rows) if (now<1800 || now>3750) errors.push(Math.abs(lean-gained(path(now)[2])));
        const middle=rows.filter(([now])=>now>1800+display.delay && now<3300+display.delay).map(row=>row[3]*Math.sign(to-from));
        backward=Math.max(backward,...middle.slice(1).map((value,i)=>middle[i]-value));
      }
    }
    const worst=Math.max(...errors);
    t.diagnostic(JSON.stringify({hz,worst,backward}));
    assert.ok(worst<.2+steadied*1.5,'The view held '+worst+' mm away from its gain');
    assert.ok(backward<.05,'The lean turned back by '+backward+' mm on its way');
  });
}

test('Looking up and down at either side does not turn range noise into a lean',t=>{
  const display=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const config={...display.config,angle:126.5,gentle:true};
  const half=config.heightMm*config.hinge/2, tilt=(config.angle-90)*Math.PI/180;
  const up=config.eyeY-half*Math.cos(tilt), out=config.eyeZ+half*Math.sin(tilt);
  const spans=[], angles=[], jumps=[];
  for (const phase of [0,.25,.5,.75]) for (const side of [-70,70]) {
    for (const drift of [-6,0,6]) {
      const path=ms=>[side*ease((ms-210)/640),90*traverse(ms),drift*traverse(ms)];
      const rows=replay({...display,config,delay:107},path,phase,{noise:1,calibrated:true,leadMs:16.43});
      const reach=Math.hypot(up,out);
      const distance=rows.map(([,,climb,lean])=>Math.hypot(climb,reach+lean));
      const pitch=rows.map(([,,climb,lean])=>Math.atan2(climb,reach+lean));
      spans.push(Math.abs(Math.max(...distance)-Math.min(...distance)-2*display.lean*Math.abs(drift)));
      angles.push(Math.max(...pitch)-Math.min(...pitch));
      const delta=a=>a.slice(1).map((v,i)=>v-a[i]);
      jumps.push(rms(delta(delta(delta(distance)))));
    }
  }
  t.diagnostic(JSON.stringify({extraDistance:Math.max(...spans),elevation:Math.min(...angles),jerk:Math.max(...jumps)}));
  assert.ok(Math.min(...angles)>.06,'The scene stopped responding to a vertical pass');
  assert.ok(Math.max(...spans)<4,'A vertical pass changed the distance by '+Math.max(...spans)+' mm more than the head did');
  assert.ok(Math.max(...jumps)<.1,'A vertical reversal shook the viewpoint');
});

test('A folded turn stops without a spring back or a shortened arc',t=>{
  const base=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  let rebound=0, drift=0, lag=0;
  for (const hz of [60,120]) for (const speed of [.09,.18,.26,.35,.42]) {
    for (const [eyeY,eyeZ] of [[260,350],[395,405],[240,205]]) for (const angle of [98,126,148]) {
      const config={...base.config,eyeY,eyeZ,angle,gentle:true};
      const tilt=(angle-90)*Math.PI/180, half=config.heightMm*config.hinge/2;
      const y=eyeY-half*Math.cos(tilt), z=eyeZ+half*Math.sin(tilt), radius=Math.hypot(y,z);
      for (const phase of [0,.5]) for (const bearing of [-Math.PI/2,-Math.PI/4,0,Math.PI/4,Math.PI/2,Math.PI]) {
        const across=Math.cos(bearing), up=Math.sin(bearing);
        const path=ms=>{
          const theta=Math.min(70,Math.max(0,ms-1220)*speed)/radius;
          const bend=Math.cos(theta)-1, s=Math.sin(theta);
          return [radius*s*across,y*bend+z*s*up,z*bend-y*s*up];
        };
        const poses=replay({...base,hz,config,delay:107},path,phase,{calibrated:true,leadMs:16.43,device:true});
        const travel=poses.map(([,x,dy,dz])=>x*across+(dy*z-dz*y)*up/radius);
        const reach=mean(travel.slice(-hz/2));
        assert.ok(reach>10 && reach<18,'Expected gentle travel along the arc, got '+reach+' mm');
        const late=travel.filter((_,i)=>poses[i][0]>1220+70/speed+500);
        drift=Math.max(drift,Math.max(...late)-Math.min(...late));
        rebound=Math.max(rebound,Math.max(...travel)-reach);
        const half=travel.findIndex(v=>v>=reach/2), part=(reach/2-travel[half-1])/(travel[half]-travel[half-1]);
        lag=Math.max(lag,poses[half-1][0]+part*(poses[half][0]-poses[half-1][0])-1220-35/speed);
      }
    }
  }
  t.diagnostic(JSON.stringify({rebound,drift,lag}));
  assert.ok(rebound<2,'The view sprang back '+rebound+' mm after stopping');
  assert.ok(drift<.01,'The stopped view kept moving');
  assert.ok(lag<160,'The view lagged the middle of the turn by '+lag+' ms');
});

test('A downward pass stops at the folded viewing boundary even with render advance',()=>{
  const base=displays.find(d=>d.config.mode==='duo' && d.config.headShare);
  const display={...base,config:{...base.config,gentle:false}};
  const rows=replay(display,time=>[0,(600-time)*.16,0],.5,{leadMs:32.87,jitter:8,device:true});
  const height=rows.map(([,,y])=>y+display.config.eyeY);
  assert.ok(height.some(y=>y>seatBounds.y[0]));
  assert.ok(height.every(y=>y>=seatBounds.y[0]));
  assert.equal(height.at(-1),seatBounds.y[0]);
});

for (const hz of [60,120]) {
  const base=displays.find(d=>d.hz===hz && d.config.headShare);
  test('A steady pass keeps its speed when the '+hz+' Hz renderer requests the eye in advance',t=>{
    const errors=[],lags=[];
    for (const delay of [4,18,87,107]) for (const leadMs of [16.43,32.87]) {
      const config={...base.config,gentle:false};
      if (config.mode==='duo') config.eyeY=mean(seatBounds.y);
      const display={...base,delay,config};
      for (const speed of [-.16,.16]) for (let i=0;i<8;i++) {
        const path=time=>[0,(time-600)*speed,0];
        const rows=replay(display,path,(i+.5)/8,{leadMs,jitter:Math.min(8,delay/2)});
        errors.push(rms(differences(rows,1).map(([,,dy])=>dy/speed-1)));
        lags.push(mean(rows.map(([now,,y])=>now-600-y/speed))-delay);
      }
    }
    const worst=Math.max(...errors);
    t.diagnostic(JSON.stringify({hz,worst,extraDelayMs:Math.max(...lags)}));
    assert.ok(worst<.05,'Speed error reached '+worst+' RMS');
    assert.ok(Math.min(...lags)>0 && Math.max(...lags)<75,'A steady pass gained too much delay');
  });

  test('Gentle keeps a regular circle during uneven delivery and render advance at '+hz+' Hz',t=>{
    const variation=[],radii=[];
    for (const delay of [18,87,107]) for (const leadMs of [16.43,32.87]) {
      const display={...base,delay,config:{...base.config,gentle:true}};
      for (const sign of [-1,1]) for (let i=0;i<8;i++) {
        const rows=replay(display,circle(60,sign/1.8),(i+.5)/8,{leadMs})
          .filter(([time])=>time>1800 && time<4160);
        const speeds=magnitudes(differences(rows,1000/hz));
        const average=mean(speeds);
        variation.push(rms(speeds.map(v=>v/average-1)));
        radii.push(mean(magnitudes(rows)));
      }
    }
    const worst=Math.max(...variation);
    t.diagnostic(JSON.stringify({hz,worst,minRadiusMm:Math.min(...radii)}));
    assert.ok(worst<.05,'Circle speed variation reached '+worst);
    assert.ok(Math.min(...radii)>10,'The circle lost its travel');
  });
}

const folding=displays[3].config;

function swelling(closer,{seconds=8,tracked=()=>true,gentle=()=>true}={}) {
  const tracker=windowEye(), sight=viewer(folding), rows=[];
  for (let i=0;i<=seconds*120;i++) {
    const time=i*1000/120, config={...folding,gentle:gentle(time)}, [x,y,z]=sight.offset(0,0,-closer(time));
    if (i%4===0) tracker.receive({time,x,y,z,valid:tracked(time),world:true},time,config);
    const {eye}=tracker.sample(time,1000/120,config);
    rows.push({time,growth:eye.growth??1,closer:-sight.read(eye).lean});
  }
  return rows;
}

const steps=rows=>rows.slice(1).map(({growth},i)=>growth-rows[i].growth);
const reach=(mm,start=500)=>time=>mm*ease((time-start)/900);

test('The folded world grows by an eighth for a 150 mm lean, shrinks by the same factor for leaning back, and stops at 300 mm',()=>{
  for (const mm of [-400,-300,-150,-60,60,150,300,400]) {
    const {growth}=swelling(reach(mm)).at(-1), expected=1.12**(Math.max(-300,Math.min(300,mm))/150);
    assert.ok(Math.abs(growth-expected)<2e-4,`${mm} mm: ${growth} instead of ${expected}`);
  }
});

test('Breathing and camera noise do not make the folded world swell',()=>{
  const rows=swelling(time=>1.25*Math.sin(time*Math.PI/2000)+.25*Math.sin(time*.031)), sizes=rows.map(({growth})=>growth);
  const range=Math.max(...sizes)-Math.min(...sizes), fastest=Math.max(...steps(rows).map(Math.abs));
  assert.ok(range<.001 && fastest<3e-6,JSON.stringify({range,fastest}));
});

test('The folded world follows a rocking head without a step and comes back to its own size',()=>{
  const rows=swelling(time=>time<500 || time>8500 ? 0 : 100*Math.sin((time-500)*Math.PI/1000),{seconds:13});
  const changes=steps(rows), fastest=Math.max(...changes.map(Math.abs)), sharpest=Math.max(...steps(changes.map(growth=>({growth}))).map(Math.abs));
  assert.ok(fastest<.0022 && sharpest<.0005,JSON.stringify({fastest,sharpest}));
  for (let turn=0;turn<7;turn++) {
    const stroke=steps(rows.filter(({time})=>time>1120+turn*1000 && time<1880+turn*1000)), inward=turn%2 ? 1 : -1;
    assert.ok(Math.min(...stroke.map(step=>inward*step))>-2e-6,`stroke ${turn} turns back`);
  }
  assert.ok(Math.abs(rows.at(-1).growth-1)<1e-9,`${rows.at(-1).growth}`);
});

test('A lost face holds the size of the folded world and lets it return together with the eye',()=>{
  const lost=6000, rows=swelling(reach(120),{seconds:12,tracked:time=>time<lost}), held=rows.find(({time})=>time>=lost);
  assert.ok(held.growth>1.09,`${held.growth}`);
  for (const {time,growth,closer} of rows) if (time>=lost) {
    if (time<lost+1200) assert.equal(growth,held.growth);
    const eye=closer/held.closer, size=Math.log(growth)/Math.log(held.growth);
    assert.ok(Math.abs(eye-size)<1e-9,`${time}: the eye keeps ${eye} of its way, the size ${size}`);
  }
  assert.equal(rows.at(-1).growth,1);
});

test('A face lost in the middle of a lean lets the folded world glide to rest with the eye, and picks up the lean without a step',()=>{
  const lost=950, sharpest=rows=>Math.max(...steps(steps(rows).map(growth=>({growth}))).map(Math.abs));
  for (const gone of [150,250,400,1000,Infinity]) {
    const rows=swelling(reach(150),{seconds:7,tracked:time=>time<lost || time>=lost+gone});
    assert.ok(sharpest(rows)<.0005,`${gone} ms: ${sharpest(rows)}`);
    if (gone===Infinity) {
      const {growth,closer}=rows.find(({time})=>time>lost+1000), begun=rows.find(({time})=>time>lost);
      assert.ok(closer>begun.closer+10 && Math.abs(growth-1.12**(2*closer/150))<.002,JSON.stringify({begun,growth,closer}));
    } else assert.ok(Math.abs(rows.at(-1).growth-1.12)<2e-4,`${gone} ms: ${rows.at(-1).growth}`);
  }
});

test('Full tracking keeps the folded view a true window, and turning Gentle on lets the world grow without a step',()=>{
  const full=swelling(reach(140),{gentle:()=>false}), turned=swelling(reach(140),{gentle:time=>time>3000,seconds:9});
  assert.ok(full.every(({growth})=>growth===1));
  assert.ok(Math.abs(full.at(-1).closer-140)<1e-6,`${full.at(-1).closer}`);
  const {growth,closer}=turned.at(-1), fastest=Math.max(...steps(turned).map(Math.abs));
  assert.ok(Math.abs(growth-1.12**(140/150))<2e-4 && Math.abs(closer-70)<1e-6 && fastest<.005,JSON.stringify({growth,closer,fastest}));
});
