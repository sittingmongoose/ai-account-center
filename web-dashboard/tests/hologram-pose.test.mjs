import test from 'node:test';
import assert from 'node:assert/strict';
import { cameraDistance, createMotion } from '../hologram/pose.js';
import { calibrate, calibratedBounds, sameScreen } from '../hologram/calibration.js';
import { defaults, defaultEye } from '../hologram/projection.js';

function bridge(t) {
  const messages = [], statuses = [], gestures = [];
  const originals = new Map();
  let clock = 2000;
  const replace = (name, value) => {
    originals.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { value, configurable: true });
  };
  replace('Date', class extends Date {
    static now() { return 100000 + clock; }
  });
  replace('window', new EventTarget());
  replace('webkit', { messageHandlers: { aacHologram: { postMessage: data => messages.push(data) } } });
  replace('performance', { now: () => clock });
  const motion = createMotion(() => {}, message => statuses.push(message), (name, error, data) => gestures.push({ name, error, data }));
  const config = { ...defaults, mode: 'duo', camera: 'top', auto: true, cameraMm: 70 };
  t.after(() => {
    motion.stop();
    for (const [name, d] of originals) {
      if (d) Object.defineProperty(globalThis, name, d);
      else delete globalThis[name];
    }
  });
  motion.start(config);
  function emit(fields) {
    const detail = { ...messages.at(-1), x: 40, y: 10, z: 20, valid: true, ageMs: 0, sentAt: Date.now(), ...fields };
    window.dispatchEvent(Object.assign(new Event('aac-native-pose'), { detail }));
  }
  const sample = (delta = 60) => motion.sample(clock, delta, config);
  const text = () => sample().notice ?? statuses.at(-1);
  return { emit, sample, text, motion, messages, config, statuses, gestures, advance(ms) { clock += ms; } };
}

test('hand controls and their errors preserve a stationary tracked eye and fence obsolete hand replies', t => {
  const r = bridge(t);
  r.emit({});
  for (let i=0;i<5;i++) r.sample();
  const { eye }=r.sample();
  for(const enabled of [true,false,true]){
    const before=r.messages.at(-1);
    r.config.gestures=enabled;
    r.motion.hands();
    const next=r.messages.at(-1);
    assert.equal(next.handsOnly,true);
    assert.equal(next.revision,before.revision+1);
    assert.equal(next.gestures,enabled);
    r.emit({revision:before.revision,gesture:'replay'});
    assert.equal(r.gestures.length,0);
    const aligned=r.sample();
    assert.equal(aligned.valid,true);
    assert.ok(Math.abs(aligned.eye.x-eye.x)<.05);
  }
  r.emit({gesture:'replay'});
  assert.equal(r.gestures.length,1);
  r.motion.recenter();
  assert.ok(!r.messages.at(-1).handsOnly);
  assert.equal(r.sample().valid,false);
});

test('hand control requires an opted-in recent face and current session, and transports a cancelled grip', t => {
  const r = bridge(t);
  const aim = { gesture: 'point', x: 0.42, y: 0.63 };
  r.emit({});
  r.emit(aim);
  assert.equal(r.gestures.length, 0);
  r.config.gestures = true;
  r.motion.recenter();
  r.emit(aim);
  r.emit({ gesture: 'next' });
  r.emit({});
  r.emit({ ...aim, ageMs: 290 });
  r.emit({ ...aim, x: 1.2 });
  r.emit({ ...aim, gesture: 'pair', span: 3.5 });
  r.emit({ ...aim, gesture: 'quit' });
  r.emit({ ...aim, revision: 0 });
  assert.equal(r.gestures.length, 0);
  r.emit(aim);
  r.advance(50);
  r.emit({ ...aim, gesture: 'pinch' });
  r.advance(480);
  r.emit({ gesture: 'replay' });
  r.emit(aim);
  r.emit({ gesture: 'cancel' });
  r.motion.stop();
  r.emit({ gesture: 'release' });
  assert.deepEqual(r.gestures.map(event => event.name), ['point', 'pinch', 'cancel']);
  assert.equal(r.gestures[0].data.x, aim.x);
});

