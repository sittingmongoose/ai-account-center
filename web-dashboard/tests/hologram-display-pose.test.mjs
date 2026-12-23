import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import '../../ios-app/Renderer/entry.js';
import { exhibit } from './browser/optics/samples.js';

const config={mode:'flat',window:true,widthMm:290.53,heightMm:188.8445,auto:true,tabletop:true,
  mirror:false,instrument:false,gentle:true,hinge:.5,stripMm:0,angle:180,eyeX:0,eyeY:0,eyeZ:550};
const size={width:1280,height:832,top:70,bottom:770};
const diff=a=>a.slice(1).map((v,i)=>v-a[i]);
const peak=a=>Math.max(...a.map(Math.abs));
const rms=a=>Math.sqrt(a.reduce((sum,x)=>sum+x*x,0)/a.length);
const ease=t=>.5-.5*Math.cos(Math.PI*Math.min(1,Math.max(0,t)));

function nativeRenderer(t, settings=config, viewport=size) {
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  const {layouts}=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
  const draws=new Map();
  globalThis.__aacBind=(kind,id,data)=>{
    if (kind===3) draws.set(id,layouts[JSON.parse(data).style.key]);
  };
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const world=globalThis.__aacOpen(layouts);
  t.after(()=>world.dispose());
  const chart=exhibit('skyline');
  world.configure(JSON.stringify({size:viewport,config:settings}));
  world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true}));
  function drawn(now,dt,index) {
    const w=viewport.width*2,h=viewport.height*2;
    const words=world.frame(w,h,w,h,1,0,0,1,now/1000,true,dt,now,true,index+1);
    let pass=4;
    for (let i=0;i<words[0] && words[pass]!==0;i++) {
      assert.ok(words[pass+7]>pass);
      pass=words[pass+7];
    }
    assert.equal(words[pass],0);
    const draw=pass+24;
    const layout=draws.get(words[draw]);
    const projection=layout.uniforms.find(field=>field.name==='projectionMatrix');
    const start=((draw+6+layout.textures.length+3)&~3)+projection.offset/4;
    const matrix=new Float32Array(words.buffer,words.byteOffset+start*4,16);
    return {x:-matrix[8]*settings.widthMm/2,y:-matrix[9]*settings.heightMm/2,
      z:matrix[5]*settings.heightMm/2,time:world.eyeTime,distance:matrix[0]*settings.widthMm/2,shown:world.shownEye,growth:world.shownGrowth};
  }
  const rest=drawn(0,0,0),floorSlope=settings.window ? rest.y/rest.z : 0;
  return {
    receive({time,x,y,z,valid},arrival) { world.pose(time,x,y,z,valid,arrival); },
    frame(now,dt,index) {
      const picture=drawn(now,dt,index);
      return {...picture,y:picture.y-floorSlope*picture.z};
    },
  };
}

function replay({fps=30,hz=60,latency=72,settings=config,renderer,motion,event,seconds=3.5}) {
  const observer=presentationEye(),dt=1000/hz,rows=[];
  let n=0,copy,lastCapture=-1,interrupted=false;
  for(let index=0;index<hz*seconds;index++) {
    const now=index*dt;
    const dispatch=now-16-1.2*Math.sin(index*.49);
    while (true) {
      const capture=n*1000/fps+1.4*Math.sin(n*.81)+.7*Math.cos(n*.74);
      const arrival=capture+latency+6*Math.sin(n*.93)+2*Math.cos(n*1.36);
      if (arrival>dispatch) break;
      const time=capture+.9*Math.sin(n*1.56)+.4*Math.cos(n*.51);
      const [x,y,z]=motion(capture,n);
      const sample={time,valid:true,world:true,x,y,z};
      if (event?.(sample,n)!==false) {
        observer.receive(sample,arrival,settings);
        copy?.receive(sample,arrival,settings);
        renderer?.receive(sample,arrival);
        if (sample.valid) lastCapture=time;
        else interrupted=true;
      } else interrupted=true;
      n++;
    }
    const pose=observer.sample(now,dt,settings);
    if (copy) assert.deepEqual(copy.sample(now,dt,settings),pose);
    if (!copy && index>hz && (pose.held || interrupted)) {
      copy=presentationEye();
      copy.restore(JSON.parse(JSON.stringify(observer.capture())));
    }
    const packet=renderer?.frame(now,dt,index);
    if (packet) {
      assert.equal(packet.time,lastCapture);
      assert.equal(packet.time,pose.valid && !pose.held ? pose.time : -1);
      for (const key of ['x','y','z']) assert.ok(Math.abs(packet[key]-pose.eye[key])<.0001);
    }
    rows.push({now,...pose,...(packet??pose.eye)});
  }
  return rows;
}

