import assert from 'node:assert/strict';
import test from 'node:test';
import { defaults } from '../hologram/projection.js';
import { openOutput } from '../hologram/index.js';
import { nativeStage } from '../hologram/swift.js';

const chart = { kind: 'columns', items: [{ id: 'one', value: 25 }, { id: 'two', value: 75 }] };
const config = { ...defaults, mode: 'duo', stripMm: 2 };
const timeline = {
  duration: 1800, replay: 2, fast: true, live: true, intro: false, reduced: false, tracking: false, dark: true,
};
const controls = { top: 115, bottom: 650 };
const glass = { width: 669, height: 951 };

function session(t) {
  const previous = globalThis.window;
  const dialog = {
    dataset: {},
    querySelector: name => ({
      '.hx-top': { getBoundingClientRect: () => ({ bottom: controls.top }) },
      '.hx-dock': { getBoundingClientRect: () => ({ top: controls.bottom, height: 150 }) },
    })[name] ?? null,
  };
  const ui = {
    canvas: { parentElement: dialog, getBoundingClientRect: () => ({ ...glass, top: 0 }) },
    style: { value: 'cinematic' }, resolve: { value: 'auto', options: ['auto','native','temporal','spatial','adaptiveTemporal'].map(value => ({value})) }, brilliance: { nextElementSibling: {}, toggleAttribute() {}, addEventListener() {} },
    hdr: {}, hdrOptions: {}, hdrStatus: {}, nativeOptions: {}, nativeStatus: {}, metalLoading: {}, cadence: {}, stats: {},
  };
  const messages = [], reports = [], failures = [];
  const bridge = { postMessage: message => messages.push(message) };
  const invalidate = () => {};
  globalThis.window = new EventTarget();
  const output = openOutput(ui, true, invalidate);
  const stage = nativeStage({ dialog, ui }, bridge, invalidate, () => failures.push(true), data => reports.push(data));
  const generation = window.aacMetalSession;
  const emit = data => window.dispatchEvent(new CustomEvent('aac-metal', { detail: { generation, ...data } }));
  const frame = (layout = config, input = { spread: 0 }, plan = timeline) =>
    stage.frame(layout, null, 0, 0, true, 16, input, output, plan);
  t.after(() => {
    stage.dispose();
    output.dispose();
    if (previous === undefined) delete globalThis.window;
    else globalThis.window = previous;
  });
  stage.set(chart, 'one', 'cinematic', true, 'entry');
  return { messages, reports, failures, generation, emit, stage, ui, frame, dialog };
}

test('a prepared refresh leaves the current plan and picking live until a matching reply',async t=>{
  const {stage,frame,emit,messages,ui,failures}=session(t);
  const next={...chart,items:chart.items.map(i=>({...i,value:i.value+2}))};
  const prepare=()=>stage.prepare(next,'one','cinematic',true);
  frame();
  emit({version:1,replay:2,method:'native',ratio:1});
  emit({version:1,presented:true,replay:2});
  assert.equal(prepare(),undefined);
  emit({capabilities:{refresh:true}});
  const pending=prepare();
  assert.equal(prepare(),pending);
  const command=messages.at(-1);
  assert.equal(command.operation,'prepare');
  assert.ok(Number.isSafeInteger(command.serial));
  let accepted=false;
  pending.then(()=>{ accepted=true; });
  emit({prepared:command.serial+1});
  frame();
  await Promise.resolve();
  assert.equal(accepted,false);
  assert.equal(messages.at(-1),command);
  assert.equal(ui.metalLoading.hidden,true);
  const hit=stage.point(.4,.6);
  emit({id:JSON.parse(messages.at(-1).payload).id,point:JSON.stringify({id:'one'})});
  assert.equal((await hit).item.value,25);
  emit({prepared:command.serial});
  await pending;
  assert.ok(accepted);
  stage.set(next,'one','cinematic',true,'refresh');
  assert.equal(messages.at(-1).payload,command.payload);
  frame();
  assert.equal(JSON.parse(messages.at(-1).payload).version,2);
  emit({version:2,replay:2,method:'native',ratio:1});
  const canceled=prepare();
  stage.pause();
  await canceled;
  assert.equal(prepare(),undefined);
  assert.deepEqual(failures,[]);
});