test('native screen geometry locates the physical crease within the visible canvas', () => {
  const full = { angleDegrees: 105, heightFraction: 800 / 950, crease: (475 - 45) / 800, aspect: 669 / 800 };
  const size = { width: 669, height: 800, angle: 0 };
  const { hinge, heightMm } = calibratedBounds(full, size);
  assert.equal(hinge * 800, 430);
  assert.equal(heightMm, defaults.heightMm * full.heightFraction);
  assert.deepEqual(calibratedBounds(full, { width: 800, height: 669 }), {});
  assert.deepEqual(calibratedBounds({ ...full, crease: 0.7 }, size), {});
  assert.ok(!sameScreen(size, { ...size, angle: 180 }));
  assert.ok(!sameScreen(size, { ...size, height: 812 }));
});

test('camera-axis distance depends on the mounted panel', () => {
  assert.equal(cameraDistance(defaults), 350);
  assert.equal(cameraDistance({ ...defaults, mode: 'duo', angle: 90 }), 350);
  assert.equal(cameraDistance({ ...defaults, mode: 'duo', camera: 'floor' }), 260);
  assert.ok(cameraDistance({ ...defaults, mode: 'duo', angle: 110 }) > 400);
});

test('native eyes are already in lower-panel coordinates and age includes the bridge', t => {
  const r = bridge(t);
  assert.equal(r.messages[0].cameraMm, 70);
  r.emit({ status: 'tracking', valid: undefined });
  assert.doesNotMatch(r.statuses.at(-1), /following/i);
  r.emit({ ageMs: 270, sentAt: Date.now() - 220 });
  assert.ok(!r.sample().valid);
  r.emit({ ageMs: 210, sentAt: Date.now() - 90 });
  const pose = r.sample();
  assert.match(r.statuses.at(-1), /following/i);
  assert.ok(pose.valid && pose.age >= 300);
  assert.equal(pose.inferenceMs, undefined);
  assert.ok(Math.abs((pose.eye.y - 260) * 2 - (pose.eye.z - 350)) < 1e-5);
  r.advance(120);
  assert.equal(r.sample().valid, false);
});

test('a lost face guides the folded lens back to the seat without opening advice on brief misses', t => {
  const r = bridge(t);
  const absent = () => r.emit({valid: false});
  r.config.angle=111.13;
  absent();
  r.advance(450);
  absent();
  assert.match(r.statuses.at(-1),/back toward 130/);
  const count = r.statuses.length;
  absent();
  assert.equal(r.statuses.length,count);
  r.config.angle=131;
  absent();
  assert.match(r.statuses.at(-1),/upper camera/);
  r.emit({});
  assert.match(r.statuses.at(-1),/^Following your head$/);
  const stable=r.statuses.length;
  absent();
  r.advance(200);
  r.emit({});
  assert.deepEqual(r.statuses.slice(stable),['Looking for a face','Following your head']);
  r.config.angle=146;
  absent();
  r.advance(460);
  absent();
  assert.match(r.statuses.at(-1),/up toward 130/);
  r.config.camera='floor';
  absent();
  assert.equal(r.statuses.at(-1),'Looking for a face');
  r.motion.recenter();
  r.emit({});
  assert.match(r.statuses.at(-1),/^Following your head$/);
});

test('the advice for a lost face stays over the view until the face is back', t => {
  const r = bridge(t);
  r.config.angle = 131;
  r.emit({});
  const shown = [r.text()];
  for (let picture = 0; picture < 12; picture++) {
    r.advance(50);
    r.emit({ valid: false });
    shown.push(r.text(), r.text());
  }
  r.emit({});
  shown.push(r.text());
  assert.deepEqual(shown.filter((text, i) => text !== shown[i - 1]),
    ['Following your head', 'Looking for a face', 'Look toward the upper camera', 'Following your head']);
});

test('a phone whose poses stop arriving is not said to follow the head', t => {
  const r = bridge(t);
  r.emit({});
  r.advance(400);
  assert.equal(r.text(), 'Following your head');
  r.advance(30);
  assert.equal(r.text(), 'Looking for a face');
  r.motion.recenter();
  assert.equal(r.text(), 'Finding the middle');
  r.emit({});
  assert.equal(r.text(), 'Following your head');
});

