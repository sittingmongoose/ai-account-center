import test from 'node:test';
import assert from 'node:assert/strict';
import {defaults} from '../hologram/eye.js';
import {windowEye} from '../hologram/window-eye.js';

const folded={...defaults,auto:true,mode:'duo',viewResponse:'window'};
const laptop={...defaults,auto:true,window:true,eyeY:0,eyeZ:550};
const reading=(time,x)=>({time,x,y:0,z:0,valid:true,world:true});
const distance=(a,b)=>Math.hypot(a.x-b.x,a.y-b.y,a.z-b.z);

const onGlass=(a,b,config)=>distance(a,b)*42/((config.eyeZ??defaults.eyeZ)-42);

function rests(filter,since,dt,config,live) {
  const begin=filter.sample(since,dt,config);
  assert.ok(begin.held && !begin.fresh);
  let last=begin.eye, step=distance(last,live.eye);
  assert.ok(step<=live.step+1e-9,'The hold began with a rush');
  for(let now=since+dt;now<since+120;now+=dt) {
    const {eye,held}=filter.sample(now,dt,config);
    assert.ok(held);
    assert.ok(distance(eye,last)<=step+1e-9,'The view sped up in a hold');
    step=distance(eye,last);
    last=eye;
  }
  const {eye}=filter.sample(since+120,dt,config);
  assert.deepEqual(filter.sample(since+120+dt,dt,config).eye,eye,'The view was still moving 120 ms into a hold');
  assert.ok(onGlass(eye,live.eye,config)<=3);
  return eye;
}

function play(filter,from,until,dt,config) {
  let eye,step;
  for(let k=Math.ceil((until-from)/dt-1e-9)-1;k>=0;k--) {
    const pose=filter.sample(until-k*dt,dt,config);
    step=eye ? distance(pose.eye,eye) : undefined;
    eye=pose.eye;
  }
  return {eye,step};
}

function moving(delay,dt,config) {
  const filter=windowEye();
  for(let i=0;i<=12;i++) {
    const time=i*1000/30;
    filter.receive(reading(time,i*4),time+delay,config);
    play(filter,time+delay-dt/2,time+delay+(i<12 ? 1000/30-dt : 0),dt,config);
  }
  return filter;
}

