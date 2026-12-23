import assert from 'node:assert/strict';
import test from 'node:test';
import { defaults, eyeFilter } from '../hologram/eye.js';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import { windowEye } from '../hologram/window-eye.js';

const config = {...defaults,mode:'duo',angle:126.05};
const dt = 1000/120;
const sample = (time,x) => ({time,valid:true,x,y:0,z:0});

test('registration after a render stall uses the oldest pose still fresh on the display',()=>{
  const seat={...config,auto:true};
  for(const [present,expected] of [[1419,314],[1420,279],[1430,279],[1440,283],[1488,null]]) {
    const viewer=presentationEye();
    for(const [time,y] of [[1000,54],[1017,19],[1034,23],[1051,26],[1068,29]]) {
      viewer.receive({...sample(time,0),y,z:y-160},time+40);
    }
    viewer.sample(present,dt,seat);
    const registered=viewer.reference(seat);
    if(expected===null) {
      assert.equal(registered,null);
    } else {
      assert.deepEqual(registered,{x:0,y:expected,z:expected-70});
      for(let n=0;n<30;n++){
        const time=1500+n*17;
        viewer.receive({...sample(time,0),y:-20,z:-95},time+40);
        viewer.sample(time+48,dt,seat);
      }
      assert.deepEqual(viewer.reference(seat),registered);
    }
  }
});

test('first registration eases from a displayed Duo preview and keeps the seat fixed during a lean',()=>{
  const seat={...config,auto:true};
  for(const manual of [false,true]){
    const filter=presentationEye();
    if(manual) filter.manual(seat);
    else filter.sample(80,dt,seat);
    let last={x:0,y:260,z:350};
    let restored;
    for(let k=0;k<75;k++){
      const now=100+dt*k;
      if(k%2===0){
        const incoming={...sample(now-48,k<32?0:72),y:-80,z:-170};
        filter.receive(incoming,now);
        restored?.receive(incoming,now);
      }
      const frame=filter.sample(now+8,dt,seat);
      const view=filter.reference(seat);
      assert.ok(last.y-view.y<4.3 && last.z-view.z<9);
      assert.deepEqual([frame.eye.y,frame.eye.z],[view.y,view.z]);
      if(k===0) assert.ok(view.y>259 && view.z>349);
      if(k>=30) assert.deepEqual(view,{x:0,y:180,z:180});
      if(restored){
        assert.deepEqual(restored.sample(now+8,dt,seat),frame);
        assert.deepEqual(restored.reference(seat),view);
      }
      if(k===8){
        restored=presentationEye();
        restored.restore(JSON.parse(JSON.stringify(filter.capture())));
      }
      last=view;
    }
  }
});

test('losing sight of a seated viewer and finding them on the other side does not teleport the camera',()=>{
  for (const factory of [presentationEye,eyeFilter]) for(const mirror of [false,true]) for(const hz of [60,120]) {
    const seat={...config,auto:true,mirror};
    const tick=1000/hz;
    const filter=factory();
    let prior, adopted;
    for(let i=0;i<=hz*2.5;i++){
      const now=i*tick;
      const back=now>=1500;
      if(i%(hz/60)===0) {
        const face={valid:now<620||back,world:true,time:now-70,x:back?-45:26,y:back?19:54,z:back?-95:-127};
        filter.receive(face,now);
        adopted?.receive(face,now);
      }
      const {eye,valid}=filter.sample(now+8,tick,seat);
      if (now>=750&&now<1450) assert.equal(valid,false);
      if (back) assert.ok(Math.hypot(eye.x-prior.x,eye.y-prior.y,eye.z-prior.z)<.47*tick);
      if(adopted) assert.deepEqual(adopted.sample(now+8,tick,seat).eye,eye);
      if(i===Math.floor(hz*1.6)) {
        adopted=factory();
        adopted.restore(JSON.parse(JSON.stringify(filter.capture())));
      }
      prior=eye;
    }
    assert.ok(Math.hypot(prior.x-(mirror?45:-45),prior.y-279,prior.z-255)<.001);
    if(filter.reference) assert.deepEqual(filter.reference(seat),{x:0,y:314,z:223});
  }
});