test('late poses cannot undo native recentering or restart a stopped session', t => {
  const r = bridge(t);
  const original = r.messages[0];
  r.emit({});
  const held = r.sample().eye;
  assert.ok(held.x > 0);
  r.motion.recenter();
  assert.match(r.statuses.at(-1), /^Finding the middle$/);
  assert.equal(r.messages.at(-1).revision, original.revision + 1);
  r.emit({ ...original, x: 70, y: -60, z: 110 });
  assert.deepEqual(r.sample().eye, {...held,x:0});
  r.emit({ x: -25 });
  const stopped = r.sample().eye;
  assert.ok(stopped.x < 0);
  r.motion.stop();
  r.emit({});
  assert.deepEqual(r.sample().eye, stopped);
  r.motion.start(r.config);
  r.emit(original);
  assert.equal(r.sample().valid, false);
  r.emit({ status: 'suspended' });
  assert.equal(r.motion.running, false);
});

test('turning the camera off parks the measured eye through manual drag and the next registration', t=>{
  const r=bridge(t);
  const original=r.messages.at(-1);
  for(let i=0;i<32;i++){
    r.emit({x:38,y:54,z:-127});
    r.sample();
    r.advance(30);
  }
  const parked=r.sample().eye;
  assert.ok(Math.abs(parked.x-38)<1e-5);
  r.motion.stop();
  r.advance(5000);
  assert.deepEqual(r.sample().eye,parked);
  r.config.eyeX=42;
  assert.deepEqual(r.sample().eye,{x:42,y:314,z:223});
  r.motion.start(r.config);
  r.emit({...original,x:-24,y:15,z:25});
  assert.deepEqual(r.sample().eye,{x:42,y:314,z:223});
  r.emit({x:-20,y:38,z:-112});
  const fresh=r.sample(8);
  assert.equal(fresh.valid,true);
  assert.ok(fresh.eye.x>39 && fresh.eye.x<42 && fresh.eye.y>312 && fresh.eye.z<225);
  let last=fresh.eye;
  const target={x:22,y:298,z:238};
  for(let i=1;i<=60;i++){
    r.advance(8);
    if(i%4===0) r.emit({x:-20,y:38,z:-112});
    const current=r.sample(8).eye;
    for(const key of ['x','y','z']){
      assert.ok(Math.abs(current[key]-last[key])<1.1);
      assert.ok(Math.abs(current[key]-target[key])<=Math.abs(last[key]-target[key])+1e-9);
    }
    last=current;
  }
  for(const key of ['x','y','z']) assert.ok(Math.abs(last[key]-target[key])<.01);
  r.motion.stop(false);
  assert.deepEqual(r.sample().eye,defaultEye(r.config));
});

test('re-centering the manual preview after Stop retains the seat and the next live blend', t=>{
  const r=bridge(t);
  for(let i=0;i<32;i++){
    r.emit({x:38,y:54,z:-127});
    r.sample();
    r.advance(30);
  }
  r.motion.stop();
  r.config.eyeX=18;
  r.sample();
  r.config.eyeX=0;
  r.motion.recenter(true);
  const seat={x:0,y:314,z:223};
  assert.deepEqual(r.sample().eye,seat);
  r.motion.start(r.config);
  assert.deepEqual(r.sample().eye,seat);
  r.emit({x:-20,y:38,z:-112});
  let previous=seat;
  for(let i=1;i<=48;i++){
    r.advance(8);
    const current=r.sample(8).eye;
    assert.ok(Math.abs(current.x-previous.x)<1.1);
    previous=current;
  }
  assert.ok(Math.abs(previous.x+20)<.1);
  r.motion.stop(false);
});

test('a stopped chart can recenter its parked native eye even when the Side control is already zero',t=>{
  const r=bridge(t);
  for(let i=0;i<32;i++) {
    r.emit({x:38,y:54,z:-127});
    r.sample(40);
    r.advance(40);
  }
  assert.equal(r.config.eyeX,0);
  r.motion.stop();
  assert.equal(r.motion.manualCenter,false);
  assert.ok(Math.abs(r.sample().eye.x-38)<.01);
  r.motion.recenter(true);
  assert.equal(r.motion.manualCenter,true);
  assert.deepEqual(r.sample().eye,{x:0,y:314,z:223});
  r.motion.start(r.config);
  assert.equal(r.motion.manualCenter,false);
  assert.deepEqual(r.sample().eye,{x:0,y:314,z:223});
  r.motion.stop(false);
});