for(const hz of [60,120]) {
  const dt=1000/hz;
  test('A 30 Hz capture is usable through 225 ms and the view comes softly to rest from the next display at '+hz+' Hz',()=>{
    for(const config of [folded,laptop]) {
      const filter=moving(116,dt,config);
      const before=play(filter,516,625-dt,dt,config);
      const edge=filter.sample(625,dt,config);
      assert.ok(edge.fresh && edge.valid && !edge.held);
      assert.equal(edge.age,225);
      assert.ok(edge.eye.x>before.eye.x);
      const copy=windowEye();
      copy.restore(JSON.parse(JSON.stringify(filter.capture())));
      const late=filter.sample(625+dt,dt,config);
      assert.ok(late.valid && !late.fresh);
      assert.equal(late.time,400);
      assert.ok(late.held);
      const rest=rests(copy,625+dt,dt,config,{eye:edge.eye,step:distance(edge.eye,before.eye)});
      assert.equal(filter.sample(819.99,dt,config).valid,true);
      assert.deepEqual(filter.sample(819.99,dt,config).eye,rest);
      const expired=filter.sample(820,dt,config);
      assert.ok(expired.held && !expired.valid && !expired.fresh);
    }
  });

  test('A missing delivery begins a soft stop at exactly 145 ms even when the capture is younger at '+hz+' Hz',()=>{
    for(const config of [folded,laptop]) {
      const filter=moving(48,dt,config);
      const live=play(filter,448,593-2*dt,dt,config);
      const before=filter.sample(593-dt,dt,config);
      assert.ok(before.fresh && !before.held);
      live.step=distance(before.eye,live.eye);
      live.eye=before.eye;
      const alone=windowEye();
      alone.restore(JSON.parse(JSON.stringify(filter.capture())));
      const edge=filter.sample(593,dt,config);
      assert.ok(edge.valid && edge.held && !edge.fresh);
      assert.equal(edge.age,193);
      const rest=rests(alone,593,dt,config,live);
      filter.receive(reading(560,-35),608,config);
      play(filter,593,615-dt,dt,config);
      const pending=filter.sample(615,dt,config);
      assert.ok(pending.held && !pending.fresh);
      assert.ok(distance(pending.eye,edge.eye)<=distance(rest,edge.eye),'An unconfirmed reading moved the held view');
      filter.receive(reading(593,-34),641,config);
      play(filter,615,641-dt,dt,config);
      const confirmed=filter.sample(641,dt,config);
      assert.ok(confirmed.fresh && !confirmed.held);
      assert.ok(distance(confirmed.eye,edge.eye)<=distance(rest,edge.eye));
    }
  });

  test('A late capture cannot advance a held view or interrupt a fresh successor at '+hz+' Hz',()=>{
    const filter=moving(170,dt,folded);
    const live=play(filter,570,620,dt,folded);
    filter.receive(reading(433,52),667,folded);
    const late=filter.sample(681,dt,folded);
    assert.ok(late.valid && !late.fresh && late.age>225);
    const alone=moving(170,dt,folded);
    play(alone,570,620,dt,folded);
    assert.deepEqual(late.eye,alone.sample(681,dt,folded).eye,'The latest delivery was stale before it reached the display');
    assert.ok(onGlass(late.eye,live.eye,folded)<=3);
    assert.equal(late.held,true);
    filter.receive(reading(500,60),680,folded);
    filter.receive(reading(467,-70),683,folded);
    const resumed=filter.sample(695,dt,folded);
    assert.equal(resumed.time,500);
    assert.ok(resumed.fresh && resumed.valid && !resumed.held);
    assert.ok(distance(resumed.eye,late.eye)<.31*14,'The return was a jump');
  });

  test('A reported loss is only a missing reading and an earlier loss cannot cancel recovery at '+hz+' Hz',()=>{
    const filter=moving(100,dt,folded);
    const missing=moving(100,dt,folded);
    const prev=filter.sample(514,dt,folded);
    missing.sample(514,dt,folded);
    filter.receive({time:433,valid:false},533,folded);
    const lost=filter.sample(547,dt,folded);
    assert.deepEqual(lost,missing.sample(547,dt,folded));
    assert.ok(lost.valid && lost.fresh && !lost.held && lost.eye.x>prev.eye.x);
    for(const f of [filter,missing])f.receive(reading(467,56),567,folded);
    filter.receive({time:434,valid:false},569,folded);
    const next=filter.sample(581,dt,folded);
    assert.deepEqual(next,missing.sample(581,dt,folded));
    assert.ok(next.valid && !next.held && next.fresh);
    assert.equal(next.time,467);
    assert.ok(distance(lost.eye,next.eye)<1.25*(56-48)/67*34,'The return was a jump');
  });

  test('A stale first delivery leaves both the eye and seat parked until usable data arrives at '+hz+' Hz',()=>{
    const filter=windowEye();
    const home=filter.reference(folded);
    filter.receive(reading(0,70),240,folded);
    const first=filter.sample(254,dt,folded);
    assert.deepEqual(first.eye,home);
    assert.deepEqual(filter.reference(folded),home);
    assert.ok(first.valid && first.held && !first.fresh);
    filter.receive(reading(100,70),270,folded);
    const resumed=filter.sample(284,dt,folded);
    assert.ok(resumed.fresh);
    assert.deepEqual(resumed.eye,home);
    assert.deepEqual(filter.reference(folded),home);
    for(let n=4;n<=30;n++) {
      const time=n*1000/30;
      filter.receive(reading(time,70),time+170,folded);
      filter.sample(time+184,dt,folded);
    }
    assert.equal(filter.reference(folded).x,70);
  });

  test('Alternating stale and usable displays preserve the seat transition and full travel at '+hz+' Hz',()=>{
    for(const delay of [175,190]) {
      const tracking=windowEye(),seat=windowEye();
      let n=0,prev,reference,held=0,crossing,peak=0,arrived,step=0;
      for(let frame=0;frame<4*hz;frame++) {
        const dispatch=frame*dt,now=dispatch+14;
        while(n*1000/30+delay<=dispatch) {
          const time=n++*1000/30;
          const fraction=Math.min(1,Math.max(0,(time-580)/790));
          const x=80*fraction*fraction*(3-2*fraction);
          tracking.receive(reading(time,x),time+delay,folded);
          seat.receive(reading(time,70),time+delay,folded);
        }
        const pose=tracking.sample(now,dt,folded);
        const fixed=seat.sample(now,dt,folded);
        const ref=seat.reference(folded);
        if(pose.valid && pose.age>225) {
          held++;
          assert.ok(pose.held && !pose.fresh);
          assert.ok(distance(pose.eye,prev.eye)<=step+1e-9,'A stale display sped the view up');
          assert.deepEqual(ref,reference);
        }
        if(prev)step=distance(pose.eye,prev.eye);
        if(prev)peak=Math.max(peak,distance(pose.eye,prev.eye));
        if(fixed.eye.x===70)arrived??=now;
        if(pose.eye.x>=40)crossing??=now;
        prev=pose;
        reference=ref;
      }
      if(delay===190)assert.ok(held>0);
      else assert.equal(held,0);
      assert.ok(arrived<1000,'Acquisition restarted on each missed display');
      assert.equal(reference.x,70);
      assert.ok(crossing-975<225+1000/30,'A short hold lost a camera interval');
      assert.ok(peak<2+80*1.5/790*(1000/30),'The first usable display jumped '+peak+' mm');
      assert.equal(prev.eye.x,80);
    }
  });

  test('Repeated late deliveries cannot postpone a return to the displayed seat at '+hz+' Hz',()=>{
    const filter=moving(100,dt,folded);
    const registered=filter.reference(folded);
    const live=play(filter,500,620,dt,folded);
    let duplicate,previous=live.eye.x,settled=false,rest,began;
    for(let n=13;n<90;n++) {
      const time=n*1000/30,arrival=time+260,now=arrival+14;
      for(const f of [filter,duplicate])f?.receive(reading(time,60),arrival,folded);
      const pose=filter.sample(now,dt,folded);
      if(duplicate)assert.deepEqual(duplicate.sample(now,dt,folded),pose);
      else if(now>1100) {
        duplicate=windowEye();
        duplicate.restore(JSON.parse(JSON.stringify(filter.capture())));
      }
      assert.ok(pose.held && !pose.fresh);
      assert.deepEqual(filter.reference(folded),registered);
      began??=now-dt;
      if(now<began+120)assert.ok(pose.eye.x>=previous && onGlass(pose.eye,live.eye,folded)<=3);
      else if(now<=500+1250)assert.deepEqual(pose.eye,rest??=pose.eye);
      else assert.ok(pose.eye.x<=previous && pose.eye.x>=registered.x);
      if(now>=500+2200) {
        assert.deepEqual(pose.eye,registered);
        settled=true;
      }
      previous=pose.eye.x;
    }
    assert.ok(settled);
  });

  test('A saved hold with no display timing remains valid through reacquisition at '+hz+' Hz',()=>{
    const filter=moving(100,dt,folded);
    for(const now of [660,800,820])filter.sample(now,dt,folded);
    const pose=filter.sample(840,dt,folded);
    assert.ok(pose.held && !pose.valid);
    const old=JSON.parse(JSON.stringify(filter.capture()));
    for(const added of ['priorArrival','path','approach','bridged','doubted','drawn','carry','pace','aim','stride'])delete old[added];
    old.lost={...old.shown};
    const duplicate=windowEye();
    duplicate.restore(old);
    for(let n=23;n<54;n++) {
      const time=n*1000/30,now=time+114;
      for(const f of [filter,duplicate])f.receive(reading(time,Math.min(75,n*4)),time+100,folded);
      assert.deepEqual(duplicate.sample(now,dt,folded),filter.sample(now,dt,folded));
      assert.deepEqual(duplicate.reference(folded),filter.reference(folded));
    }
  });

  for(const delay of [175,216,260]) {
    test('A 30 Hz stream delayed '+delay+' ms keeps display continuity at '+hz+' Hz',()=>{
      for(const config of [folded,laptop]) {
        const filter=windowEye();
        const reports=[];
        let arrival=-Infinity;
        for(let i=0;i<123;i++) {
          const time=i*1000/30;
          const latency=time<800||time>=1750 ? 110 : delay;
          const x=80*Math.max(0,Math.min(1,(time-580)/790));
          arrival=Math.max(arrival+1,time+latency);
          reports.push({sample:reading(time,x),arrival});
        }
        let i=0,prev,held=0,first=0,peak=0,lateMotion=0,restored,step=0,since,from;
        for(let frame=0;frame<4*hz;frame++) {
          const dispatch=frame*dt;
          while(i<reports.length && reports[i].arrival<=dispatch) {
            const {sample,arrival}=reports[i++];
            filter.receive(sample,arrival,config);
            restored?.receive(sample,arrival,config);
          }
          const now=dispatch+14;
          const pose=filter.sample(now,dt,config);
          if(!restored && now>1200) {
            restored=windowEye();
            restored.restore(JSON.parse(JSON.stringify(filter.capture())));
          } else if(restored) {
            assert.deepEqual(restored.sample(now,dt,config),pose);
            assert.deepEqual(restored.reference(config),filter.reference(config));
          }
          if(now>800) {
            const before=step;
            step=distance(pose.eye,prev.eye);
            if(pose.held) {
              held++;
              if(!prev.held) [since,from]=[now,prev.eye];
              assert.ok(step<=before+1e-9 && onGlass(pose.eye,from,config)<=3,'Late deliveries advanced the eye');
              if(now-since>=120) lateMotion+=step;
            }
            if(prev.held && !pose.held) first=Math.max(first,step-before);
            peak=Math.max(peak,step);
          }
          prev=pose;
        }
        assert.equal(lateMotion,0,'Late deliveries advanced the eye');
        if(delay+14>225) {
          assert.ok(held>hz*.7);
          assert.ok(first<.05*dt,'Jump on recovery '+first+' mm');
        } else assert.equal(held,0);
        assert.ok(peak<.42*dt,'Peak movement was '+peak+' mm');
        assert.equal(prev.eye.x,80);
        assert.ok(prev.valid && prev.fresh && !prev.held);
      }
    });
  }
}