test('native view estimates a moving eye at presentation across normal and warm camera delivery',()=>{
  for (const [delay,rate,maxRms] of [[17,60,2],[75,60,5],[75,30,6],[96,30,9.5]]) {
    const eye=presentationEye();
    const position=t=>42*Math.sin(2*Math.PI*.7*t/1000);
    let sum=0, count=0;
    for(let frame=0;frame<1200;frame++) {
      const now=frame*dt;
      const time=now-delay;
      if(frame%(120/rate)===0) eye.receive(sample(time,position(time)+.19*Math.sin(2.73*frame)),now);
      const x=eye.sample(now+11,dt,config).eye.x;
      if (frame>120) {
        sum+=(x-position(now+11))**2;
        count++;
      }
    }
    assert.ok(Math.sqrt(sum/count)<maxRms,`${delay}ms, ${rate}Hz`);
  }
});

test('native prediction needs three agreeing camera samples and stops on a reversal, pause or loss',()=>{
  const eye=presentationEye();
  for(let i=0;i<6;i++){
    eye.receive(sample(i*17,5*i),i*17+75);
    eye.sample(i*17+84,17,config);
  }
  assert.ok(eye.sample(175,dt,config).eye.x>39);
  const warm=presentationEye();
  warm.restore(JSON.parse(JSON.stringify(eye.capture())));
  eye.receive(sample(102,18),177);
  assert.ok(eye.sample(185,17,config).eye.x<20);
  assert.ok(Math.abs(warm.sample(280,112,config).eye.x-25)<.1);
  warm.receive(sample(245,-24),320);
  assert.ok(Math.abs(warm.sample(330,40,config).eye.x+24)<.1);
  warm.receive({valid:false},334);
  assert.equal(warm.sample(340,dt,config).valid,false);
  for(let f=0;f<120;f++) warm.sample(340+f*dt,dt,config);
  assert.ok(Math.abs(warm.sample(1400,dt,config).eye.x)<.1);
});

test('a missing 30 Hz camera sample does not pull the viewpoint back during a steady right or left lean',()=>{
  for(const direction of [1,-1]) for(const age of [65,80,97,112]) {
    const filter=presentationEye();
    let previous=-Infinity;
    for(let tick=0;tick<32;tick++) {
      const now=tick*dt;
      if(tick%4===0 && tick!==24) filter.receive(sample(now-age,direction*(now*.31-48)),now);
      const x=direction*filter.sample(now+11,dt,config).eye.x;
      if(tick>17) assert.ok(x>=previous-.001,`age ${age} at tick ${tick}: ${x} after ${previous}`);
      previous=x;
    }
  }
});

test('a dropped camera frame and a spike in delivery delay preserve the direction at presentation',()=>{
  for(const direction of [-1,1]) for(const [initial,lag] of [[60,90],[90,60],[72,103],[50,82]]) {
    for(const fps of [60,90,120]) for(const ahead of [4,8,11,17,25,32,36]) {
      const filter=presentationEye();
      let previous=-Infinity, next=0;
      for(let n=0;n<=fps*.57;n++) {
        const now=n*1000/fps;
        while(next*1000/30+(next<9?initial:lag)<=now+.0001) {
          const t=next*1000/30;
          if(next!==9) filter.receive(sample(t,direction*(t*.31-64)),now);
          next++;
        }
        const x=direction*filter.sample(now+ahead,1000/fps,config).eye.x;
        if(n/fps>.29) assert.ok(x>=previous-.002,`${fps} fps, delay ${initial} → ${lag} at ${n} moved back from ${previous} to ${x}`);
        previous=x;
      }
    }
  }
});

test('short capture intervals before a missed frame do not shorten the 30 Hz delivery window',()=>{
  for(const direction of [-1,1]) for(const ahead of [11,17,32,36]) for(const jitter of [0,1,3,4,5]) {
    const filter=presentationEye();
    const at=i=>i*1000/30+({7:jitter,8:-jitter,10:jitter}[i]??0);
    let previous=-Infinity,next=0;
    for(let n=0;n<66;n++){
      const now=n*dt;
      while(at(next)+(next<9?60:90)<=now+.0001){
        const t=at(next);
        if(next!==9) filter.receive(sample(t,direction*(t*.25-64)),now);
        next++;
      }
      const x=direction*filter.sample(now+ahead,dt,config).eye.x;
      if(n>34) assert.ok(x>=previous-.002,`jitter ${jitter} ms, presentation ${ahead} ms, tick ${n} moved back from ${previous} to ${x}`);
      previous=x;
    }
  }
});