test('the dashboard holds measured height and distance through centering and missed poses',t=>{
  const r=bridge(t);
  const old=r.messages.at(-1);
  for(let i=0;i<24;i++) {
    r.emit({x:0,y:54,z:-127});
    r.sample(48);
    r.advance(48);
  }
  const seat={x:0,y:314,z:223};
  assert.deepEqual(r.sample().eye,seat);
  for(const center of [true,false]) {
    r.motion.recenter(center);
    for(let i=0;i<22;i++) {
      r.emit({...old,y:0,z:0});
      r.emit({valid:false});
      r.advance(60);
      const held=r.sample();
      assert.equal(held.valid,false);
      assert.deepEqual(held.eye,seat);
    }
    r.emit({x:0,y:54,z:-127});
    assert.deepEqual(r.sample().eye,seat);
  }
  r.config.eyeY=300;
  r.config.eyeZ=420;
  r.motion.recenter();
  assert.deepEqual(r.sample().eye,{x:0,y:300,z:420});
});

function replay(r, trace, ageMs, interval) {
  r.motion.recenter();
  let baseline = 0, squared = 0;
  const gain = 1 - Math.exp(-interval / 42);
  const frames = trace.map(({ x, truth }) => {
    r.advance(interval);
    r.emit({ x, y: 0, z: 0, ageMs });
    baseline += (x - baseline) * gain;
    const actual = r.sample(interval).eye.x;
    squared += (actual - truth) ** 2;
    return { actual, baseline, truth };
  });
  const base = frames.reduce((sum, frame) => sum + (frame.baseline - frame.truth) ** 2, 0);
  return { rms: Math.sqrt(squared / frames.length), base: Math.sqrt(base / frames.length), frames };
}

test('fresh motion beats both the 42 ms filter and unpredicted adaptive smoothing through turns', t => {
  const r = bridge(t);
  for (const hz of [30, 60, 120]) {
    const interval = 1000 / hz;
    const position = time => 42 * Math.sin(time * Math.PI / 400);
    const trace = Array.from({ length: hz * 4 }, (_, i) => ({
      x: position(i * interval), truth: position(i * interval + 16),
    }));
    const smooth = replay(r, trace, 0, interval);
    const predicted = replay(r, trace, 16, interval);
    t.diagnostic(`${hz} Hz RMS mm: fixed ${predicted.base}, adaptive ${smooth.rms}, predicted ${predicted.rms}`);
    assert.ok(predicted.rms < predicted.base * 0.5);
    assert.ok(predicted.rms < smooth.rms * 0.75);
    assert.ok(predicted.frames.every(({ actual }) => Math.abs(actual) < 43));
  }
});

test('stationary noise is attenuated and a held measurement converges without drift', t => {
  const r = bridge(t);
  let seed = 42;
  const trace = Array.from({ length: 600 }, () => {
    seed = (1664525 * seed + 1013904223) >>> 0;
    return { x: 3 * (seed / 2 ** 32 - 0.5), truth: 0 };
  });
  for (const hz of [30, 60, 120]) {
    const result = replay(r, trace, 16, 1000 / hz);
    t.diagnostic(`${hz} Hz stationary RMS mm: fixed ${result.base}, adaptive ${result.rms}`);
    assert.ok(result.rms < result.base * 0.9);
  }
  for (let i = 0; i < 120; i++) {
    r.advance(16);
    r.emit({ x: 12, ageMs: 16 });
    const x = r.sample(16).eye.x;
    assert.ok(x <= 12);
    if (i > 100) assert.ok(Math.abs(x - 12) < 1e-8);
  }
});

function ramp(r) {
  for (const x of [0, 8, 16]) {
    r.advance(16);
    r.emit({ x, ageMs: 16 });
    r.sample(16);
  }
  return r.sample(0).eye.x;
}

test('prediction caps at five mm, reverses immediately and expires before the pose does', t => {
  const r = bridge(t);
  const projected = ramp(r);
  assert.ok(projected > 16 && projected <= 21);
  r.advance(16);
  r.emit({ x: 8, ageMs: 16 });
  const reversal = r.sample(16).eye.x;
  assert.ok(reversal > 8 && reversal < 11);
  r.advance(16);
  r.emit({ x: 0, ageMs: 16 });
  assert.ok(r.sample(16).eye.x < 0);

  r.motion.recenter();
  const fresh = ramp(r);
  r.advance(44);
  const held = r.sample(0);
  assert.equal(held.age, 60);
  assert.ok(Math.abs(fresh - held.eye.x - 5) < 1e-9);
  r.advance(359);
  assert.equal(r.sample(0).eye.x, held.eye.x);
  r.advance(1);
  const stale = r.sample(16);
  assert.equal(stale.valid, false);
  assert.equal(stale.age, 420);
  assert.ok(Math.abs(stale.eye.x - held.eye.x * Math.exp(-16 / 170)) < 1e-9);
});