function crossing(rows,at,direction) {
  const i=rows.findIndex(r=>r.now>at-100 && r.y*direction>0);
  assert.ok(i>0);
  const a=rows[i-1],b=rows[i];
  return a.now-(b.now-a.now)*a.y/(b.y-a.y)-at;
}

function glide(t) {
  const side=ease((t-50)/480);
  return [-64*side,.16*(Math.min(1750,Math.max(650,t))-1200)*side,0];
}

test('Gentle shows the full gain of every lean from 1 to 120 mm while it holds the sideways pose',t=>{
  for (const fps of [30,60]) for (const sign of [-1,1]) {
    const settled=[],distances=[1,32,64,120];
    for (const distance of distances) {
      const motion=time=>[-64*ease((time-100)/400),0,sign*distance*ease((time-800)/750)];
      const rows=replay({fps,motion,seconds:2.6});
      const end=rows.at(-1);
      assert.ok(end.valid && Math.abs(end.x+64*.49)<.001 && Math.abs(end.y)<.001);
      const depth=sign*(end.z-config.eyeZ);
      settled.push(depth);
    }
    const loss=settled.map((depth,i)=>1.5*distances[i]-depth);
    t.diagnostic(JSON.stringify({fps,sign,settled,loss}));
    assert.ok(peak(loss)<.01);
  }
});

test('The native projection advances at 60 Hz between real camera times on a 30 Hz vertical traverse',t=>{
  const rows=replay({renderer:nativeRenderer(t),motion:glide,seconds:2.1});
  const leg=rows.filter(r=>r.now>=1000 && r.now<1800);
  const step=diff(leg.map(r=>r.y));
  const captures=new Set(leg.map(r=>r.time)).size;
  const latency=crossing(leg,1200,1);
  const speeds=step.filter((_,i)=>Math.abs(leg[i].y)>10 && Math.abs(leg[i+1].y)>10);
  const variation=rms(speeds.map(x=>x-.49*.16*1000/60));
  t.diagnostic(JSON.stringify({frames:leg.length,captures,latency,variation,minimum:Math.min(...step)}));
  assert.ok(step.every(v=>v>0));
  assert.ok(latency>0 && latency<100, `The camera-to-display crossing took ${latency} ms`);
  assert.ok(variation<.08, `Step error reached ${variation} mm RMS`);
  assert.ok(captures>=23 && captures<=25);
  assert.ok(leg.every(r=>Math.abs(r.x+64*.49)<.001 && Math.abs(r.z-550)<.001));
});

test('A true 60 Hz source contributes a distinct timestamp to each native frame, and after a loss the frames go on and then rest without one',t=>{
  const renderer=nativeRenderer(t);
  const dt=1000/60;
  let previous,step;
  for (let i=0;i<60;i++) {
    const time=1000+i*dt;
    renderer.receive({time,x:0,y:i*2,z:0,valid:true},time+52);
    const frame=renderer.frame(time+72,dt,i);
    assert.equal(frame.time,time);
    if (previous) {
      assert.ok(frame.y>previous.y);
      step=frame.y-previous.y;
    }
    previous=frame;
  }
  renderer.receive({time:2000,x:0,y:0,z:0,valid:false},2052);
  const lost=renderer.frame(2072,dt,60);
  assert.equal(lost.time,previous.time);
  assert.ok(lost.y>previous.y && lost.y-previous.y<1.25*step);
  const later=[...Array(20).keys()].map(i=>renderer.frame(2072+(i+1)*dt,dt,61+i));
  assert.equal(later.at(-1).time,-1);
  assert.equal(later.at(-1).y,later.at(-2).y);
});