test('calibrated preview and a prepared scene agree on the first frame, discarding stale input',()=>{
  const current=presentationEye(), incoming=presentationEye();
  for (let f=0;f<10;f++) current.receive(sample(f*16,3*f),f*16+82);
  incoming.restore(JSON.parse(JSON.stringify(current.capture())));
  for(const s of [sample(90,60),sample(144,-30),sample(171,NaN),sample(258,48)]) incoming.receive(s,228);
  assert.deepEqual(incoming.sample(236,17,config),current.sample(236,17,config));
  incoming.reset();
  assert.equal(incoming.sample(250,17,config).eye.x,0);
});
test('a measured folded eye can lean past the manual controls without flattening the view',()=>{
  const filter=presentationEye();
  for(const x of [99,-90,79,-83]){
    filter.reset();
    for(let i=0;i<60;i++){
      filter.receive({time:i*17,valid:true,x,y:175,z:202},i*17+28);
      filter.sample(i*17+35,17,{...config,auto:true});
    }
    const expected={x,y:435,z:552};
    const measured=filter.sample(1040,dt,{...config,auto:true}).eye;
    for(const key of ['x','y','z']) assert.ok(Math.abs(measured[key]-expected[key])<1e-4);
    assert.deepEqual(filter.sample(1048,dt,config).eye,{x:Math.sign(x)*70,y:380,z:490});
  }
});

test('seated calibration holds through face loss, Recenter, and background scene activation',()=>{
  for (const [y,z] of [[314,223],[286,211],[327,157],[410,280],[485,245],[576,193]]) {
    const seat={...config,auto:true};
    const at=(time,x,dy=0,dz=0)=>({time,x,y:y-260+dy,z:z-350+dz,valid:true});
    const eye=presentationEye();
    eye.receive(at(0,0),76);
    assert.deepEqual(eye.sample(84,dt,seat).eye,{x:0,y,z});
    for(let f=1;f<=35;f++) {
      eye.receive(at(17*f,28,5,-9),17*f+76);
      eye.sample(17*f+84,17,seat);
    }
    const held=eye.sample(686,dt,seat).eye;
    assert.deepEqual(eye.reference(seat),{x:0,y,z});
    for(let f=0;f<26;f++) {
      eye.receive({valid:false},690+f*dt);
      const pose=eye.sample(698+f*dt,dt,seat);
      assert.equal(pose.valid,false);
      assert.deepEqual(pose.eye,held);
    }
    for(let f=0;f<=250;f++) eye.sample(920+f*dt,dt,seat);
    const rest=eye.sample(3020,dt,seat).eye;
    assert.ok(Math.hypot(rest.x,rest.y-y,rest.z-z)<.001);
    eye.reset(seat);
    const incoming=presentationEye();
    incoming.restore(JSON.parse(JSON.stringify(eye.capture())));
    for(let f=0;f<170;f++) {
      incoming.receive({valid:false},3030+f*dt);
      assert.deepEqual(incoming.sample(3038+f*dt,dt,seat).eye,rest);
      assert.deepEqual(incoming.reference(seat),{x:0,y,z});
    }
    incoming.receive(at(4400,0,8,4),4476);
    for(let f=0;f<58;f++) incoming.sample(4484+f*dt,dt,seat);
    const latest=incoming.sample(4970,dt,seat).eye;
    assert.deepEqual(incoming.reference(seat),{x:0,y:y+8,z:z+4});
    assert.ok(Math.hypot(latest.x,latest.y-y-8,latest.z-z-4)<.001);
    incoming.reset({...seat,eyeY:300});
    assert.deepEqual(incoming.sample(4980,dt,seat).eye,{x:0,y:260,z:350});
  }
});

