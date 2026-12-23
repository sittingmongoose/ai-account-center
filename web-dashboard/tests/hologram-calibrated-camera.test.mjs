import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import { windowEye } from '../hologram/window-eye.js';
import { createProjection, defaults, projectedPan } from '../hologram/projection.js';
import { viewer } from './fixtures/hologram-viewer.mjs';

const folded = {
  config: {...defaults, mode:'duo', auto:true, tabletop:true, viewResponse:'window', angle:125.83,
    bendRadius:3.1*360/(Math.PI*(180-125.83))},
  seat: {x:-4.915, y:228.352, z:142.099},
  size: {width:669, height:951, bufferWidth:1878, bufferHeight:2670},
  foreground: 10,
  lean: .5,
  steadied: 0,
  rate: 60,
};
const desktop = {
  config: {...defaults, window:true, auto:true, eyeY:0, eyeZ:550, widthMm:290.53, heightMm:188.8445},
  seat: {x:0, y:0, z:550},
  size: {width:1280, height:832, bufferWidth:2560, bufferHeight:1664},
  foreground: 42,
  lean: 1.5,
  steadied: .5,
  rate: 30,
};
const ease = t => .5-.5*Math.cos(Math.PI*Math.min(1,Math.max(0,t)));
const diff = a => a.slice(1).map((v,i)=>v-a[i]);
const peak = a => Math.max(...a.map(Math.abs));
const rms = a => Math.sqrt(a.reduce((s,x)=>s+x*x,0)/a.length);
const range = a => Math.max(...a)-Math.min(...a);
const within = (rows,start,end) => rows.filter(r=>r.now>=start && r.now<end);
const grown = lean => 1.12**(-lean/150);
const settling = 3750;
const onGlass = ({growth=1},...at) => new Vector3(...at).divideScalar(growth);

function replay(device,hz,motion,{gentle=true,noise=false,event,seconds=5}={}) {
  const {seat,size,rate,foreground} = device;
  const config = {...device.config,gentle};
  const projection = createProjection();
  const direct = windowEye();
  let native = presentationEye();
  const rows = [];
  const dt = 1000/hz;
  let capture=0, index=0, lastTime;
  for (let i=0;i<=seconds*hz;i++) {
    const now=i*dt;
    while (true) {
      const fps=capture>=1550 && capture<2490 ? rate/2 : rate;
      const physical=capture+2.6*Math.sin(index*.81);
      const time=physical+1.3*Math.sin(index*1.73);
      const delivery=physical+(config.window ? 52 : 74)+(fps<rate ? 15 : 0)
        +7*Math.sin(index*.93)+4*Math.cos(index*1.36);
      if (delivery>now) break;
      const [x,y,z]=motion(physical);
      const jitter=noise ? (config.window ? 1.6 : 1) : 0;
      const sample={time,valid:true,world:true,
        x:seat.x-config.eyeX+x+jitter*.55*Math.sin(1.88*index),
        y:seat.y-config.eyeY+y+jitter*.38*Math.sin(1.29*index),
        z:seat.z-config.eyeZ+z+jitter*.62*Math.sin(.74*index)};
      if (event?.(sample,physical,lastTime)!==false) {
        direct.receive(sample,delivery,config);
        native.receive(sample,delivery,config);
        if (!sample.valid) {
          const prepared=presentationEye();
          prepared.restore(JSON.parse(JSON.stringify(native.capture())));
          native=prepared;
        }
      }
      lastTime=time;
      capture+=1000/fps;
      index++;
    }
    const pose=direct.sample(now,dt,config);
    assert.deepEqual(native.sample(now,dt,config),pose);
    if (now<800) continue;
    assert.deepEqual(native.reference(config),seat);
    if (pose.held && !pose.valid) assert.equal(pose.fresh,false);
    const [view]=projection.update({...size,config,eye:pose.eye});
    const left=new Vector3(-10,40,foreground).project(view.camera);
    const right=new Vector3(10,40,foreground).project(view.camera);
    assert.ok(Math.abs(left.x)<1 && Math.abs(right.x)<1 && Math.abs(left.y)<1);
    rows.push({...pose,now,px:left.x*view.width/2,py:left.y*view.height/2,width:(right.x-left.x)*view.width/2});
  }
  return rows;
}

function turn(t) {
  return [-64*ease((t-450)/500),-48*ease((t-870)/510)+96*ease((t-1380)/800)-96*ease((t-2180)/800),0];
}
const facing=({config,seat},path)=>{
  const {offset}=viewer(config,seat);
  return t=>offset(...path(t));
};