test('Metal sends one versioned layout per change, independent of manipulation and frame frequency', t => {
  const { messages, generation, stage, frame, ui, emit } = session(t);
  const operations = () => messages.map(m => m.operation);
  const payload = () => JSON.parse(messages.at(-1).payload);
  assert.ok(Number.isSafeInteger(generation) && generation > 0);
  assert.deepEqual(messages[0], { action: 'metal', generation, operation: 'open', payload: '' });
  assert.deepEqual(payload(), { chart, selected: 'one', finish: 'cinematic', dark: true, reason: 'entry', direction: 1 });
  assert.equal(frame(), true);
  frame();
  assert.deepEqual(operations(), ['open', 'set', 'control', 'plan']);
  const plan = payload();
  assert.deepEqual(JSON.parse(plan.layout), { config, size: glass });
  assert.deepEqual(plan, {
    ...timeline, layout: plan.layout, version: 1, epoch: 0, resolution: 'auto', cinematic: true, hdr: true, intensity: 0.8, effects: true,
  });
  const input = { spread: 1, inspect: false };
  frame(config, input);
  frame(config, input);
  assert.deepEqual(operations().slice(4), ['control']);
  assert.deepEqual(payload(), input);
  const adjusted = { ...config, angle: 112, hinge: 0.46, stripMm: 3 };
  emit({capabilities: {metal4Temporal:true}});
  ui.resolve.value = 'temporal';
  ui.brilliance.value = '38';
  frame(adjusted, input);
  assert.deepEqual(operations().slice(5), ['plan']);
  assert.deepEqual(JSON.parse(payload().layout), { config: adjusted, size: glass });
  assert.deepEqual(payload(), { ...plan, layout: payload().layout, resolution: 'temporal', intensity: 0.38 });
  stage.set(chart, 'two', 'cinematic', true, 'selection');
  frame(adjusted, input);
  assert.deepEqual(operations().slice(6), ['set', 'plan']);
  assert.equal(payload().version, 2);
  assert.ok(messages.every(m => m.action === 'metal' && m.generation === generation && typeof m.payload === 'string'));
});

test('native ambience advances only with frame samples from the visible scene and resume epoch', t => {
  const { stage, frame, emit, reports, ui } = session(t);
  const sample = { audioClock: 4.48, playing: true, replay: 2, version: 1, epoch: 0 };
  for (let i = 0; i < 540; i++) frame();
  assert.deepEqual(reports, []);
  emit(sample);
  assert.deepEqual(reports.map(s => s.audioClock), [4.48]);
  assert.ok(!ui.metalLoading.hidden);
  stage.set(chart, 'two', 'cinematic', true, 'selection');
  frame();
  emit(sample);
  stage.pause();
  emit({ ...sample, version: 2 });
  frame();
  emit({ ...sample, version: 2 });
  emit({ ...sample, version: 2, epoch: 1, audioClock: 4.53 });
  assert.deepEqual(reports.map(s => s.audioClock), [4.48, 4.53]);
});

test('old native replay metrics cannot end a new transition or update frame timings', t => {
  const { emit, frame, stage, ui, reports } = session(t);
  const stale = {version:1, replay:2, method:'native', fps:30, gpu:14, changing:false};
  frame();
  stage.restart();
  emit(stale);
  assert.equal(stage.changing,true);
  frame(config,{}, {...timeline,replay:3});
  emit(stale);
  emit({...stale,replay:undefined});
  emit({...stale,audioClock:4.3});
  assert.deepEqual(reports,[]);
  assert.equal(stage.changing,true);
  assert.equal(ui.stats.textContent,undefined);
  emit({...stale,replay:3,fps:120,gpu:5.1});
  assert.equal(reports.length,1);
  assert.equal(stage.changing,false);
  assert.match(ui.stats.textContent,/120 fps presented/);
  emit(stale);
  assert.match(ui.stats.textContent,/120 fps presented/);
});