test('a newly centered vault and eye glide together and preserve their blend through adoption',()=>{
  const filter=presentationEye();
  const seat={...config,auto:true};
  filter.receive({time:0,x:0,y:54,z:-127,valid:true},76);
  filter.sample(84,8,seat);
  filter.reset(seat);
  let before=filter.reference(seat);
  assert.deepEqual(before,{x:0,y:314,z:223});
  let adopted;
  for(let i=0;i<55;i++){
    const now=500+8*i;
    if(i%2===0) {
      const pose={time:now-70,x:0,y:26,z:-139,valid:true};
      filter.receive(pose,now);
      adopted?.receive(pose,now);
    }
    const current=filter.sample(now+8,8,seat);
    const reference=filter.reference(seat);
    assert.deepEqual(current.eye,reference);
    assert.ok(before.y>=reference.y && before.y-reference.y<1.41);
    if(i===0) assert.ok(314-reference.y<.1);
    if(adopted) {
      assert.deepEqual(adopted.sample(now+8,8,seat),current);
      assert.deepEqual(adopted.reference(seat),reference);
    }
    if(i===8) {
      adopted=presentationEye();
      adopted.restore(JSON.parse(JSON.stringify(filter.capture())));
    }
    before=reference;
  }
  assert.deepEqual(before,{x:0,y:286,z:211});
});

for(const [view,response] of [
  ['A calibrated view',{}],['A folded world',{viewResponse:'window'}],['The depth check',{viewResponse:'window',instrument:true}],
]) test(view+' keeps its parked viewing point through an off-center Stop, manual preview, warm adoption and Start',()=>{
  for(const mirror of [true,false]) {
    const seat={...config,...response,auto:true,mirror};
    const filter=presentationEye();
    for(let i=0;i<54;i++) {
      filter.receive({...sample(i*17,38),y:54,z:-127},i*17+50,seat);
      filter.sample(i*17+60,17,seat);
    }
    const held=filter.sample(971,dt,seat).eye;
    assert.ok(Math.abs(held.x-(mirror?-38:38))<1e-5);
    filter.receive({valid:false},990);
    assert.deepEqual(filter.manual(seat),held);
    assert.deepEqual(filter.manual(seat),held);
    const dragged={...seat,eyeX:42};
    const target={x:42,y:314,z:223};
    assert.deepEqual(filter.manual(dragged),target);
    const prepared=presentationEye();
    prepared.restore(JSON.parse(JSON.stringify(filter.capture())));
    prepared.reset(seat);
    for(let i=0;i<58;i++) assert.deepEqual(prepared.sample(1100+i*dt,dt,seat).eye,target);
    for(let i=0;i<20;i++){
      prepared.receive({...sample(1600+i*17,-11),y:26,z:-139},1660+i*17,seat);
      const frame=prepared.sample(1670+i*17,17,seat);
      if(!i) assert.ok(Math.abs(frame.eye.x-42)<1 && Math.abs(frame.eye.y-314)<1 && Math.abs(frame.eye.z-223)<1);
    }
    assert.deepEqual(prepared.manual(seat),{x:mirror?11:-11,y:286,z:211});
    assert.equal(prepared.manual({...seat,manualSide:true}).x,0);
  }
});

test('The depth check follows the head through the same filter as the worlds, at full travel',()=>{
  const world={...config,auto:true,tabletop:true,viewResponse:'window'};
  const check={...world,instrument:true};
  const rings=presentationEye(),folded=windowEye();
  const lean=t=>62*Math.min(1,Math.max(0,(t-900)/420))**2*(3-2*Math.min(1,Math.max(0,(t-900)/420)));
  let n=0,last;
  for(let i=0;i<360;i++) {
    const now=i*dt;
    while(n*1000/30+88<=now) {
      const time=n*1000/30;
      const reading={time,valid:true,x:lean(time)+.31*Math.sin(n*2.1),y:140+.22*Math.cos(n*1.7),z:30+.4*Math.sin(n*2.9)};
      rings.receive(reading,now,check);
      folded.receive(reading,now,world);
      n++;
    }
    last=rings.sample(now+8,dt,check);
    assert.deepEqual(last,folded.sample(now+8,dt,world));
  }
  assert.ok(Math.abs(last.eye.x-62)<.5,'A 62 mm lean showed '+last.eye.x+' mm');
});