for (const device of [folded,desktop]) for (const hz of [120,60]) {
  const {rate,seat,config}=device;
  const frameScale=120/hz;
  const sight=viewer(config,seat);
  const clock=rate+' to '+rate/2+' to '+rate+' Hz camera on '+hz+' Hz display';
  test('A vertical reversal keeps the left offset through a noisy '+clock,t=>{
    const place=config.window ? device : {...device,seat:{...seat,y:300,z:250}};
    const {read}=viewer(config,place.seat), climb=r=>read(r.eye).climb;
    const baseline=replay(place,hz,()=>[0,0,0])[0];
    const lowRateNoise=[];
    for (const gentle of [true,false]) {
      const clean=replay(place,hz,facing(place,turn),{gentle});
      const noisy=replay(place,hz,facing(place,turn),{gentle,noise:true});
      const leg=within(noisy,1350,3250);
      const resting=replay(place,hz,()=>[0,0,0],{gentle,noise:true});
      const positions=leg.map(r=>r.py);
      const speed=diff(positions);
      const acceleration=diff(speed);
      const jerk=diff(acceleration);
      const latency=leg.find(r=>climb(r)>=0).now-1780;
      const drift=r=>Math.hypot(r.px-baseline.px,r.py-baseline.py);
      const slow=within(resting,1700,2500);
      const noise=slow.map(drift);
      lowRateNoise.push({rms:rms(noise),peak:peak(noise)});
      const fixed=within(clean,1350,3250).map(r=>r.eye.x);
      const metrics={gentle,left:place.seat.x-fixed[0],drift:range(fixed),cross:range(leg.map(r=>r.eye.x)),
        latency,travel:range(positions),speed:peak(speed),accel:peak(acceleration),jerk:rms(jerk),noise:rms(resting.map(drift)),
        move:range(leg.map(climb)),turnBack:leg.find(r=>r.now>2300 && climb(r)<=0).now-2580,
        lean:peak(clean.map(r=>read(r.eye).lean))};
      t.diagnostic(JSON.stringify(metrics));
      assert.ok(leg.every(r=>r.valid && r.fresh && !r.held));
      assert.ok(metrics.drift<.001 && metrics.lean<.5 && metrics.cross<(gentle ? 1 : 2));
      const lateral=64*(gentle ? (config.window ? .49 : .32) : 1);
      assert.ok(Math.abs(metrics.left-lateral)<.01);
      assert.ok(Math.abs(metrics.move-1.5*lateral)<3 && metrics.travel>35);
      assert.ok([metrics.latency,metrics.turnBack].every(ms=>ms>0 && ms<150));
      assert.ok(metrics.speed<.03*metrics.travel*frameScale);
      assert.ok(metrics.accel<.25*metrics.speed*frameScale);
      assert.ok(metrics.jerk<.1*metrics.speed*frameScale);
      assert.ok(metrics.noise<(gentle ? .25 : .5));
      const steps=slow.slice(1).map((r,i)=>Math.hypot(r.px-slow[i].px,r.py-slow[i].py));
      assert.ok(peak(steps)<1);
      const target=clean.at(-1);
      assert.ok(rms(within(noisy,3600,4900).map(r=>Math.hypot(r.px-target.px,r.py-target.py)))<(gentle ? .25 : .5));
    }
    t.diagnostic(JSON.stringify({lowRateNoise}));
    const [gentle,full]=lowRateNoise;
    assert.ok(gentle.rms<.25 && gentle.peak<.5);
    assert.ok(gentle.rms<.55*full.rms && gentle.peak<.55*full.peak);
  });

  test('One lost reading during a rise is drawn like a missing one and keeps the view moving on a '+clock,t=>{
    const rise=time=>[-62*ease((time-500)/500),Math.max(-64*ease((time-820)/560),Math.min(64,(time-2080)*.16)),0];
    for (const gentle of [true,false]) {
      const trials=[],drawn={};
      for (const loss of ['clean','drop','invalid']) {
        let missed=false;
        const rows=replay(device,hz,rise,{gentle,noise:true,event(sample,time,lastTime){
          if (missed || time<1950) return;
          missed=true;
          if (loss==='drop') return false;
          if (loss==='invalid') {
            sample.valid=false;
            if (config.window) sample.time=lastTime;
          }
        }});
        const leg=within(rows,1850,2550);
        drawn[loss]=rows;
        const positions=leg.map(r=>r.py);
        const speeds=diff(positions);
        assert.ok(speeds.every(v=>v<=0));
        trials.push({loss,lag:leg.find(r=>r.eye.y>=seat.y).now-2080,
          held:leg.filter(r=>r.held).length,
          peak:peak(speeds),accel:peak(diff(speeds)),jerk:rms(diff(diff(speeds))),travel:range(positions)});
      }
      t.diagnostic(JSON.stringify({gentle,trials}));
      const [clean,drop,invalid]=trials;
      assert.equal(clean.held,0);
      assert.equal(drop.held,0);
      assert.ok(drop.lag<=clean.lag+2000/rate);
      assert.deepEqual(drawn.invalid,drawn.drop);
      assert.equal(invalid.held,0);
      assert.ok(invalid.peak<=1.25*clean.peak && invalid.accel<clean.peak);
      assert.ok(invalid.jerk<clean.peak*.2);
      assert.ok(Math.abs(invalid.travel-clean.travel)<1);
    }
  });

  for (const gap of [0,700]) test('A still view rejects a stray return after '+(gap ? 'a long gap' : 'one invalid capture')+' on a '+clock,t=>{
    for (const step of [0,18]) {
      let count=0,first;
      const rows=replay(device,hz,()=>[0,0,0],{event(sample,time){
        if (time<1850-gap) return;
        if (count && time<1850) return false;
        count++;
        if (count===1) sample.valid=false;
        if (count===2) {
          first=sample.time;
          sample.x+=step;
        }
      }});
      const drift=range(rows.map(r=>r.px));
      t.diagnostic(JSON.stringify({gap,step,drift}));
      assert.ok(drift<.001,`Unconfirmed reading moved the marker by ${drift} pixels`);
      assert.equal(rows.some(r=>r.time===first),!step && !gap);
      assert.ok(rows.at(-1).time>first && rows.at(-1).fresh);
      assert.equal(rows.some(r=>!r.valid),gap>0);
    }
  });

  test('A long gap settles to calibration and a second loss cannot skip the return on a '+clock,()=>{
    for (const secondLoss of [false,true]) {
      let interrupted=false;
      const motion=time=>[time<3900 ? -64*ease((time-400)/450) : 68,0,0];
      const rows=replay(device,hz,motion,{gentle:false,event(sample,time){
        if (time>=1300 && time<3900) return false;
        if (secondLoss && !interrupted && time>=4040) {
          interrupted=true;
          sample.valid=false;
        }
      }});
      const held=within(rows,1850,2450);
      assert.ok(held.every(r=>r.held && !r.valid && Math.abs(r.eye.x-seat.x+64)<.01));
      const settling=within(rows,2450,3900);
      assert.ok(diff(settling.map(r=>r.eye.x)).every(v=>v>=0));
      assert.ok(new Vector3().copy(settling.at(-1).eye).distanceTo(seat)<1e-9);
      const back=within(rows,3900,4950);
      assert.equal(interrupted,secondLoss);
      assert.ok(back.every(r=>r.now<=4100 || r.valid && !r.held),'A second loss interrupted the return');
      assert.ok(peak(diff(back.map(r=>r.eye.x)))<.46*1000/hz);
      assert.ok(Math.abs(back.at(-1).eye.x-seat.x-68)<.001);
    }
  });

  test('A physical approach and retreat move the view by the gain of the screen, and a retreat returns to the same picture on a '+clock,t=>{
    const toward=config.window ? 125 : 32;
    const away=config.window ? 145 : 70;
    const lean=time=>-toward*ease((time-900)/420)+(toward+away)*ease((time-1670)/1100)-away*ease((time-3360)/700);
    const radial=facing(device,time=>[0,0,lean(time)]);
    for (const gentle of [true,false]) {
      const rows=replay(device,hz,radial,{gentle,seconds:4.75+settling/1000});
      const states=[850,1650,3300].map(time=>rows.find(r=>r.now>=time)).concat(rows.at(-1));
      const [base,near,far,home]=states;
      const place=rows.map(r=>sight.read(r.eye));
      const metrics={gentle,approach:sight.read(near.eye).lean,retreat:sight.read(far.eye).lean,near:near.width-base.width,
        far:far.width-base.width,end:home.width-base.width,transverse:peak(place.map(p=>Math.hypot(p.side,p.climb))),
        accel:peak(diff(diff(rows.map(r=>r.width))))};
      t.diagnostic(JSON.stringify(metrics));
      assert.ok(metrics.near>3 && metrics.far<-7 && Math.abs(metrics.end)<.001);
      assert.ok(metrics.transverse<.5 && metrics.accel<.15*frameScale**2);
      const gain=gentle ? device.lean : 1, lag=.01+(gentle ? device.steadied : 0)*1.5;
      assert.ok(Math.abs(metrics.approach+gain*toward)<lag && Math.abs(metrics.retreat-gain*away)<lag);
      for (const [{eye},lean] of [[near,-toward],[far,away],[home,0]]) {
        const [nearest,farthest]=[1.51,-1.51].map(rest=>grown(lean+rest));
        if (config.window || !gentle) assert.equal(eye.growth,undefined);
        else if (lean) assert.ok(eye.growth>=nearest && eye.growth<=farthest,`${lean} mm grew the world ${eye.growth} times`);
        else assert.ok(Math.abs(eye.growth-1)<1e-9,`The seat left the world ${eye.growth} times its size`);
      }
    }
  });
}

