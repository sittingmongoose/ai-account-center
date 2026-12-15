import test from 'node:test';
import assert from 'node:assert/strict';
import { soundscape,levels } from '../hologram/audio.js';
import { reels } from '../hologram/recordings.js';
import { studio,fixtureBank,openFixture,tick } from './sound-fixture.mjs';

function suite(t, controlled = false) {
  const initial = globalThis.AudioContext;
  const recent = [];
  const requests = [];
  let active = true;
  const { ui, controls }=studio();
  globalThis.AudioContext = function() {
    const graph=studio();
    recent.push(graph);
    return graph.context;
  };
  function load(context, key, kind, signal) {
    const request={context,key,kind,signal};
    requests.push(request);
    if (!controlled) return openFixture(context,key,kind);
    return new Promise((resolve,reject)=>{
      request.ready = () => resolve(openFixture(context,key,kind));
      request.reject = reject;
    });
  }
  const mixer=soundscape(controls,()=>active,()=>{},load);
  const choose = key => {
    ui[key].checked=!ui[key].checked;
    ui[key].onchange();
  };
  t.after(()=>{
    mixer.stop();
    if(initial===undefined) delete globalThis.AudioContext;
    else globalThis.AudioContext=initial;
  });
  return { ui,mixer,choose,recent,requests,leave(){active=false;} };
}

function openFirst(t,controlled) {
  const x=suite(t,controlled);
  x.mixer.place('skyline');
  x.mixer.frame(.2,true,false,.8,[.2,-.3],[.3,.7]);
  return x;
}

test('no download, decoder or context until the first gesture, then just the enabled channel of this scene', async t => {
  const {ui,mixer,choose,recent,requests}=openFirst(t);
  mixer.cue('tap');
  mixer.focus(true);
  mixer.pause();
  mixer.place('ribbon');
  assert.equal(recent.length,0);
  assert.equal(requests.length,0);
  choose('music');
  await tick();
  assert.equal(recent.length,1);
  assert.deepEqual(requests.map(r=>[r.key,r.kind]),[['music','ribbon']]);
  const {context,buffers}=recent[0];
  assert.equal(buffers.length,1);
  assert.equal(buffers[0].buffer.url,reels.music.ribbon.url);
  assert.ok(buffers[0].loop);
  assert.ok(!ui.ambience.checked && !ui.sounds.checked && ui.music.checked);
  mixer.place('ribbon');
  for(let i=0;i<10;i++) mixer.frame(i,true,true,1);
  assert.equal(buffers.length,1);
  choose('music');
  assert.equal(context.state,'closed');
  assert.ok(buffers[0].off);
  ui.sound.onclick();
  await tick();
  assert.equal(recent.length,2);
  assert.ok(!ui.ambience.checked && !ui.sounds.checked && ui.music.checked);
  mixer.stop();
  assert.equal(recent[1].context.state,'closed');
});

test('a redirect discards a late decoder, skips abandoned work and never plays more than the requested score',async t=>{
  const {choose,requests,mixer,recent}=openFirst(t,true);
  choose('music');
  mixer.place('ribbon');
  mixer.place('columns');
  mixer.place('deck');
  assert.equal(requests.length,1);
  assert.ok(requests[0].signal.aborted);
  requests[0].ready();
  await tick();
  assert.equal(requests.length,2);
  assert.equal(requests[1].kind,'deck');
  assert.equal(recent[0].buffers.length,0);
  requests[1].ready();
  await tick();
  assert.equal(recent[0].buffers.length,1);
  assert.equal(recent[0].buffers[0].buffer.url,reels.music.deck.url);
  mixer.place('skyline');
  await tick();
  const retry=requests.at(-1);
  mixer.place('deck');
  assert.ok(retry.signal.aborted);
  retry.reject(new Error('Aborted'));
  await tick();
  assert.equal(recent[0].buffers.length,1);
  assert.equal(recent[0].context.state,'running');
});

test('a score redirected before the next beat returns to the audible band with no duplicate or lost fade',async t=>{
  const {choose,mixer,recent,requests,ui}=openFirst(t);
  choose('music');
  await tick();
  const {context,buffers}=recent[0];
  context.currentTime=.4;
  mixer.place('ribbon');
  await tick();
  assert.equal(buffers.length,2);
  assert.ok(buffers[1].when>context.currentTime);
  const first=buffers[0].connects[0];
  assert.equal(first.gain.events.at(-1)[1],0);
  mixer.place('skyline');
  await tick();
  assert.ok(buffers[1].off);
  assert.ok(!buffers[0].off);
  assert.equal(first.gain.events.at(-1)[1],levels.music);
  assert.equal(requests.length,2);
  assert.ok(ui.music.checked);
  mixer.place('ribbon');
  await tick();
  mixer.place('deck');
  await tick();
  assert.equal(buffers.length,4);
  assert.ok(buffers[2].off);
  assert.ok(!buffers[0].off && !buffers[3].off);
  assert.equal(buffers[3].buffer.url,reels.music.deck.url);
  assert.equal(first.gain.events.at(-1)[2],buffers[3].when);
});