test('Opening or leaving the depth check registers the seat where the viewer sits now',()=>{
  const world={...config,auto:true,tabletop:true,viewResponse:'window',gentle:true,headShare:.55};
  const check={...world,instrument:true,gentle:false};
  const viewer=presentationEye();
  let n=0;
  const settle=(settings,y)=>{
    for(const end=n+60;n<end;n++) {
      viewer.receive({...sample(n*17,0),y},n*17+50,settings);
      viewer.sample(n*17+58,17,settings);
    }
    return viewer.reference(settings);
  };
  assert.equal(settle(world,20).y,280);
  assert.equal(settle(world,60).y,280);
  assert.equal(settle(check,60).y,320);
  assert.equal(settle(check,-10).y,320);
  const copy=presentationEye();
  copy.restore(JSON.parse(JSON.stringify(viewer.capture())));
  assert.equal(copy.sample(n*17+40,17,check).valid,true);
  assert.equal(copy.reference(check).y,320);
  assert.equal(settle(world,-10).y,250);
});

test('A Side control moves the eye of a parked view and never its seat',()=>{
  const world={...config,auto:true,tabletop:true,viewResponse:'window',eyeX:34};
  const preview=presentationEye();
  assert.deepEqual(preview.manual(world),{x:34,y:260,z:350});
  assert.deepEqual(preview.reference(world),{x:0,y:260,z:350});
  const viewer=presentationEye(),live={...world,eyeX:0};
  for(let i=0;i<54;i++) {
    viewer.receive({...sample(i*17,-18),y:54,z:-127},i*17+50,live);
    viewer.sample(i*17+60,17,live);
  }
  const seat=viewer.reference(live);
  assert.deepEqual(seat,{x:-18,y:314,z:223});
  for(const eyeX of [0,34,-52]) {
    assert.equal(viewer.manual({...live,eyeX}).x,eyeX||-18);
    assert.deepEqual(viewer.reference({...live,eyeX}),seat);
  }
  assert.deepEqual(viewer.sample(4000,dt,live).eye,{x:-52,y:314,z:223});
  assert.deepEqual(viewer.reference(live),seat);
});

test('slow measured leans track the viewing eye without extrapolating submillimetre noise',()=>{
  for (const rate of [30,60]) for (const lag of [55,75,98]) {
    for (const speed of [0,-.022,.022,-.045,.045]) {
      const filter=presentationEye();
      const at=i=>1000*i/rate+2.8*Math.sin(.91*i);
      const position=t=>speed*(t-1000);
      let next=0,sum=0,count=0;
      for(let i=0;i<240;i++){
        const now=i*dt;
        while(at(next)+lag+4.2*Math.cos(next*.416)<=now) {
          const time=at(next);
          const noise=.3*(.74*Math.sin(1.27*next)+.44*Math.cos(3.32*next)+.26*Math.sin(10.37*next));
          filter.receive(sample(time,position(time)+noise),now);
          next++;
        }
        const x=filter.sample(now+12,dt,config).eye.x;
        if(i>=60){
          sum+=(x-position(now+12))**2;
          count++;
        }
      }
      const rms=Math.sqrt(sum/count);
      assert.ok(rms < (speed===0 ? .14 : 1.5), `${speed} mm/ms at ${rate} Hz, delay ${lag} ms, RMS ${rms}`);
    }
  }
});