test('A long absence stops softly, holds until 1250 ms and settles back to the registered seat by 2200 ms',()=>{
  const filter=moving(100,1000/60,folded);
  const live=play(filter,500,620,1000/60,folded);
  const seat=filter.reference(folded);
  assert.ok(live.eye.x>seat.x);
  let rest;
  for(const gap of [145,225,265,420,1250]) {
    const pose=filter.sample(500+gap,16,folded);
    assert.ok(pose.held && !pose.fresh);
    assert.ok(pose.eye.x>=live.eye.x && onGlass(pose.eye,live.eye,folded)<=3);
    if(gap>=265)assert.deepEqual(pose.eye,rest??=pose.eye);
  }
  const halfway=filter.sample(500+1725,16,folded);
  assert.ok(Math.abs(halfway.eye.x-(rest.x+seat.x)/2)<1e-9);
  assert.deepEqual(filter.sample(500+2200,16,folded).eye,seat);
});

const seated={
  Mac:{capture:30,display:60,delay:80,depth:42,seat:{x:0,y:0,z:0},config:{...laptop,gentle:true,headShare:.7,widthMm:290.53,heightMm:188.93}},
  Duo:{capture:60,display:120,delay:60,depth:10,seat:{x:-5,y:135,z:56},config:{...folded,gentle:true,headShare:.55,angle:123.3,eyeY:260,eyeZ:350}},
};
const ease=t=>.5-.5*Math.cos(Math.PI*Math.min(1,Math.max(0,t)));
const swell=t=>ease((t-900)/900);
const orbit=period=>t=>{
  const angle=2*Math.PI*(t-900)/period;
  return {x:130*swell(t)*Math.sin(angle),y:130*swell(t)*Math.cos(angle)};
};
const heads={
  still:()=>({}),
  'circle in 1.0 s':orbit(1000),
  'circle in 1.6 s':orbit(1600),
  'circle in 2.5 s':orbit(2500),
  sway:t=>({x:100*swell(t)*Math.sin(2*Math.PI*(t-900)/1500)}),
  'forward lean':t=>({z:-90*swell(t)*Math.sin(2*Math.PI*(t-900)/2400)}),
};