test('capture timestamps govern queued frames and old or duplicate samples cannot manufacture speed', t => {
  const r = bridge(t);
  for (const x of [0, 8, 16]) {
    r.emit({ x, ageMs: 16, sentAt: Date.now() - (16 - x) * 2 });
  }
  const projected = r.sample(16);
  assert.ok(projected.eye.x > 16);
  r.emit({ x: -45, ageMs: 20 });
  assert.deepEqual(r.sample(0), projected);
  r.emit({ x: 16, ageMs: 16 });
  assert.ok(r.sample(16).eye.x <= 16);
  r.motion.recenter();
  for (const x of [0, 8, 16]) {
    r.advance(16);
    r.emit({ x, ageMs: 100 });
  }
  assert.ok(r.sample(60).eye.x <= 16);
});

test('loss and hinge recalibration discard velocity and ignore old revisions', t => {
  const r = bridge(t);
  assert.ok(ramp(r) > 16);
  r.emit({ valid: false });
  assert.equal(r.sample(16).valid, false);
  assert.match(r.statuses.at(-1), /Looking/);
  r.advance(16);
  r.emit({ x: 24, ageMs: 16 });
  assert.ok(r.sample(16).eye.x <= 24);
  const old = r.messages.at(-1);
  r.config.angle = 133;
  r.motion.recenter();
  assert.equal(r.messages.at(-1).angle, 133);
  r.emit({ ...old, x: 32, ageMs: 16 });
  assert.equal(r.sample().age, null);
  assert.match(r.statuses.at(-1), /^Finding the middle$/);
  r.emit({ x: 0, y: 0, z: 0, ageMs: 16 });
  assert.deepEqual(r.sample().eye, defaultEye(r.config));
  assert.match(r.statuses.at(-1), /^Following your head$/);
});