test('Metal waits for the current drawable even if native telemetry arrives first', t => {
  const timers = new Map();
  const original = {setTimeout,clearTimeout};
  globalThis.setTimeout = (callback, delay) => {
    timers.set(callback,delay);
    return callback;
  };
  globalThis.clearTimeout = key => timers.delete(key);
  t.after(() => Object.assign(globalThis,original));
  const { emit, frame, stage, ui, failures, reports } = session(t);
  const presented = {version:1, presented:true, replay:timeline.replay};
  frame();
  emit({version:1,method:'native',fps:0,replay:timeline.replay});
  emit({...presented,version:0});
  emit({...presented,replay:timeline.replay-1});
  assert.equal(ui.metalLoading.hidden,false);
  assert.deepEqual([...timers.values()],[20000]);
  stage.pause();
  frame();
  emit(presented);
  assert.equal(ui.metalLoading.hidden,false);
  assert.deepEqual([...timers.values()],[20000]);
  emit({...presented,epoch:1});
  assert.equal(ui.metalLoading.hidden,true);
  assert.equal(timers.size,0);
  assert.equal(reports.length,1);
  stage.set(chart,'two','cinematic',true,'selection');
  frame();
  emit({version:2,epoch:1,method:'temporal',fps:120,replay:timeline.replay});
  assert.equal(timers.size,1);
  timers.keys().next().value();
  assert.deepEqual(failures,[true]);
});

test('Metal rejects impossible folds and reissues one plan and rejects late pre-suspend frame reports', t => {
  const { messages, stage, frame, emit, reports, failures } = session(t);
  frame();
  const plan = messages.at(-1);
  for (const bad of [{ hinge: 0.05 }, { hinge: 0.94 }, { angle: 0 }, { angle: 181 }, { stripMm: -1 }, { stripMm: 18 }]) {
    assert.equal(frame({ ...config, ...bad }), false);
  }
  assert.equal(messages.length, 4);
  stage.pause();
  stage.pause();
  assert.equal(stage.point(0.3, 0.6), null);
  emit({ version: 1, clock: 5 });
  frame();
  frame();
  assert.deepEqual(messages.slice(4).map(m => m.operation), ['pause', 'plan']);
  assert.deepEqual(JSON.parse(messages.at(-1).payload),{...JSON.parse(plan.payload),epoch:1});
  emit({ version: 0, clock: 7, epoch: 1 });
  emit({ version: 1, clock: 8, epoch: 0, method:'temporal' });
  emit({ version: 1, clock: 8.5, method:'native' });
  assert.deepEqual(reports,[]);
  emit({ version: 1, clock: 9, epoch:1, replay:2 });
  assert.deepEqual(reports.map(r => r.clock), [9]);
  stage.dispose();
  stage.dispose();
  emit({ error: true });
  assert.deepEqual(failures, []);
  assert.deepEqual(messages.slice(6).map(m => m.operation), ['stop']);
  assert.equal(window.aacMetalSession, undefined);
});

test('a ready native refresh commits after the latest in-flight tap, including a superseding tap', async t=>{
  const {stage,frame,emit,messages}=session(t);
  frame();
  emit({version:1,replay:2,method:'native',ratio:1});
  emit({capabilities:{refresh:true}});
  const next={...chart,items:chart.items.map(i=>({...i,value:i.value+2}))};
  const pending=stage.prepare(next,'one','cinematic',true);
  const {serial}=messages.at(-1);
  let selected='one';
  const committed=pending.then(()=>stage.set(next,selected,'cinematic',true,'refresh'));
  const early=stage.point(.4,.6);
  emit({prepared:serial});
  await Promise.resolve();
  assert.equal(messages.at(-1).operation,'point');
  const tap=stage.point(.6,.4).then(hit=>{ selected=hit.item.id; });
  assert.equal(await early,null);
  const {id}=JSON.parse(messages.at(-1).payload);
  emit({id,point:JSON.stringify({id:'two'})});
  await Promise.all([committed,tap]);
  const sent=JSON.parse(messages.at(-1).payload);
  assert.equal(sent.selected,'two');
  assert.equal(sent.chart.items[1].value,77);
});