const air={...desktop,config:{...desktop.config,headShare:.3675}};

test('Laptop travel steadies the ground in a sideways pass without turning sideways motion into zoom',t=>{
  const side=t=>[108*ease((t-810)/930),-44*ease((t-810)/930),0];
  const base=replay(desktop,60,side);
  const tuned=replay(air,60,side);
  const origin=base[0];
  const report={};
  for (const axis of ['x','y']) {
    const scale=range(tuned.map(r=>r.eye[axis]))/range(base.map(r=>r.eye[axis]));
    report[axis]=scale;
    assert.ok(scale>.70 && scale<.81,'Travel fraction '+axis+' '+scale);
  }
  for(const row of tuned){
    assert.equal(row.eye.z,origin.eye.z);
    assert.ok(Math.abs(row.width-origin.width)<1e-8);
  }
  const travel=a=>Math.hypot(a.at(-1).px-a[0].px,a.at(-1).py-a[0].py);
  report.glassSide=travel(tuned)/travel(base);
  assert.ok(Math.abs(report.glassSide-.75)<.001);
  assert.deepEqual(replay(air,60,side,{gentle:false}),replay(desktop,60,side,{gentle:false}));
  t.diagnostic(JSON.stringify(report));
});

test('Laptop Gentle deepens the near and far change of the real viewing distance by its gain and leaves the glass fixed across every world',t=>{
  const path=time=>[0,0,-120*ease((time-820)/1000)+240*ease((time-2510)/1560)];
  const real=replay(air,60,path,{gentle:false}),tuned=replay(air,60,path);
  const kinds={skyline:19,columns:15,ring:11,deck:13,beams:3,stack:16,ribbon:15,heat:10};
  const points=[];
  for(const x of [-36,36]) for(const y of [0,40]) for(const z of [3,48]) points.push(new Vector3(x,y,z));
  const projection=createProjection();
  const measure=(rows,kind,level)=>{
    const glasses=new Vector3(0,level,26);
    const framing={kind,points,top:48,bottom:738};
    let normal,right;
    const sizes={near:[],far:[],glass:[]};
    for(const {eye} of rows) {
      const cam=projection.update({...air.size,config:air.config,eye,framing})[0].camera;
      normal??=new Vector3(0,0,1).applyQuaternion(cam.quaternion);
      right??=new Vector3(1,0,0).applyQuaternion(cam.quaternion);
      for (const [key,z] of [['near',12],['far',-12],['glass',0]]) {
        const feature=glasses.clone().addScaledVector(normal,z);
        const a=feature.clone().addScaledVector(right,5).project(cam);
        const b=feature.addScaledVector(right,-5).project(cam);
        sizes[key].push(a.x-b.x);
      }
    }
    assert.ok(range(sizes.glass)<1e-10);
    assert.ok(sizes.near.at(-1)<sizes.near[0] && sizes.far.at(-1)>sizes.far[0]);
    return range(sizes.near)/sizes.near[0]+range(sizes.far)/sizes.far[0];
  };
  const gains=[];
  for(const [kind,level] of Object.entries(kinds)) {
    const contrast=measure(tuned,kind,level),physical=measure(real,kind,level);
    gains.push(contrast/physical);
    assert.ok(contrast/physical>air.lean && contrast/physical<1.2*air.lean,kind+' near to far depth contrast '+contrast/physical);
  }
  const travel=tuned.map(r=>r.eye.z);
  t.diagnostic(JSON.stringify({gain:Math.min(...gains),near:Math.min(...travel),far:Math.max(...travel)}));
  assert.ok(Math.abs(Math.min(...travel)-370)<2 && Math.abs(Math.max(...travel)-730)<2);
  assert.ok(within(tuned,2500,4100).every((r,i,a)=>!i || r.eye.z>=a[i-1].eye.z-1e-3));
});