test('the Recenter button resets the lateral offset and keeps calibrated height and distance until Reset', t => {
  const r=bridge(t);
  const screen=Object.getOwnPropertyDescriptor(globalThis,'screen');
  t.after(()=> {
    if (screen) Object.defineProperty(globalThis,'screen',screen);
    else delete globalThis.screen;
  });
  Object.defineProperty(globalThis,'screen',{configurable:true,value:{orientation:{angle:0}}});
  Object.assign(window,{innerWidth:626,innerHeight:890,
    aacNativeHinge:{angleDegrees:126,heightFraction:1,crease:.5,aspect:626/890}});
  const ui=new Proxy({}, {get:(target,k)=>target[k]??={parentElement:{},nextElementSibling:{},toggleAttribute(name,on){ this[name]=on; }}});
  const dialog={dataset:{},style:{setProperty(){}}};
  let calibration;
  const recenter=(centerSide,viewpointOnly)=>{
    Object.assign(r.config,calibration.config);
    r.motion.recenter(centerSide,viewpointOnly);
  };
  calibration=calibrate({dialog,ui,choose(){}},new AbortController().signal,()=>{},recenter,()=>{});
  for(const [k,v] of [['eyeX',23],['eyeY',300],['eyeZ',420]]) {
    ui[k].value=String(v);
    ui[k].oninput();
  }
  ui.center.onclick();
  assert.equal(r.messages.at(-1).cameraMm,33.5);
  assert.equal(r.messages.at(-1).centerSide,true);
  assert.deepEqual(defaultEye(calibration.config),{x:0,y:300,z:420});
  assert.equal(r.messages.at(-1).manualEye,true);
  ui.trim.value='1.4';
  ui.trim.oninput();
  ui.rangeScale.value='108';
  ui.rangeScale.oninput();
  ui.viewingEye.value='right';
  ui.viewingEye.onchange();
  assert.equal(r.messages.at(-1).viewpointOnly,true);
  ui.mirror.type='checkbox';
  ui.mirror.checked=true;
  ui.mirror.onchange();
  assert.equal(calibration.config.angle,127.4);
  const request=r.messages.at(-1);
  assert.equal(request.angle,127.4);
  assert.equal(request.trim,1.4);
  assert.equal(request.rangeScale,108);
  assert.equal(request.mirror,true);
  assert.equal(request.viewpointOnly,true);
  assert.equal(request.viewingEye,'right');
  ui.reset.onclick();
  const count=r.messages.length;
  assert.equal(r.messages.at(-1).viewpointOnly,undefined);
  calibration.drag(12,300);
  assert.equal(r.messages.at(-1).manualEye,true);
  calibration.drag(16,320);
  assert.equal(r.messages.length,count+1);
  calibration.drag(0,260);
  assert.equal(r.messages.length,count+2);
  assert.equal(r.messages.at(-1).manualEye,undefined);
  assert.equal(r.messages.at(-1).centerSide,undefined);
  assert.equal(r.messages.at(-1).trim,0);
  assert.equal(r.messages.at(-1).rangeScale,100);
  assert.equal(r.messages.at(-1).viewingEye,'both');
  assert.deepEqual(defaultEye(calibration.config),defaultEye());
  assert.equal(calibration.config.mode,'duo');
  assert.equal(r.messages.at(-1).mode,calibration.config.mode);
  assert.equal(r.messages.at(-1).angle,126);
  const detail={...window.aacNativeHinge,metal:1,angleDegrees:111.13,sensorDegrees:112.774,halfBendMm:3.1};
  const hinge=next=>window.dispatchEvent(Object.assign(new Event('aac-native-hinge'),{detail:next}));
  hinge(detail);
  assert.equal(calibration.config.halfBendMm,3.1);
  assert.equal(calibration.config.angle,111.13);
  assert.equal(ui.hingeHint.textContent,'The hinge is open 111°.');
  assert.match(ui.measureHint.textContent,/112\.8°.*111\.1°/);
  ui.trim.value='1.4';
  ui.trim.oninput();
  assert.equal(r.messages.at(-1).angle,111.13+1.4);
  assert.match(ui.measureHint.textContent,/112\.8°.*112\.5°/);
  assert.equal(ui.trim['data-changed'],true);
  ui.mode.value='duo';
  ui.mode.onchange();
  assert.equal(calibration.config.auto,false);
  assert.equal(calibration.config.halfBendMm,0);
  ui.reset.onclick();
  assert.equal(calibration.config.auto,true);
  assert.equal(ui.trim['data-changed'],false);
  assert.equal(calibration.config.angle,111.13);
  assert.equal(calibration.config.halfBendMm,3.1);
  hinge({...detail,metal:0});
  assert.equal(calibration.config.halfBendMm,0);
  assert.equal(r.messages.at(-1).auto,true);
  assert.equal(r.messages.at(-1).manualEye,undefined);
});

test('automatic eye placement resumes when the manual eye sliders are cleared', t => {
  const r = bridge(t);
  assert.equal(r.messages[0].manualEye, undefined);
  r.config.eyeZ = 407;
  r.motion.recenter();
  assert.equal(r.messages.at(-1).manualEye, true);
  r.config.eyeZ = defaults.eyeZ;
  r.config.eyeY = 207;
  r.motion.recenter();
  assert.equal(r.messages.at(-1).manualEye, true);
  r.config.eyeY = defaults.eyeY;
  r.motion.recenter();
  assert.equal(r.messages.at(-1).manualEye, undefined);
});

test('a large first movement acquires promptly without amplifying noise on the other axes', t => {
  const r = bridge(t);
  r.emit({ x: 30, y: 1, z: -1, ageMs: 16 });
  const eye = r.sample(16).eye;
  assert.ok(eye.x > 25 && eye.x < 30);
  assert.ok(eye.y > 260 && eye.y < 260.25);
  assert.ok(eye.z < 350 && eye.z > 349.75);
  r.advance(16);
  r.emit({ x: 30, y: 0, z: 0, ageMs: 16 });
  assert.ok(r.sample(16).eye.x > 27);
});

test('capture time survives transport while release freshness and tap feedback keep the local clock', t => {
  const r = bridge(t);
  r.config.gestures = true;
  r.motion.hands();
  r.emit({});
  for (const [index, gesture] of ['point','pinch','release'].entries()) {
    r.advance(70);
    r.emit({ gesture, x:.52, y:.44, ageMs:15+index*20, capturedAt:881242+index*50 });
  }
  assert.deepEqual(r.gestures.map(({data}) => [data.time,data.capturedAt]), [[2055,881242],[2105,881292],[2155,881342]]);
  r.emit({gesture:'cancel',ageMs:425,capturedAt:881392});
  assert.equal(r.gestures.length,3);
});