test('a tap carries its original press time through delayed delivery and ignores an invalidated press', async t=>{
  const {messages,stage,frame,emit}=session(t);
  frame();
  const pressTime=performance.now()-275;
  const stamp=stage.press(.43,.51,pressTime);
  const down=JSON.parse(messages.at(-1).payload);
  assert.equal(messages.at(-1).operation,'press');
  assert.equal(down.pressedAt,stamp);
  assert.ok(Date.now()-1000*stamp>=274);
  frame();
  const tap=stage.point(.43,.51,stamp);
  const up=JSON.parse(messages.at(-1).payload);
  assert.ok(up.id>down.id);
  assert.deepEqual(up,{...down,id:up.id});
  emit({id:up.id,point:JSON.stringify({id:'two',point:{x:3,y:4,z:5}})});
  assert.equal((await tap).item,chart.items[1]);
  const stale=stage.press(.53,.54,performance.now());
  stage.cancelPick();
  const count=messages.length;
  assert.equal(stage.point(.53,.54,stale),null);
  assert.equal(messages.length,count);
});

test('Metal resolves only the current pick ticket against the active chart', async t => {
  const { messages, stage, frame, emit, generation } = session(t);
  frame();
  const request = () => JSON.parse(messages.at(-1).payload);
  const point = JSON.stringify({ id: 'two', point: { x: 7, y: 12, z: 1 } });
  const first = stage.point(0.11, 0.65);
  const old = request();
  const second = stage.point(0.22, 0.31);
  const { id } = request();
  assert.equal(await first, null);
  assert.ok(Number.isSafeInteger(id) && id > old.id);
  assert.deepEqual(request(), { id, x: 0.22, y: 0.31 });
  emit({ id: old.id, point: 'null' });
  emit({ generation: generation + 1, id, point: 'null' });
  emit({ id, point });
  assert.deepEqual(await second, { item: chart.items[1], point: JSON.parse(point).point });
  for (const bad of ['null', '{', '{"id":"unknown"}']) {
    const pending = stage.point(0.1, 0.3);
    emit({ id: request().id, point: bad });
    assert.equal(await pending, null);
  }
  for (const cancel of [() => stage.set(chart, 'two', 'cinematic', true, 'refresh'), stage.restart, stage.pause, stage.dispose]) {
    frame();
    const pending = stage.point(0.5, 0.4);
    const ticket = request().id;
    cancel();
    emit({ id: ticket, point });
    assert.equal(await pending, null);
  }
});

test('Metal holds enhanced scaling until confirmed and recovers obsolete choices',async t=>{
  const {ui,stage,messages,frame,emit} = session(t);
  assert.deepEqual(ui.resolve.options.filter(o=>o.disabled).map(o=>o.value),['temporal','spatial','adaptiveTemporal']);
  ui.resolve.value='temporal';
  emit({capabilities:{metal4Temporal:false,metal4Spatial:true}});
  assert.equal(ui.resolve.value,'auto');
  assert.deepEqual(ui.resolve.options.filter(o=>o.disabled).map(o=>o.value),['temporal','adaptiveTemporal']);
  frame();
  assert.equal(JSON.parse(messages.at(-1).payload).resolution,'auto');
  const hit=stage.point(.3,.3);
  const {id}=JSON.parse(messages.at(-1).payload);
  stage.cancelPick();
  emit({id,point:JSON.stringify({id:'one'})});
  assert.equal(await hit,null);
});