test('changing scene, zoom and replay keep musical time while a paused channel resumes on the same note',async t=>{
  const {choose,mixer,recent}=openFirst(t);
  choose('music');
  await tick();
  const {context,buffers}=recent[0];
  choose('sounds');
  await tick();
  context.currentTime=18;
  mixer.focus(true);
  mixer.cue('replay');
  mixer.frame(0,true,true,0);
  const bus=buffers[0].connects[0];
  assert.equal(bus.gain.events.at(-1)[1],levels.music*.68);
  mixer.frame(.1,true,false,0);
  assert.equal(bus.gain.events.at(-1)[1],levels.music);
  assert.equal(buffers.filter(s=>s.loop).length,1);
  choose('music');
  assert.equal(bus.gain.events.at(-1)[1],0);
  context.currentTime=36;
  choose('music');
  await tick();
  const resumed=buffers.at(-1);
  assert.equal(resumed.buffer.url,buffers[0].buffer.url);
  assert.ok(Math.abs(resumed.offset-buffers[0].offset-(18-buffers[0].when))<1e-8);
  context.currentTime=43;
  mixer.place('ribbon');
  await tick();
  const change=buffers.at(-1).when;
  assert.ok(change>43 && change<43.27);
  context.currentTime=71;
  mixer.place('skyline');
  await tick();
  assert.ok(Math.abs(buffers.at(-1).offset-resumed.offset-(change-resumed.when))<1e-8);
});

test('mute and exit abort every request, release the context and ignore late decode results after reopening',async t=>{
  const {ui,requests,recent,mixer}=openFirst(t,true);
  for (let i=0;i<2;i++) {
    if (i) mixer.frame(.6,true,false,.8,[.2,-.3],[.3,.7]);
    ui.sound.onclick();
    assert.equal(requests.length,3*(i+1));
    assert.deepEqual(requests.slice(i*3).map(r=>r.key).sort(),['ambience','music','sounds']);
    if(i===0)ui.sound.onclick();
    else mixer.stop();
    assert.equal(recent[i].context.state,'closed');
    for(const job of requests.slice(i*3)){
      assert.ok(job.signal.aborted);
      job.ready();
    }
  }
  await tick();
  assert.ok(recent.every(a=>!a.buffers.length));
  assert.ok(ui.audioError.hidden);
});

test('interruption and load failure show retry, preserve channels and release the old graph',async t=>{
  const {ui,choose,requests,recent,leave}=openFirst(t,true);
  choose('music');
  requests[0].reject(new Error('Unavailable'));
  await tick();
  assert.ok(!ui.audioError.hidden && !ui.audioStatus.hidden);
  assert.equal(recent[0].context.state,'closed');
  assert.equal(ui.sound['aria-label'],'Retry sound');
  ui.sound.onclick();
  requests[1].ready();
  await tick();
  assert.ok(ui.music.checked && ui.audioError.hidden && !ui.sounds.checked);
  const {context,buffers}=recent[1];
  context.state='interrupted';
  context.onstatechange();
  assert.equal(context.state,'closed');
  assert.ok(buffers[0].off && !ui.audioStatus.hidden);
  ui.sound.onclick();
  leave();
  requests[2].ready();
  await tick();
  assert.equal(recent[2].context.state,'closed');
  assert.ok(ui.audioError.hidden);
});

test('a missing environment does not silence music or taps, and retry only opens the failed channel',async t=>{
  const {requests,recent,ui,choose,mixer}=openFirst(t,true);
  ui.sound.onclick();
  for(const request of requests) {
    if(request.key==='ambience') request.reject(new Error('Unavailable'));
    else request.ready();
  }
  await tick();
  const {context,buffers}=recent[0];
  assert.equal(context.state,'running');
  assert.ok(ui.music.checked && ui.sounds.checked && !ui.ambience.checked);
  assert.ok(!ui.audioError.hidden && ui.audioError.textContent.includes('Environment'));
  for(let t=0;t<200;t++)mixer.frame(t/60,true,false,0);
  assert.equal(requests.length,3);
  context.currentTime=2;
  const prior=buffers.length;
  mixer.cue('tap');
  assert.ok(buffers.length>prior);
  choose('ambience');
  await tick();
  assert.equal(requests.length,4);
  assert.equal(requests[3].key,'ambience');
  requests[3].ready();
  await tick();
  assert.ok(ui.audioError.hidden && ui.ambience.checked);
  assert.equal(recent.length,1);
  const songs=buffers.filter(s=>s.buffer.url===reels.music.skyline.url);
  assert.equal(songs.length,1);
  assert.ok(!songs[0].off);
  assert.ok(buffers.some(s=>s.buffer.url===reels.ambience.skyline.url));
});