test('Depth noise stays under half a pixel around the seat and under one at the closest lean, and a large laptop approach never reverses or clips early',t=>{
  const pixels=air.size.bufferWidth/air.config.widthMm;
  const worst=[];
  for(const [distance,limit] of [[-160,1],[-80,.5],[0,.5],[80,.5]]) {
    const shifts=[];
    const rows=replay(air,60,time=>[0,0,distance*ease((time-300)/1100)],{noise:true}).filter(r=>r.now>2700);
    const settled=rows.reduce((sum,r)=>sum+r.eye.z,0)/rows.length;
    for(const height of [-150,60,90]) {
      const across=z=>.45*air.config.widthMm*z/(z-height)*pixels;
      shifts.push(rms(rows.map(r=>across(r.eye.z)-across(settled))));
    }
    worst.push(peak(shifts));
    assert.ok(peak(shifts)<limit,'Depth noise moved the picture '+peak(shifts)+' pixels RMS at '+distance+' mm');
  }
  t.diagnostic(JSON.stringify({worst}));
  for(const distance of [-290,870]){
    const path=time=>[0,0,distance*ease((time-820)/3850)];
    const rows=replay(air,60,path);
    const values=within(rows,880,4690).map(r=>r.eye.z);
    assert.ok(values.every(z=>z>180 && z<1500));
    assert.ok(diff(values).every(step=>step*distance>=-1e-3));
    assert.ok(Math.abs(rows.at(-1).eye.z-550-distance-75*Math.sign(distance))<2);
  }
});

const calibratedFold={...folded,rate:30,seat:{x:0,y:350,z:410},
  config:{...folded.config,headShare:.256}};