test('adaptive temporal needs a capable renderer and reports actual reconstruction and scale', t => {
  const {ui,stage,messages,frame,emit} = session(t);
  const choice = ui.resolve.options.find(o => o.value === 'adaptiveTemporal');
  emit({capabilities:{metal4Temporal:true}});
  assert.equal(choice.disabled,true);
  emit({capabilities:{metal4Temporal:true,metal4AdaptiveTemporal:true}});
  assert.equal(choice.disabled,false);
  ui.resolve.value = choice.value;
  frame();
  assert.equal(JSON.parse(messages.at(-1).payload).resolution,choice.value);
  for (const [method,ratio,label] of [['temporal',.76,'MetalFX Temporal · 76%'], ['spatial',.68,'MetalFX Spatial · 68%']]) {
    emit({version:1,replay:timeline.replay,method,ratio});
    assert.equal(ui.nativeStatus.textContent,'Metal 4 · '+label);
  }
  emit({capabilities:{metal4Temporal:true,metal4AdaptiveTemporal:false}});
  assert.equal(ui.resolve.value,'auto');
  stage.dispose();
});

test('only acknowledged native datasets accept compact selections', t=>{
  const {stage,emit,messages,frame}=session(t);
  const change=(next=chart)=>{
    stage.set(next,'two','cinematic',true,'selection');
    return JSON.parse(messages.at(-1).payload);
  };
  assert.deepEqual(change().chart,chart);
  emit({method:'native',version:1});
  assert.deepEqual(change().chart,chart);
  frame();
  emit({method:'native',version:3,replay:2});
  assert.deepEqual(change(),{selected:'two',reason:'selection',direction:1});
  assert.deepEqual(change({...chart}),{selected:'two',reason:'selection',direction:1});
  const replacement={...chart,items:[...chart.items]};
  assert.deepEqual(change(replacement).chart,replacement);
  assert.deepEqual(change().chart,chart);
});

test('a scene on the glass takes a new style as one word, and only in an app that can restyle it', t=>{
  const {stage,emit,messages,frame}=session(t);
  const change=(finish,dark=true,selected='one')=>[stage.set(chart,selected,finish,dark,'style'),JSON.parse(messages.at(-1).payload)];
  const whole=(finish,dark=true,selected='one')=>[false,{chart,selected,finish,dark,reason:'style',direction:1}];
  const word=finish=>[true,{selected:'one',reason:'style',direction:1,finish}];
  const shown=version=>{ frame(); emit({method:'native',version,replay:2}); };
  shown(1);
  assert.deepEqual(change('sculpted'),whole('sculpted'));
  emit({capabilities:{restyle:true}});
  assert.deepEqual(change('mechanical'),whole('mechanical'));
  shown(3);
  assert.deepEqual(change('holographic'),word('holographic'));
  assert.deepEqual(change('sculpted'),word('sculpted'));
  assert.deepEqual(change('sculpted',false),whole('sculpted',false));
  shown(6);
  assert.deepEqual(change('cinematic',false,'two'),whole('cinematic',false,'two'));
});

test('a filtered readout covers the prior account until a matching drawable actually presents', t => {
  const { stage, ui, emit, dialog, frame } = session(t);
  const present = (version, replay = 2) => emit({ version, replay, presented: true });
  frame();
  present(1);
  assert.equal(ui.metalLoading.hidden, true);
  const next = { ...chart, items: chart.items.map(item => ({ ...item, value: item.value + 1 })) };
  stage.set(next, 'one', 'cinematic', true, 'filter');
  assert.equal(ui.metalLoading.hidden, false);
  assert.equal(dialog.dataset.filtering, 'true');
  present(1);
  frame();
  emit({ version: 2, replay: 2, method: 'native', ratio: 1 });
  stage.set(next, 'two', 'cinematic', true, 'selection');
  frame();
  present(2);
  present(3, 1);
  emit({ version: 3, replay: 2, method: 'native', ratio: 1 });
  assert.equal(ui.metalLoading.hidden, false);
  assert.equal(dialog.dataset.filtering, 'true');
  present(3);
  assert.equal(ui.metalLoading.hidden, true);
  assert.equal(dialog.dataset.filtering, undefined);
  stage.set(next, 'two', 'cinematic', true, 'refresh');
  assert.equal(dialog.dataset.filtering, undefined);
  stage.set(null, undefined, 'cinematic', true, 'filter');
  assert.equal(dialog.dataset.filtering, 'true');
  stage.dispose();
  assert.equal(dialog.dataset.filtering, undefined);
});