function watch({capture,display,delay,seat,config},head,{first=0,count=0,reported,moved}={},seconds=6) {
  const filter=windowEye(),dt=1000/display,views=[];
  let n=0;
  for(let i=0;i<seconds*display;i++) {
    const now=i*dt;
    for(;n*1000/capture+delay<=now;n++) {
      const time=n*1000/capture,{x=0,y=0,z=0}=head(time);
      const aside=moved && n>=first+count ? moved : 0;
      if(n<first || n>=first+count) {
        filter.receive({time,x:seat.x+x+aside,y:seat.y+y,z:seat.z+z,valid:true,world:true},now,config);
      } else if(reported) filter.receive({time,x:0,y:0,z:0,valid:false,world:true},now,config);
    }
    const {eye,held}=filter.sample(now,dt,config);
    views.push({...eye,held,now});
  }
  return views;
}

const turned=(views,i)=>Math.hypot(...['x','y','z'].map(axis=>views[i+1][axis]-2*views[i][axis]+views[i-1][axis]));

function ride(device,head,count,reported,starts=12) {
  const {capture,display,delay}=device,frame=1000/display;
  const seconds=(3000+starts*131+count*1000/capture+1600)/1000;
  const whole=watch(device,head,{},seconds);
  const pace=(views,i)=>distance(views[i+1],views[i]);
  const near=Math.round(50/frame);
  const slowest=i=>Math.min(...Array.from({length:2*near+1},(_,k)=>pace(whole,Math.min(whole.length-2,i-near+k))));
  const worst={jump:0,jolt:0,standing:0,apart:0};
  for(let k=0;k<starts;k++) {
    const first=Math.round((3000+k*131)*capture/1000);
    const views=watch(device,head,{first,count,reported},seconds);
    const from=Math.floor(first*display/capture),until=views.length-2;
    let usual=0,standing=0;
    for(let i=from;i<until;i++) usual=Math.max(usual,pace(whole,i));
    for(let i=from;i<until;i++) {
      worst.jump=Math.max(worst.jump,usual ? pace(views,i)/usual : pace(views,i));
      worst.jolt=Math.max(worst.jolt,usual ? turned(views,i)/usual/frame*1000/60 : turned(views,i));
      if(pace(views,i)<slowest(i)/3) standing+=frame;
    }
    worst.standing=Math.max(worst.standing,standing);
    const back=Math.ceil(((first+count)*1000/capture+delay+250)/frame);
    for(let i=back;i<until;i++) worst.apart=Math.max(worst.apart,distance(views[i],whole[i]));
  }
  return worst;
}