test('Folded Gentle shows half of the near and far separation of the real viewing distance on both panes while the glass grows with the lean',t=>{
  for (const angle of [105,126,145]) {
    const config={...calibratedFold.config,angle,bendRadius:0};
    const plan={...calibratedFold,config};
    const {size}=plan;
    const travel=time=>-148*ease((time-890)/1120)+284*ease((time-2480)/1420);
    const approach=facing(plan,time=>[0,0,travel(time)]), halfway=facing(plan,time=>[0,0,plan.lean*travel(time)]);
    const projection=createProjection();
    const measure=rows=>{
      const widths=[[],[],[],[],[]];
      for (const {eye} of rows) {
        const [wall,floor]=projection.update({...size,config,eye});
        function width(pane,along,depth) {
          const local=x=>onGlass(eye,x,along,depth).applyQuaternion(pane.camera.quaternion).project(pane.camera);
          const a=local(5),b=local(-5);
          assert.ok([a,b].every(p=>Math.max(Math.abs(p.x),Math.abs(p.y))<1));
          return (a.x-b.x)*pane.halfWidthMm;
        }
        const values=[width(wall,40,16),width(wall,40,-16),width(floor,-60,14),
          width(wall,40,0),width(floor,-60,0)];
        values.forEach((n,i)=>widths[i].push(n));
      }
      const [near,far,raised,wallMark,foot]=widths;
      assert.ok(range(wallMark)<1e-10 && range(foot)<1e-10);
      assert.ok(near[0]>near.at(-1) && far[0]<far.at(-1) && raised[0]>raised.at(-1));
      return [range(near)/near[0]+range(far)/far[0],range(raised)/raised[0]];
    };
    const physical=measure(replay(plan,120,halfway,{gentle:false}));
    const next=measure(replay(plan,120,approach));
    const change=next.map((x,i)=>x/physical[i]);
    t.diagnostic(JSON.stringify({angle,physical,next,change}));
    assert.ok(change.every(x=>Math.abs(x-1)<.01),'Relative size change on folded panes against half of the real approach '+change);
    const sizes=replay(plan,120,approach).map(({eye})=>projection.update({...size,config,eye}).map(pane=>{
      const mark=x=>new Vector3(x,0,0).project(pane.camera).x*pane.halfWidthMm;
      return mark(5)-mark(-5);
    }));
    for (const pane of [0,1]) {
      const [closest,farthest]=[Math.max(...sizes.map(s=>s[pane])),Math.min(...sizes.map(s=>s[pane]))];
      assert.ok(Math.abs(closest/10/grown(-148)-1)<.0012 && Math.abs(farthest/10/grown(136)-1)<.0012,
        `Ten millimetres on the glass measured ${farthest} to ${closest}`);
    }
  }
});

test('A folded lateral reversal holds range, reduces whole-scene motion and leaves full tracking untouched',()=>{
  const old={...calibratedFold,config:folded.config};
  const {read}=viewer(calibratedFold.config,calibratedFold.seat);
  const reversal=facing(calibratedFold,turn);
  const calm=replay(calibratedFold,120,reversal).map(r=>read(r.eye));
  const normal=replay(old,120,reversal).map(r=>read(r.eye));
  for(const axis of ['side','climb']) {
    const scale=range(calm.map(r=>r[axis]))/range(normal.map(r=>r[axis]));
    assert.ok(Math.abs(scale-.8)<1e-6,'Gentle travel on '+axis+' '+scale);
  }
  assert.ok(peak(calm.map(row=>row.lean))<.5);
  assert.deepEqual(replay(calibratedFold,120,turn,{gentle:false}),replay(old,120,turn,{gentle:false}));
});

test('Straight leans keep approaching when the folded view reaches a height or range limit first',()=>{
  for(const [y,z,end,limited=false] of [[400,370,155],[400,360,213],[230,385,136],[385,445,645],[445,385,620],[165,385,128,true],[670,520,680,true]]) {
    const seat={x:0,y,z}, sign=Math.sign(end-z);
    const path=t=>[0,0,(end-z)*ease((t-820)/3630)];
    const rows=replay({...calibratedFold,seat},120,path);
    const moving=within(rows,1020,4390);
    const distances=moving.map(({eye})=>Math.hypot(eye.y,eye.z));
    const steps=diff(distances).map(n=>sign*n);
    const minimum=Math.min(...steps);
    assert.ok(minimum>=-.01,'Folded view reversed at constant height '+[y,z,end,minimum]);
    assert.ok(sign*(distances.at(-1)-distances[0])>.45*calibratedFold.lean*Math.abs(end-z));
    assert.equal(moving.some(({eye})=>eye.y===150 || eye.y===680),limited,'Height limit from '+[y,z,end]);
    assert.ok(moving.every(({eye})=>eye.y>=150 && eye.y<=680 && eye.z>=120 && eye.z<=680));
  }
});