function sweep(t,n) {
  return [-64*ease(t/480)+.9*Math.sin(n*1.88),
    -55*ease((t-270)/490)+110*ease((t-820)/700)-110*ease((t-1520)/700)+.61*Math.sin(n*1.29),
    Math.sin(n*.74)];
}

test('Jittered delivery keeps both vertical crossings timely without extra sideways movement',t=>{
  for(const fps of [15,30,60,120]) for(const hz of [30,60,120]) {
    const rows=replay({fps,hz,motion:sweep,settings:{...config,gentle:false}});
    const leg=rows.filter(r=>r.now>=820 && r.now<2500);
    const positions=leg.map(r=>r.y);
    const lag=[crossing(leg,1170,1),crossing(leg,1870,-1)];
    const drift=peak(leg.map(r=>r.x+64));
    const acceleration=diff(diff(positions));
    const overshoot=peak(positions)-55;
    const jerk=rms(diff(acceleration));
    t.diagnostic(JSON.stringify({fps,hz,lag,drift,overshoot,jerk,peakAcceleration:peak(acceleration)}));
    assert.ok(leg.every(r=>r.valid && !r.held));
    assert.ok(drift<1 && Math.abs(overshoot)<5 && lag.every(ms=>ms>0 && ms<150));
    if (fps===30 && hz===60) {
      assert.ok(peak(acceleration)<1 && jerk<.28, `Acceleration ${peak(acceleration)}, jerk ${jerk}`);
      assert.ok(Math.max(...lag)<105);
    }
  }
});

for (const direction of [-1,1]) test('A lost reading is drawn like a missing one and stays on the '+(direction<0?'downward':'upward')+' path',t=>{
  const motion=time=>[0,glide(time)[1]*direction,0];
  for(const fps of [15,30,60]) {
   const drawn={};
   for(const loss of ['absent','invalid']) {
    const rows=drawn[loss]=replay({fps,motion,seconds:2.2,event(sample,n){
      if (n!==fps) return;
      if (loss==='absent') return false;
      sample.valid=false;
    }});
    const leg=rows.filter(r=>r.now>900 && r.now<1800);
    const step=diff(leg.map(r=>direction*r.y));
    const lag=crossing(leg,1200,direction);
    t.diagnostic(JSON.stringify({fps,loss,lag,max:peak(step)}));
    assert.ok(step.every(v=>v>=0));
    assert.ok(leg.every(r=>r.valid && r.fresh && !r.held));
    assert.ok(lag<190 && peak(step)<4);
   }
   assert.deepEqual(drawn.invalid,drawn.absent);
  }
});

test('Idle camera noise stays small at different capture delays and the last time expires',t=>{
  const motion=(_,n)=>[.9*Math.sin(n*1.88),.61*Math.sin(n*1.29),Math.sin(n*.74)];
  for (const latency of [23,72,105]) {
    const rows=replay({motion,latency,event:(_,n)=>n<60,seconds:3});
    const still=rows.filter(r=>r.now>500 && r.now<2000);
    const drift=[-150,60,90].flatMap(height=>still.map(r=>{
      const scale=r.z/(r.z-height), seated=550/(550-height);
      return Math.hypot(r.x*(1-scale)+130*(scale-seated),r.y*(1-scale)+85*(scale-seated));
    }));
    const held=rows.filter(r=>r.now>2350);
    t.diagnostic(JSON.stringify({latency,noise:rms(drift),peak:peak(drift)}));
    assert.ok(rms(drift)<.03 && peak(drift)<.06);
    assert.ok(held.every(r=>r.held && !r.fresh && r.time===held[0].time));
    assert.ok(held.every(r=>r.x===held[0].x && r.y===held[0].y && r.z===held[0].z));
    assert.ok(!held.at(-1).valid);
  }
});