test('unacknowledged filters survive a coalesced tap and clear the outgoing readings', t=>{
  const {stage, emit, messages, frame} = session(t);
  const payload=()=>JSON.parse(messages.at(-1).payload);
  const next={...chart,items:chart.items.map(item=>({...item,value:item.value+4}))};
  stage.set(chart,'one','cinematic',true,'exhibit');
  frame();
  stage.set(next,'one','cinematic',true,'filter');
  emit({version:2,replay:2,method:'native'});
  stage.set(next,'two','cinematic',true,'selection');
  assert.deepEqual(payload(),{chart:next,selected:'two',finish:'cinematic',dark:true,reason:'filter',direction:1});
  stage.set(next,'one','cinematic',true,'refresh');
  assert.equal(payload().reason,'filter');
  frame();
  emit({version:5,replay:2,method:'native'});
  stage.set(next,'two','cinematic',true,'selection');
  assert.deepEqual(payload(),{selected:'two',reason:'selection',direction:1});
});

test('a pending filter survives an empty chart, navigation and a style change until presentation', t => {
  const {stage, emit, frame, messages, dialog} = session(t);
  const next = {...chart,kind:'deck',items:[{id:'new',value:50}]};
  const payload = () => JSON.parse(messages.at(-1).payload);
  frame();
  stage.set(null, undefined, 'cinematic', true, 'filter');
  stage.set(next, 'new', 'cinematic', true, 'exhibit');
  assert.equal(payload().reason, 'filter');
  assert.deepEqual(payload().chart, next);
  frame();
  emit({version:3, replay:2, method:'native'});
  stage.set(next, 'new', 'glass', true, 'style');
  assert.equal(payload().reason, 'filter');
  frame();
  emit({version:3, replay:2, presented:true});
  assert.equal(dialog.dataset.filtering, 'true');
  emit({version:4, replay:2, presented:true});
  assert.equal(dialog.dataset.filtering, undefined);
  stage.set(chart, 'one', 'glass', true, 'exhibit');
  assert.equal(payload().reason, 'exhibit');
});

test('controls that fade name no room of their own, controls that stay keep theirs', t => {
  const { messages, frame } = session(t);
  const room = () => JSON.parse(JSON.parse(messages.findLast(m => m.operation === 'plan').payload).layout).size;
  const assist = assistive => {
    window.aacNativeHinge = { assistive };
    frame();
  };
  frame();
  assert.deepEqual(room(), glass);
  assist(true);
  assert.deepEqual(room(), { ...glass, ...controls });
  assist(false);
  assert.deepEqual(room(), glass);
});

test('a scene opened with VoiceOver or Switch Control keeps clear of the controls from its first picture on', t => {
  const { messages, frame } = session(t);
  window.aacNativeHinge = { assistive: true };
  frame();
  const plans = messages.filter(m => m.operation === 'plan');
  assert.equal(plans.length, 1);
  assert.deepEqual(JSON.parse(JSON.parse(plans[0].payload).layout).size, { ...glass, ...controls });
});

test('resizes and changed crease geometry invalidate queued native picks without disturbing a stable layout',async t=>{
  const {stage,messages,frame,emit}=session(t);
  frame();
  for(const change of [()=>stage.resize(),()=>frame({...config,hinge:.58}),()=>frame({...config,angle:147})]){
    const pick=stage.point(.4,.51);
    const {id}=JSON.parse(messages.at(-1).payload);
    change();
    emit({id,point:JSON.stringify({id:'two'})});
    assert.equal(await pick,null);
  }
  frame();
  const pick=stage.point(.4,.51);
  const {id}=JSON.parse(messages.at(-1).payload);
  frame();
  emit({id,point:JSON.stringify({id:'two'})});
  assert.equal((await pick).item.id,'two');
});