test('A backward lean moves raised features by half the real amount on both panes while their contact points stay planted in the grown world',t=>{
  const {seat,size}=calibratedFold;
  for(const angle of [105,126,145]) {
    const config={...calibratedFold.config,angle,bendRadius:0};
    const retreat=distance=>facing({config,seat},time=>[0,0,distance*ease((time-800)/1200)]);
    const projection=createProjection();
    function movements(plan,distance,gentle) {
      const rows=replay(plan,120,retreat(distance),{gentle});
      const [first,last]=[rows[0],rows.at(-1)];
      const ends=[first,last].map(({eye})=>{
        const panes=projection.update({...size,config:{...config,seat},eye});
        return panes.map(({camera,halfWidthMm},index)=>{
          function image(x,y,z) {
            const point=onGlass(eye,x,y,z).applyQuaternion(camera.quaternion).project(camera);
            assert.ok(Math.max(Math.abs(point.x),Math.abs(point.y))<1);
            return [point.x*halfWidthMm,point.y*config.heightMm/4];
          }
          const pairs=[];
          for(const across of [-30,-15,0,15,30]) for(const along of [24,32,40,48,56]) {
            const y=index===0?along:-along;
            const contact=image(across,y,0);
            for(const height of index===0?[-16,16]:[8,14]) {
              const feature=image(across,y,height);
              pairs.push({contact,feature});
            }
          }
          return pairs;
        });
      });
      return ends[0].map((points,pane)=>{
        const displacements=points.map(({contact,feature},i)=>{
          const next=ends[1][pane][i];
          assert.ok(Math.hypot(...contact.map((x,j)=>x-next.contact[j]))<1e-10);
          return Math.hypot(...feature.map((x,j)=>x-next.feature[j]));
        });
        return rms(displacements);
      });
    }
    const physical=movements({...calibratedFold,config},112*calibratedFold.lean,false);
    const shown=movements({...calibratedFold,config},112,true);
    const gain=shown.map((v,i)=>v/physical[i]);
    t.diagnostic(JSON.stringify({angle,physical,shown,gain}));
    assert.ok(gain.every(v=>Math.abs(v-1)<.01),'Backing away changed relative motion at '+angle+' degrees '+gain);
  }
});

test('Folded depth grows continuously up to the usable edge of a near or far seat',()=>{
  for (const [y,z] of [[235,214],[350,410],[470,375]]) {
    const seat={x:0,y,z};
    const plan={...calibratedFold,seat};
    for(const sign of [-1,1]) {
      const excursion=sign*(sign<0 ? Math.min(z-120,(y-150)*z/y) : Math.min(680-z,(680-y)*z/y));
      const path=time=>{
        const progress=.83*excursion*ease((time-820)/3630);
        return [0,progress*y/z,progress];
      };
      const rows=replay(plan,120,path);
      const r=within(rows,1020,4390);
      const distances=r.map(({eye})=>Math.hypot(eye.y,eye.z));
      assert.ok(diff(distances).every(n=>n*sign>-.01),'Reversed a continuous lean at '+y+'/'+z+' sign '+sign);
      assert.ok(rows.every(({eye})=>eye.y>150 && eye.y<680 && eye.z>120 && eye.z<680));
    }
  }
});

test('A short lean changes raised features by half the real amount while contact points stay fixed on the curved screen in the grown world',t=>{
  for (const angle of [105,126,145]) for (const [y,z] of [[230,235],[260,350],[350,410],[400,315],[475,400]]) {
    const config={...calibratedFold.config,angle,bendRadius:3.1*360/(Math.PI*(180-angle))};
    const device={...calibratedFold,config,seat:{x:0,y,z}};
    const {seat,size}=device;
    const {offset}=viewer(config,seat);
    const projection=createProjection();
    const profile=time=>offset(0,0,-40*ease((time-840)/660)+80*ease((time-2350)/980));
    const measure=eye=>projection.update({...size,config,eye}).map((pane,index)=>{
      assert.ok(pane.arc);
      function pixel(x,height) {
        const point=onGlass(eye,x,index ? -50 : 42,height).applyQuaternion(pane.camera.quaternion);
        const output=new Vector3();
        projectedPan([pane],point,output);
        assert.ok(Math.max(Math.abs(output.x),Math.abs(output.y))<1);
        return [output.x*config.widthMm/2,output.y*pane.height/size.bufferHeight*config.heightMm/2];
      }
      const left=pixel(-5,0),right=pixel(5,0);
      assert.ok(Math.abs(right[0]-left[0]-10)<1e-9);
      return {foot:left,raised:pixel(5,14)[0]-pixel(-5,14)[0]};
    });
    const poses=replay(device,120,profile);
    const first=measure(seat);
    const samples=poses.map(p=>measure(p.eye));
    for (const row of samples) for (const [index,{foot}] of row.entries()) {
      const [x,y]=first[index].foot;
      assert.ok(Math.hypot(foot[0]-x,foot[1]-y)<1e-9);
    }
    const gains=[];
    for(const sign of [-1,1]) {
      const actual=samples[sign<0 ? poses.findIndex(p=>p.now>=2200) : samples.length-1];
      const [,up,out]=offset(0,0,sign*40*device.lean);
      const nominal=measure({x:seat.x,y:seat.y+up,z:seat.z+out});
      for (const [i,{raised}] of actual.entries()) {
        const change=first[i].raised-raised;
        const expected=first[i].raised-nominal[i].raised;
        assert.ok(expected*sign>0);
        gains.push(change/expected);
      }
    }
    t.diagnostic(JSON.stringify({angle,y,z,minimum:Math.min(...gains),maximum:Math.max(...gains)}));
    assert.ok(gains.every(gain=>Math.abs(gain-1)<.01),'Visible depth differed from half of a real 40 mm lean at '+angle+' degrees '+gains);
  }
});