test('A scene saved before capture delays were recorded uses its original delivery time',()=>{
  const filter=presentationEye(),copy=presentationEye();
  for (let n=0;n<7;n++) {
    const time=n*32;
    filter.receive({time,x:n*4,y:0,z:0,valid:true},time+72,config);
    filter.sample(time+88,16,config);
  }
  const state=JSON.parse(JSON.stringify(filter.capture()));
  for (const point of state.eye.points) delete point.delay;
  copy.restore(state);
  for (let now=296;now<=460;now+=16) {
    if (now%32===24) for (const eye of [filter,copy]) {
      eye.receive({time:now-72,x:(now-72)/8,y:0,z:0,valid:true},now,config);
    }
    assert.deepEqual(copy.sample(now,16,config),filter.sample(now,16,config));
  }
});

test('The two-pane Metal scene applies the chosen head share to actual projection uniforms', t=>{
  const settings={...config,mode:'duo',window:false,viewResponse:'window',angle:126,
    widthMm:110.93,heightMm:157.72,eyeY:260,eyeZ:350,headShare:.55};
  const viewport={width:669,height:951,top:64,bottom:870};
  const renderer=nativeRenderer(t,settings,viewport);
  const expected=settings;
  const observer=presentationEye();
  const theta=(90-settings.angle)*Math.PI/180;
  let side=0,depth=0;
  for(let i=0;i<240;i++){
    const now=i*1000/120;
    if(i%4===0) {
      const f=ease((now-240)/950);
      const sample={time:now-107,x:-55*f,y:-68*f,z:-90*f,valid:true,world:true};
      renderer.receive(sample,now);
      observer.receive(sample,now,expected);
    }
    const {eye}=observer.sample(now,1000/120,expected);
    const packet=renderer.frame(now,1000/120,i);
    assert.equal(packet.time,Math.floor(i/4)*4000/120-107);
    const distance=eye.z*Math.cos(theta)-eye.y*Math.sin(theta);
    side=Math.max(side,Math.abs(eye.x-packet.x));
    depth=Math.max(depth,Math.abs(distance-packet.distance));
  }
  t.diagnostic(JSON.stringify({side,depth}));
  assert.ok(side<.0001 && depth<.0001,'Folded packet eye differs by '+side+' mm sideways and '+depth+' mm in depth');
});

test('The reported eye is the one each picture was drawn from, whatever share of the head is shown', t=>{
  for (const headShare of [.256,.55,1]) {
    const settings={...config,headShare};
    const renderer=nativeRenderer(t,settings);
    let apart=0,reach=0;
    for (let i=0;i<180;i++) {
      const now=i*1000/60;
      if (i%2===0) renderer.receive({time:now-72,x:60*Math.sin(i*.05),y:24*Math.cos(i*.04),z:45*Math.sin(i*.03),valid:true},now);
      const {x,y,z,shown}=renderer.frame(now,1000/60,i);
      apart=Math.max(apart,Math.abs(x-shown[0]),Math.abs(y-shown[1]),Math.abs(z-shown[2]));
      reach=Math.max(reach,Math.abs(x));
    }
    assert.ok(apart<.001,'Reported eye is '+apart+' mm from the drawn one at share '+headShare);
    assert.ok(reach>9,'The eye never moved at share '+headShare);
  }
});

test('The drawn growth follows a straight approach on the Duo and rests at one everywhere else',t=>{
  const duo={mode:'duo',widthMm:110.93,heightMm:157.72,auto:true,tabletop:true,mirror:false,instrument:false,gentle:true,
    reference:'margin',viewResponse:'window',hinge:.5,stripMm:0,angle:125,eyeX:0,eyeY:260,eyeZ:350};
  const seat=[395-duo.eyeY,406-duo.eyeZ],far=Math.hypot(395,406);
  const grown=(settings,start,near)=>{
    const renderer=nativeRenderer(t,settings,settings===duo ? {width:939,height:1335,top:60,bottom:1240} : size);
    let picture;
    for (let i=0;i<240;i++) {
      const now=1000+i*1000/60,part=ease((now-2000)/1500)*near/far;
      if (i%2===0) renderer.receive({time:now-60,x:0,y:start[0]-395*part,z:start[1]-406*part,valid:true},now);
      picture=renderer.frame(now,1000/60,i+1);
    }
    return picture.growth;
  };
  assert.equal(grown(duo,seat,0),1);
  assert.ok(Math.abs(grown(duo,seat,150)-1.12)<.002);
  assert.equal(grown(config,[0,0],150),1);
});