for(const [name,device] of Object.entries(seated)) for(const [movement,head] of Object.entries(heads))
  for(const count of [1,2,3,8]) for(const reported of [true,false]) {
    const cause=(reported ? 'lost face message' : 'missing camera frame')+(count>1 ? 's' : '');
    const brief=count<=3;
    test(`The ${name} view ${brief ? 'keeps its pace through' : 'slows and returns softly around'} ${count} ${cause}, head: ${movement}`,()=>{
      const {jump,jolt,standing,apart}=ride(device,head,count,reported);
      const found=`fastest ${jump.toFixed(3)}, sharpest ${jolt.toFixed(2)}, standing ${standing.toFixed(0)} ms, ${apart.toFixed(2)} mm apart after 250 ms`;
      if(movement==='still') return assert.ok(jump<.01 && jolt<.01 && apart<.05,found);
      assert.ok(jolt<=.55,'The view stopped or started within a frame: '+found);
      if(!brief) return assert.ok(standing<=count*1000/device.capture,'The view stood longer than the face was gone: '+found);
      assert.ok(standing<=1000/device.display+1e-9,'The view paused: '+found);
      assert.ok(jump<=1.25,'The view rushed: '+found);
      assert.ok(apart<=1,'The view was not back on the path: '+found);
    });
  }