function foldPath(plan,bearing) {
  const {offset,read,reach}=viewer(plan.config,plan.seat);
  const track=(time,straight)=>{
    const travel=92*ease((time-950)/1090), angle=travel/reach;
    const across=straight*travel+(1-straight)*reach*Math.sin(angle);
    const lean=(1-straight)*reach*(Math.cos(angle)-1);
    return offset(across*Math.cos(bearing),across*Math.sin(bearing),lean);
  };
  return {track,reach,lean:({eye})=>read(eye).lean};
}

test('Turning around the upper pane changes the viewing distance by the same share as a lean',()=>{
  for (const hz of [60,120]) for (const angle of [104,127,145]) for (const bearing of [-122,-69,52,112]) {
    const plan={...calibratedFold,config:{...calibratedFold.config,angle,bendRadius:0}};
    const {track,lean,reach}=foldPath(plan,bearing*Math.PI/180);
    const depth=replay(plan,hz,time=>track(time,0)).map(lean);
    const real=plan.lean*reach*(Math.cos(92/reach)-1);
    assert.ok(Math.min(...depth)>real-1 && Math.max(...depth)<1,'Apparent lean during the turn in mm '+Math.min(...depth)+' against '+real);
    assert.ok(peak(depth.slice(-hz).map(v=>v-real))<.01,'Residual lean at the stop in mm '+(depth.at(-1)-real));
  }
});

test('A lean keeps its share of the depth while the head also moves across at any bearing',()=>{
  for (const hz of [60,120]) for (const angle of [104,127,145]) for (const bearing of [-122,-69,0,52,112]) for (const depth of [-40,40]) {
    const plan={...calibratedFold,config:{...calibratedFold.config,angle,bendRadius:0}};
    const {offset,read}=viewer(plan.config,plan.seat);
    const across=92*Math.cos(bearing*Math.PI/180), up=92*Math.sin(bearing*Math.PI/180);
    const rows=replay(plan,hz,time=>offset(...[across,up,depth].map(v=>v*ease((time-950)/1090))));
    const {lean}=read(rows.at(-1).eye);
    assert.ok(Math.abs(lean-plan.lean*depth)<.01,'A lean of '+depth+' mm at bearing '+bearing+' showed '+lean);
  }
});

test('Neighboring paths between a turn and a lean give neighboring views',()=>{
  const plan={...calibratedFold,config:{...calibratedFold.config,angle:127,bendRadius:0}};
  for (const noise of [false,true]) for (const bearing of [-122,112]) {
    const {track,lean,reach}=foldPath(plan,bearing*Math.PI/180);
    const paths=Array.from({length:21},(_,i)=>replay(plan,120,time=>track(time,i/20),{noise}).map(lean));
    const interval=Math.abs(paths.at(-1).at(-1)-paths[0].at(-1))/20;
    const real=plan.lean*reach*(1-Math.cos(92/reach))/20;
    assert.ok(Math.abs(interval-real)<.01,'Adjacent paths ended '+interval+' mm apart instead of '+real);
    for (let i=1;i<paths.length;i++) {
      const largest=peak(paths[i].map((r,j)=>r-paths[i-1][j]));
      assert.ok(largest<3*interval,'Jump between adjacent paths in mm '+largest+' for an average '+interval);
    }
  }
});