test('Environment waits for the presented landscape after a muted trip, replay and master mute',async t=>{
  const {mixer,ui,recent,requests,choose}=openFirst(t);
  ui.sound.onclick();
  await tick();
  mixer.frame(6.4,true,false,0);
  choose('ambience');
  mixer.place('ribbon');
  mixer.pause(true);
  choose('ambience');
  await tick();
  const fields=()=>requests.filter(x=>x.key==='ambience').map(x=>x.kind);
  assert.deepEqual(fields(),['skyline']);
  const before=recent[0].buffers.length;
  mixer.frame(.12,true,false,0);
  await tick();
  assert.deepEqual(fields(),['skyline','ribbon']);
  assert.ok(recent[0].buffers.length>before);
  assert.ok(recent[0].buffers.slice(before).every(s=>s.buffer.url===reels.ambience.ribbon.url));
  choose('ambience');
  mixer.pause(true);
  choose('ambience');
  await tick();
  assert.deepEqual(fields(),['skyline','ribbon']);
  mixer.frame(0,true,false,0);
  await tick();
  assert.deepEqual(fields(),['skyline','ribbon','ribbon']);
  ui.sound.onclick();
  ui.sound.onclick();
  await tick();
  assert.deepEqual(fields(),['skyline','ribbon','ribbon']);
  mixer.frame(5.5,true,false,0);
  await tick();
  assert.deepEqual(fields(),['skyline','ribbon','ribbon','ribbon']);
});

test('a departure only moves a playing environment and cannot reopen a bank after re-enabling',async t=>{
  const {mixer,ui,recent,requests,choose}=openFirst(t);
  ui.sound.onclick();
  await tick();
  const {buffers}=recent[0];
  const fields=()=>requests.filter(r=>r.key==='ambience').map(r=>r.kind);
  const sky=()=>buffers.filter(x=>x.buffer.url===reels.ambience.skyline.url);
  const started=sky().length;
  assert.ok(started>0);
  choose('ambience');
  mixer.place('ribbon');
  mixer.pause(true);
  choose('ambience');
  mixer.frame(6.55,true,false,0,[.5,.1],[.3,.2],'skyline');
  await tick();
  assert.deepEqual(fields(),['skyline']);
  assert.equal(sky().length,started);
  mixer.place('heat');
  mixer.frame(.15,true,false,0,[],[],'ribbon');
  mixer.frame(6.6,true,false,0,[],[],'skyline');
  await tick();
  assert.deepEqual(fields(),['skyline']);
  mixer.frame(.23,true,false,0,[],[],'heat');
  await tick();
  assert.deepEqual(fields(),['skyline','heat']);
  mixer.frame(.27,true,false,0,[],[],'ribbon');
  mixer.frame(6.7,true,false,0,[],[],'skyline');
  await tick();
  assert.deepEqual(fields(),['skyline','heat']);
  assert.equal(sky().length,started);
});

test('a late environment decode cannot give ownership to a scene that never played',async t=>{
  const {mixer,recent,requests,choose}=openFirst(t,true);
  choose('ambience');
  const abandoned=requests[0];
  assert.equal(abandoned.kind,'skyline');
  mixer.place('ribbon');
  mixer.frame(.3,true,false,0,[],[],'skyline');
  abandoned.ready();
  await tick();
  assert.equal(recent[0].buffers.length,0);
  assert.ok(abandoned.signal.aborted);
  assert.equal(requests.length,1);
  mixer.frame(.5,true,false,0,[],[],'ribbon');
  await tick();
  assert.equal(requests.length,2);
  assert.equal(requests[1].kind,'ribbon');
  requests[1].ready();
  await tick();
  assert.ok(recent[0].buffers.length>0);
  assert.ok(recent[0].buffers.every(b=>b.buffer.url===reels.ambience.ribbon.url));
});