test('A hand across the folded camera holds the calibrated picture without claiming a tracked face',()=>{
  const seat={...config,auto:true,tabletop:true};
  for(const factory of [presentationEye,eyeFilter]) for(const mirror of [false,true]){
    seat.mirror=mirror;
    const filter=factory();
    let prior;
    for(let n=0;n<=90;n++){
      filter.receive({...sample(n*16,n<8 ? 0:37),y:54,z:-127,world:true},n*16+89);
      prior=filter.sample(n*16+101,16,seat).eye;
    }
    const held={...prior};
    assert.ok(Math.abs(held.x)>36);
    for(let ms=16;ms<2350;ms+=16){
      filter.receive({valid:false},1529+ms);
      const result=filter.sample(1541+ms,16,seat);
      assert.equal(result.valid,false);
      const {eye}=result;
      if(ms<1210) assert.deepEqual(eye,held);
      assert.ok(Math.abs(eye.x)<=Math.abs(prior.x)+1e-8);
      assert.ok(Math.abs(eye.x-prior.x)<1.1);
      prior=eye;
    }
    assert.ok(Math.hypot(prior.x,prior.y-314,prior.z-223)<.001);
  }
});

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
    assert.ok(Math.sqrt(squared/count)<(lag<100 ? 4:5.6));
    assert.ok(Math.sqrt(jerk/count)<.8);
    assert.ok(worst<4.6);
  }
});
test('A second hand crossing during reacquisition freezes the displayed pose, then returns without chasing the missing face',()=>{
  const seat={...config,auto:true,tabletop:true};
  for(const factory of [presentationEye,eyeFilter]) for(const mirror of [false,true]){
    seat.mirror=mirror;
    let filter=factory();
    let prior;
    for(let n=0;n<=230;n++){
      const miss=n>=52 && n<67 || n>=74;
      const input=miss ? {valid:false} : {...sample(n*16,n<67?37:-90),y:54,z:-127,world:true};
      filter.receive(input,n*16+89);
      const {eye,valid}=filter.sample(n*16+101,16,seat);
      if (n===73) assert.ok(Math.abs(eye.x)>7 && Math.sign(eye.x)===(mirror?-1:1));
      if (n>=74) {
        assert.equal(valid,false);
        if(n<147) assert.deepEqual(eye,prior);
        assert.ok(Math.abs(eye.x)<=Math.abs(prior.x)+1e-6);
        assert.ok(Math.abs(eye.x-prior.x)<1);
      }
      if(n===106) {
        const next=factory();
        next.restore(JSON.parse(JSON.stringify(filter.capture())));
        filter=next;
      }
      prior=eye;
    }
    assert.ok(Math.abs(prior.x)<.001);
  }
});

test('Brief face offsets do not throw the background across a still seated view',()=>{
  const seat={...config,auto:true,tabletop:true};
  for(const rate of [30,60]) for(const axis of ['x','y','z']) for(const sign of [-1,1]){
    const filter=presentationEye();
    let copy,last=0,peak=0,step=0,source=0;
    for(let tick=0;tick<=440;tick++){
      const now=tick*dt;
      if(tick%(120/rate)===0){
        const phase=source++%41;
        const shift=phase===14 ? 2 : phase===15 ? 4 : phase===27 ? 19 : 0;
        const pose={...sample(now-(rate===30?96:72),0),y:-8,z:-159,world:true};
        pose[axis]+=sign*(shift+.18*Math.sin(1.7*source));
        filter.receive(pose,now);
        copy?.receive(pose,now);
        if(source===16){
          copy=presentationEye();
          copy.restore(JSON.parse(JSON.stringify(filter.capture())));
        }
      }
      const frame=filter.sample(now+11,dt,seat);
      if(copy) assert.deepEqual(copy.sample(now+11,dt,seat),frame);
      const displacement=frame.eye[axis]-({x:0,y:252,z:191})[axis];
      peak=Math.max(peak,Math.abs(displacement));
      step=Math.max(step,Math.abs(displacement-last));
      last=displacement;
    }
    assert.ok(peak<1.1 && step<.45,`${axis} at ${rate} Hz moved ${peak} mm with a ${step} mm frame`);
  }
});