test('Every route to the same head position ends at the same view on both panes',()=>{
  const seat={x:0,y:350,z:350};
  const config={...calibratedFold.config,angle:126,bendRadius:0};
  const plan={...calibratedFold,seat,config};
  const {offset,read}=viewer(config,seat);
  const projection=createProjection();
  const widths=eye=>projection.update({...plan.size,config,eye}).map((pane,i)=>{
    const mark=x=>new Vector3(x,i?-60:40,15).applyQuaternion(pane.camera.quaternion).project(pane.camera);
    return (mark(5).x-mark(-5).x)*pane.halfWidthMm;
  });
  const home=widths(seat);
  const routes={
    straight:s=>[s,s,s],
    acrossFirst:s=>[ease(2*s),ease(2*s),ease(2*s-1)],
    leanFirst:s=>[ease(2*s-1),ease(2*s-1),ease(2*s)],
    bulging:s=>[s,s,s+1.4*Math.sin(Math.PI*s)],
  };
  for (const hz of [60,120]) for (const noise of [false,true]) for (const [side,climb] of [[-75,20],[90,-35]]) for (const lean of [-42,42]) {
    const ends=Object.values(routes).map(route=>replay(plan,hz,time=>{
      const [a,b,c]=route(ease((time-938)/1496));
      return offset(side*a,climb*b,lean*c);
    },{noise}).at(-1).eye);
    for (const eye of ends) {
      const gap=Math.hypot(eye.x-ends[0].x,eye.y-ends[0].y,eye.z-ends[0].z);
      assert.ok(gap<.01,'The route changed the view by '+gap+' mm');
      assert.ok(Math.abs(Math.log(eye.growth/grown(lean)))<=Math.log(grown(-1.51)),'The route left the world '+eye.growth+' times its size');
    }
    if (!noise) assert.ok(Math.abs(read(ends[0]).lean-plan.lean*lean)<.01);
    assert.ok(widths(ends[0]).every((size,i)=>(home[i]-size)*lean>0),'A raised marker changed size the wrong way');
  }
});

test('Repeated turns on the left retain the horizontal offset through a camera rate change',()=>{
  const plan={...calibratedFold,config:{...calibratedFold.config,bendRadius:0}};
  const {seat}=plan;
  const {centre,measure,read}=viewer(plan.config,seat);
  const up=seat.y-centre.y, out=seat.z-centre.z;
  const trajectory=t=>{
    const x=-64*ease((t-420)/770);
    const y=-46*ease((t-675)/590)+98*ease((t-1560)/745)-98*ease((t-2580)/745)+84*ease((t-3650)/700);
    const squared=-x*(2*seat.x+x)-y*(2*up+y);
    return [x,y,squared/(Math.sqrt(out*out+squared)+out)];
  };
  const real=plan.lean*range(Array.from({length:317},(_,i)=>measure(...trajectory(1440+10*i))[2]));
  for (const hz of [60,120]) for (const noise of [false,true]) {
    const rows=replay(plan,hz,trajectory,{noise});
    const span=within(rows,1440,4600);
    assert.ok(span.every(p=>p.eye.x<seat.x-6));
    assert.ok(range(span.map(p=>p.eye.x))<.25);
    const shown=range(span.map(p=>read(p.eye).lean));
    assert.ok(Math.abs(shown-real)<(noise ? 2 : 1),'The turn moved the view '+shown+' mm in depth against '+real);
    const level=(start,end)=>{
      const subset=within(rows,start,end);
      return subset.reduce((sum,p)=>sum+read(p.eye).climb,0)/subset.length;
    };
    for (const [start,end] of [[1560,2305],[2580,3325],[3650,4350]]) {
      const from=level(start-30,start), to=level(end+185,end+231);
      assert.ok(Math.abs(to-from)>10);
      const leg=within(rows,start,end), past=leg.map(p=>(to-from)*(read(p.eye).climb-(from+to)/2));
      const i=past.findIndex(value=>value>=0);
      assert.ok(i>0);
      const crossing=leg[i-1].now-past[i-1]*(leg[i].now-leg[i-1].now)/(past[i]-past[i-1]);
      const lag=crossing-(start+end)/2;
      assert.ok(lag>0 && lag<140,'Delay at a vertical reversal in ms '+lag);
    }
  }
});

test('A nearly horizontal arc keeps its share of the real range through the turn while a flat slide preserves its exact lateral gain',()=>{
  const slide=t=>[92*ease((t-950)/1090),0,0];
  for (const hz of [60,120]) for (const angle of [104,125,145]) {
    const plan={...calibratedFold,config:{...calibratedFold.config,angle,bendRadius:0}};
    const p=replay(plan,hz,slide);
    const base=replay({...plan,config:{...plan.config,headShare:undefined}},hz,slide);
    assert.ok(p.every((r,i)=>Math.abs(r.eye.x-plan.seat.x-.8*(base[i].eye.x-plan.seat.x))<1e-9));
    assert.ok(p.every(r=>r.eye.z===plan.seat.z));
    for (const bearing of [0,2,-2,178,180,-178]) for (const noise of [false,true]) {
      const {track,lean,reach}=foldPath(plan,bearing*Math.PI/180);
      const arc=replay(plan,hz,t=>track(t,0),{noise});
      const depth=arc.map(lean), real=plan.lean*reach*(Math.cos(92/reach)-1);
      assert.ok(Math.min(...depth)>real-1 && Math.max(...depth)<1,'Apparent lean on a horizontal arc in mm '+Math.min(...depth)+' against '+real);
      assert.ok(peak(depth.slice(-hz/2).map(v=>v-real))<1);
      const extent=arc.at(-1).eye.x-arc[0].eye.x;
      assert.ok(extent*Math.cos(bearing*Math.PI/180)>10);
    }
  }
});