test('a stalled environment fades the departed world on presentation and retries without stopping music',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const {mixer,ui,recent,requests,choose}=openFirst(t,true);
  ui.sound.onclick();
  for (const r of requests) r.ready();
  await tick();
  const {buffers,nodes,context}=recent[0];
  const original=nodes.find(x=>x.gain?.events.some(e=>e[1]===levels.ambience && e[3]===.046));
  assert.ok(original);
  context.currentTime=6;
  mixer.frame(6,true,false,0);
  mixer.place('ribbon');
  mixer.frame(6.1,true,false,0,[],[],'skyline');
  await tick();
  assert.equal(requests.at(-1).key,'music');
  requests.at(-1).ready();
  await tick();
  assert.equal(original.gain.value,levels.ambience);
  mixer.frame(.1,true,false,0);
  await tick();
  const stalled=requests.at(-1);
  assert.equal(stalled.key,'ambience');
  assert.equal(stalled.kind,'ribbon');
  assert.equal(original.gain.value,0);
  mixer.frame(6.23,true,false,0,[],[],'skyline');
  await tick();
  assert.equal(requests.at(-1),stalled);
  assert.ok(!stalled.signal.aborted);
  t.mock.timers.tick(1250);
  assert.ok(original.off);
  assert.ok(buffers.filter(x=>x.buffer.url===reels.ambience.skyline.url).every(x=>x.off));
  t.mock.timers.tick(16000);
  await tick();
  assert.ok(stalled.signal.aborted && !ui.ambience.checked && !ui.audioError.hidden);
  assert.ok(ui.music.checked && ui.sounds.checked && context.state==='running');
  choose('ambience');
  mixer.frame(17.5,true,false,0);
  await tick();
  const retry=requests.at(-1);
  assert.notEqual(retry,stalled);
  retry.ready();
  await tick();
  const played=buffers.length;
  assert.ok(buffers.some(x=>x.buffer.url===reels.ambience.ribbon.url));
  stalled.ready();
  await tick();
  assert.equal(buffers.length,played);
  assert.ok(ui.ambience.checked && ui.audioError.hidden);
});

test('Crater Cove stays at full score until the presented thunder has a player, including failure and retry', async t => {
  const {ui,mixer,choose,recent,requests}=suite(t,true);
  const job=key=>requests.findLast(r=>r.key===key);
  mixer.place('ring');
  mixer.frame(12.55,true,false,0);
  ui.sound.onclick();
  job('music').ready();
  await tick();
  const song=recent[0].buffers.find(s=>s.buffer.url===reels.music.ring.url);
  const gain=()=>song.connects[0].gain.value;
  assert.equal(gain(),levels.music,'no duck while thunder is loading');
  mixer.frame(12.56,true,false,0);
  assert.equal(gain(),levels.music);
  job('ambience').reject(new Error('unavailable'));
  await tick();
  assert.ok(!ui.ambience.checked);
  assert.equal(gain(),levels.music,'no clock follows failure on Metal');
  choose('ambience');
  mixer.frame(12.55,true,false,0);
  await tick();
  assert.equal(gain(),levels.music);
  job('ambience').ready();
  await tick();
  assert.equal(gain(),levels.music*.55,'join an active strike when the field arrives');
  mixer.focus(true);
  assert.equal(gain(),levels.music*(.68*.55));
  choose('ambience');
  assert.equal(gain(),levels.music*.68,'disabling Environment stops ducking before another presentation');
  mixer.focus(false);
  assert.equal(gain(),levels.music);
});

test('a departing recording at a thunder timestamp never ducks the incoming score', async t => {
  const {ui,mixer,requests,recent}=openFirst(t,true);
  ui.sound.onclick();
  requests.find(r=>r.key==='ambience').ready();
  await tick();
  mixer.frame(12.55,true,false,0);
  mixer.place('ring');
  requests.find(r=>r.key==='music').ready();
  await tick();
  requests.findLast(r=>r.key==='music').ready();
  await tick();
  const song=recent[0].buffers.find(s=>s.buffer.url===reels.music.ring.url);
  const gain=()=>song.connects[0].gain.value;
  assert.equal(gain(),levels.music);
  mixer.frame(12.55,true,false,0,undefined,undefined,'skyline');
  assert.equal(gain(),levels.music);
  mixer.frame(12.55,true,false,0);
  assert.equal(gain(),levels.music);
  await tick();
  requests.findLast(r=>r.key==='ambience').ready();
  await tick();
  assert.equal(gain(),levels.music*.55);
  mixer.pause();
  assert.equal(gain(),levels.music);
});

test('the audible Cove song recovers as thunder ends even if the next song is delayed', async t => {
  const {ui,mixer,recent,requests}=suite(t,true);
  mixer.place('ring');
  mixer.frame(12.55,true,false,0);
  ui.sound.onclick();
  requests.find(r=>r.key==='ambience').ready();
  await tick();
  requests.find(r=>r.key==='music').ready();
  await tick();
  recent[0].context.currentTime=1;
  const song=recent[0].buffers.find(s=>s.buffer.url===reels.music.ring.url);
  const gain=()=>song.connects[0].gain.value;
  assert.equal(gain(),levels.music*.55);
  mixer.place('deck');
  mixer.frame(12.85,true,false,0,undefined,undefined,'ring');
  assert.equal(gain(),levels.music,'the outgoing field passed the strike');
  mixer.frame(13,true,false,0);
  await tick();
  assert.equal(requests.findLast(r=>r.key==='music').kind,'deck');
  assert.ok(!song.off);
  assert.equal(gain(),levels.music,'the audible song holds its level while Kyoto loads');
});