for(const [name,device] of Object.entries(seated)) {
  const {capture,display,delay,depth,config}=device,viewer=config.eyeZ+device.seat.z;
  const glass=mm=>mm*depth/(viewer-depth);

  test(`A head that stops while its face is lost is not carried far past its place on the ${name}`,t=>{
    const settle=time=>({x:110*ease((time-2500)/500)}),home=watch(device,settle,{},5).at(-1).x;
    for(const count of [1,2,3,8]) {
      let past=0;
      for(let gone=-250;gone<=0;gone+=1000/capture) {
        const views=watch(device,settle,{first:Math.round((3000+gone)*capture/1000),count,reported:true},5);
        const end=views.at(-1).x;
        assert.ok(Math.abs(end-home)<.01);
        past=Math.max(past,...views.map(v=>v.x-end));
      }
      t.diagnostic(`${count} lost: ${past.toFixed(1)} mm of eye, ${glass(past).toFixed(2)} mm on the glass`);
      assert.ok(glass(past)<=3,`${count} lost readings carried the view ${glass(past)} mm past the head`);
    }
  });

  for(const gone of [1000,1800,3000]) test(`The ${name} view stops and returns softly when the face is away for ${gone} ms`,t=>{
    const count=Math.round(gone*capture/1000);
    const {jump,jolt}=ride(device,heads['circle in 1.6 s'],count,true,5);
    t.diagnostic(`fastest ${jump.toFixed(2)}, sharpest ${jolt.toFixed(2)}`);
    assert.ok(jump<=1.5 && jolt<=.35,`The return was abrupt: fastest ${jump}, sharpest ${jolt}`);
    const first=3*capture,views=watch(device,heads['circle in 1.6 s'],{first,count,reported:true},3+gone/1000+2);
    const start=views.find(v=>v.now>3000 && v.held).now;
    assert.ok(start>=3000+delay-1000/capture+145-1e-6);
    const resting=views.filter(v=>v.held && v.now>=start+120 && v.now<=3000+delay-1000/capture+1250);
    for(const {x,y,z} of resting) assert.deepEqual({x,y,z},{x:resting[0].x,y:resting[0].y,z:resting[0].z});
    const whole=watch(device,heads['circle in 1.6 s'],{},3+gone/1000+2);
    assert.ok(distance(views.at(-1),whole.at(-1))<.05);
  });

  test(`Another face at another place is not followed at once after a loss on the ${name}`,()=>{
    const head=heads['circle in 1.6 s'],first=3*capture;
    for(const count of [1,2,3]) {
      const gone=watch(device,head,{first,count:1000,reported:true});
      const other=watch(device,head,{first,count,reported:true,moved:90});
      const whole=watch(device,head);
      const seen=(first+count)*1000/capture+delay,confirmed=seen+1000/capture;
      for(const [i,view] of other.entries()) if(view.now<confirmed-1e-6)
        assert.ok(distance(view,gone[i])<1e-9,'One reading of another face moved the view');
      const usual=Math.max(...gone.slice(display*2,display*3).map((v,i,a)=>i ? distance(v,a[i-1]) : 0));
      for(let i=Math.ceil(seen*display/1000);i<other.length-1;i++) {
        assert.ok(distance(other[i+1],other[i])<=1.5*usual,'The view jumped to another face');
        assert.ok(turned(other,i)<=.3*usual,'The view left with a jolt of '+turned(other,i)/usual);
      }
      assert.ok(Math.abs(other.at(-1).x-whole.at(-1).x-90*config.headShare)<.5,'The confirmed face was never followed');
    }
  });
}