test('Starting a lean from rest keeps the full travel at both camera rates',()=>{
  const seat={...config,auto:true,tabletop:true};
  for (const rate of [30,60]) for (const direction of [-1,1]) for(const speed of [.023,.17]) {
    const eye=presentationEye();
    const finish=700+80/speed;
    const position=t=> {
      const u=t-finish;
      if(u<=-180) return Math.max(0,t-700)*speed;
      return 80-speed*Math.max(0,180-u)**2/720;
    };
    let peak=0,settled=0,squared=0,count=0,started=Infinity;
    for(let tick=0;tick<620;tick++){
      const now=tick*dt;
      if(tick%(120/rate)===0){
        const t=now-(rate===30 ? 96 : 72);
        eye.receive({...sample(t,direction*position(t)),y:-8,z:-159,world:true},now);
      }
      const x=direction*eye.sample(now+11,dt,seat).eye.x;
      if(x>.08) started=Math.min(started,now);
      if(now>940 && now<finish-180){
        squared+=(x-position(now+11))**2;
        count++;
      }
      peak=Math.max(peak,x);
      settled=x;
    }
    assert.ok(started<=850 && peak<85,`start ${started}, peak ${peak}`);
    assert.ok(Math.abs(settled-80)<.01);
    assert.ok(Math.sqrt(squared/count)<(speed>.1 ? 4 : 1.5),`${speed} at ${rate}: ${Math.sqrt(squared/count)}`);
  }
});

test('A long display stall cannot force a jump to the newest eye or change its seat',()=>{
  const seat={...config,auto:true,tabletop:true};
  const eye=presentationEye();
  for(let k=0;k<22;k++){
    eye.receive({...sample(k*17,0),y:-8,z:-159},k*17+70);
    eye.sample(k*17+82,17,seat);
  }
  for(let k=22;k<30;k++) eye.receive({...sample(k*17,(k-21)*4),y:-8,z:-159},k*17+70);
  assert.ok(eye.sample(29*17+82,136,seat).eye.x<=9.1);
  assert.deepEqual(eye.reference(seat),{x:0,y:252,z:191});
});

test('A sharp stop after a lean settles without a second sweep in the opposite direction',()=>{
  const seat={...config,auto:true,tabletop:true};
  for(const rate of [30,60]) for(const direction of [-1,1]) for(const noise of [0,.09]){
    const filter=presentationEye();
    let seen=0,last,start=0,reversal=0;
    const lag=rate===30 ? 96 : 72;
    for(let k=0;k<285;k++){
      const now=k*dt,time=now-lag;
      if(k%(120/rate)===0){
        const target=Math.min(80,Math.max(0,time-700)*.17);
        if(target===80) {
          if(!seen) start=now;
          seen++;
        }
        filter.receive({...sample(time,direction*target+noise*Math.cos(k*1.17)),y:-8,z:-159},now);
      }
      const x=direction*filter.sample(now+11,dt,seat).eye.x;
      if(seen>=2) {
        reversal=Math.max(reversal,80-x);
        if(now-start>135) assert.ok(Math.abs(x-80)<1,`${rate} Hz after ${now-start} ms: ${x}`);
      }
      last=x;
    }
    assert.ok(reversal<1.4 && Math.abs(last-80)<.16,`${rate} Hz, recoil ${reversal}`);
  }
});

test('A stray first face after an occlusion cannot reset the seated view or seed the predictor',()=>{
  const seat={...config,auto:true,tabletop:true};
  for(const rate of [30,60]) for(const axis of ['x','y','z']) for(const loss of [true,false]){
    let filter=presentationEye();
    let prior,copy;
    const cadence=120/rate;
    for(let k=0;k<240;k++){
      const now=k*dt, time=now-94;
      if(k%cadence===0) {
        const face={...sample(time,0),y:-8,z:-159};
        if(k===120) face[axis]+=22;
        const lost=k>=96 && k<120;
        if(!lost || loss) {
          const data=lost ? {valid:false,time} : face;
          filter.receive(data,now);
          copy?.receive(data,now);
        }
      }
      const view=filter.sample(now+18,dt,seat);
      if(k===95) prior=view.eye;
      if(k>=120) assert.ok(Math.abs(view.eye[axis]-prior[axis])<.25,`${axis} at ${rate} Hz frame ${k}: ${view.eye[axis]-prior[axis]}`);
      if(copy) assert.deepEqual(copy.sample(now+18,dt,seat),view);
      if(k===120){
        copy=presentationEye();
        copy.restore(JSON.parse(JSON.stringify(filter.capture())));
      }
      if(k>=120+2*cadence) assert.equal(view.valid,true);
    }
  }
});
