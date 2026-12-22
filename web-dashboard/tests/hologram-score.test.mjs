import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { reels } from '../hologram/recordings.js';
import { decodedReels,openBank,recordingBank } from '../hologram/landscape-samples.js';
import { allPlaces, studio } from './sound-fixture.mjs';
import { decodePCM, packed } from './sound-recordings.mjs';

function fake(rate, channels, frames, label = '') {
  const data=Array.from({length:channels},()=>new Float32Array(frames));
  return {
    sampleRate:rate,numberOfChannels:channels,length:frames,duration:frames/rate,label,
    getChannelData(index){return data[index];},
  };
}

function fixture(rate) {
  const {context,buffers}=studio();
  const length=44100*2, input=fake(rate,2,2*rate);
  const reel={frames:length, channels:2, clips:{city:[4410,44100,true],cab:[61740,15435,false]}};
  for(let side=0;side<2;side++) {
    const data=input.getChannelData(side);
    for(let i=0;i<data.length;i++) data[i]=Math.cos(i*2*Math.PI/rate*220+side);
    data.fill(.5,1.095*rate,1.1*rate);
  }
  return {context,buffers,reel,input};
}

for(const rate of [32000,44100,48000,96000]){
  test(rate+' Hz resampling keeps loops complete, smooths their last milliseconds and stops one-shots at their own edge',()=>{
    const {context,buffers,reel,input}=fixture(rate);
    const bank=recordingBank(reel,input);
    const city=bank.clips.get('city');
    assert.equal(city.start,.1);
    assert.equal(city.duration,1);
    const last=rate/10+rate-1;
    for(let side=0;side<2;side++){
      const a=input.getChannelData(side);
      assert.ok(Math.abs(a[last-12]-a[rate/10-13])<.003);
      assert.ok(Math.abs(a[last]-(a[rate/10-1]+Math.cos(side))*.5)<.0001);
      assert.equal(a[last],a[rate/10]);
      for (let i=-12;i<12;i++) {
        const at=i<=0?last+i:rate/10+i-1;
        assert.ok(Math.abs(a[at]-a[at-1])<1.08*220*2*Math.PI/rate);
      }
      assert.ok(Math.abs(a[last+1]-Math.cos(side))<.000001);
    }
    const loop=context.createBufferSource();
    city.play(loop,5,907.25);
    assert.ok(loop.loop);
    assert.equal(loop.offset,.35);
    assert.equal(loop.loopEnd,1.1);
    const cab=bank.clips.get('cab');
    const src=context.createBufferSource();
    assert.ok(cab.play(src,11,.18));
    assert.ok(!src.loop);
    assert.ok(Math.abs(src.offset-1.58)<1e-8);
    assert.ok(Math.abs(src.length-.17)<1e-8);
    assert.equal(cab.play(context.createBufferSource(),15,.36),false);
    assert.equal(buffers.at(-1).when,undefined);
  });
}

test('the first guard samples repeat the repaired start if WebKit crosses the exclusive end', () => {
  let loops = 0, extended = 0;
  for (const reel of [...Object.values(reels.music), ...Object.values(reels.ambience)]) {
    const clips = Object.values(reel.clips).sort((a,b) => a[0] - b[0]);
    assert.equal(reel.loopPadding, 3087);
    for (let i=0;i<clips.length;i++) {
      const [first, count, loop] = clips[i];
      if (!loop) continue;
      loops++;
      const next = clips[i+1] ?? [reel.frames];
      assert.ok(first + count + reel.loopPadding <= next[0] - (next[2] ? reel.loopPadding : 0));
      for (const hz of [44100,48000]) {
        const start = Math.round(first / 44100 * hz);
        const frames = Math.round(count / 44100 * hz);
        if ((start / hz + frames / hz) * hz > start + frames) extended++;
      }
    }
  }
  assert.equal(loops, 47);
  assert.ok(extended > 0);
  for (const hz of [32000,44100,48000,96000]) {
    const {reel,input} = fixture(hz);
    const end = hz + hz / 10;
    const start = hz / 10;
    for(let c=0;c<2;c++) input.getChannelData(c).fill(-.99,end,end+13);
    recordingBank({...reel,loopPadding:3087},input);
    for(let c=0;c<2;c++) {
      const data=input.getChannelData(c);
      assert.deepEqual(data.slice(end,end+12),data.slice(start,start+12));
      assert.equal(data[end-1],data[end]);
      assert.equal(data[end+12],Math.fround(-.99));
    }
  }
});

test('an untrimmed MP3 counts encoder and decoder delay once and rejects damaged or short reels',()=>{
  const {reel}=fixture(44100);
  const longer=fake(44100,2,reel.frames+1874);
  const bank=recordingBank(reel,longer);
  assert.equal(bank.clips.get('city').start,(4410+1105)/44100);
  for (const [channels,samples] of [[1,0],[2,-140],[2,3529]]) {
    assert.throws(()=>recordingBank(reel,fake(44100,channels,reel.frames+samples)), /format/);
  }
  for(const clip of [[1,22050,true],[1,120,true],[-100,22050,false],[0,0,false],[14420,100000,true]]){
    assert.throws(()=>recordingBank({...reel,clips:{bad:clip}},fake(44100,2,reel.frames)), /cue/);
  }
});

function intercept(t,key,fn){
  const old=Object.getOwnPropertyDescriptor(globalThis,key);
  Object.defineProperty(globalThis,key,{value:fn,configurable:true,writable:true});
  t.after(()=>{
    if(old)Object.defineProperty(globalThis,key,old);
    else delete globalThis[key];
  });
}

test('network and cached startup both verify the exact signed-in page recording before decoding',async t=>{
  const requests=[],reads=[];
  const reel=reels.sounds;
  const original=packed(reel);
  const controller=new AbortController();
  const signal=controller.signal;
  let source=new Response(original);
  intercept(t,'fetch',async(url,init)=>{
    requests.push({url,init});
    if(!source)throw Error('offline');
    return source;
  });
  const decoder={decodeAudioData(bytes){
    assert.deepEqual(Buffer.from(bytes),original);
    reads.push(bytes.byteLength);
    return fake(44100,reel.channels,reel.frames);
  }};
  const run=()=>openBank(decoder,'sounds','ring',signal);
  const bank=await run();
  assert.ok(bank.clips.has('stack-tap'));
  assert.equal(requests[0].url,reel.url);
  assert.equal(requests[0].init.signal,signal);
  assert.equal(requests[0].init.mode,'same-origin');
  const cached=[];
  intercept(t,'caches',{
    async keys(){return ['unrelated','aac-shell-abc','aac-shell-stale','aac-shell-older'];},
    async open(name){return {match(url){
      assert.equal(url,reel.url);
      cached.push(name);
      if(name==='aac-shell-stale') return new Response(original.slice(1));
      return name==='aac-shell-older'?new Response(original):undefined;
    }};},
  });
  source=null;
  assert.ok((await run()).clips.has('ribbon-on'));
  assert.deepEqual(cached,['aac-shell-abc','aac-shell-stale','aac-shell-older']);
  controller.abort();
  await assert.rejects(run(),/offline/);
  assert.equal(cached.length,3);
  assert.equal(reads.length,2);
});

test('all seventeen recordings survive a broken cache upgrade, eviction and offline return with identical PCM', async t => {
  const entries = [['sounds', allPlaces[0], reels.sounds]];
  for (const place of allPlaces) {
    for (const channel of ['music', 'ambience']) entries.push([channel, place, reels[channel][place]]);
  }
  const library = new Map(entries.map(([, , reel]) => [reel.url, reel]));
  assert.equal(library.size, 17);
  let offline = false, reads = 0, decodes = 0, requested;
  intercept(t, 'fetch', async url => {
    reads++;
    requested = library.get(url);
    assert.ok(requested, url);
    if (offline) throw Error('offline');
    return new Response(packed(requested));
  });
  intercept(t, 'caches', {
    async keys() { return ['aac-shell-incomplete', 'aac-shell-last-good']; },
    async open(name) {
      return { match(url) {
        assert.equal(url, requested.url);
        const data = packed(requested);
        if (name === 'aac-shell-incomplete') data[0] ^= 1;
        return new Response(data);
      } };
    },
  });
  const context = {
    sampleRate: 44100,
    decodeAudioData(bytes) {
      decodes++;
      const input = Buffer.from(bytes);
      assert.ok(input.equals(packed(requested)), requested.url);
      return decodePCM(requested, input);
    },
  };
  const limit = 180 * 1024 * 1024;
  const cache = decodedReels(context, limit);
  const signal = new AbortController().signal;
  const original = new Map();
  for (const returning of [false, true]) {
    offline = returning;
    cache.clear();
    assert.equal(cache.bytes, 0);
    for (const [channel, place, reel] of entries) {
      const bank = await cache.open(channel, place, signal, openBank);
      assert.equal(bank.bytes, reel.frames * reel.channels * 4);
      assert.ok(cache.bytes >= bank.bytes && cache.bytes <= limit);
      assert.equal(await cache.open(channel, place, signal, openBank), bank);
      assert.equal(bank.clips.size, Object.keys(reel.clips).length);
      const hash = createHash('sha256');
      for (const [name, [offset, length, loop]] of Object.entries(reel.clips)) {
        const voice = { start() {} };
        const clip = bank.clips.get(name);
        assert.equal(clip.start, offset / context.sampleRate);
        assert.equal(clip.duration, length / context.sampleRate);
        assert.equal(clip.loop, loop);
        assert.ok(clip.play(voice, 0));
        for (let side = 0; side < reel.channels; side++) {
          const data = voice.buffer.getChannelData(side).subarray(offset, offset + length);
          let energy = 0;
          for (let i = 0; i < data.length; i++) energy += data[i] * data[i];
          assert.ok(Number.isFinite(energy) && energy > 0, name);
          hash.update(data);
        }
      }
      const digest = hash.digest('hex');
      if (returning) assert.equal(digest, original.get(reel.url), reel.url);
      else original.set(reel.url, digest);
    }
  }
  assert.equal(reads, 2 * entries.length);
  assert.equal(decodes, reads);
});

test('a wrong full-length recording, redirected payload, failed status or truncated upload cannot reach a decoder', async t=>{
  const reel=reels.sounds;
  const data=packed(reel);
  const controller=new AbortController();
  let source,called=0;
  data[4092]^=57;
  assert.ok(!reel.url.includes(createHash('sha256').update(data).digest('hex').slice(0,12)));
  intercept(t,'fetch',async()=>source);
  for(const response of [new Response(data),{ok:true,redirected:true},new Response(data,{status:403}),new Response(data.subarray(0,-1))]) {
    source=response;
    await assert.rejects(openBank({decodeAudioData(){called++;}},'sounds','stack',controller.signal), /recording/);
  }
  assert.equal(called,0);
});

test('a scene discarded while fetching or decoding never returns a playable bank',async()=>{
  const job=new AbortController();
  const bytes=new ArrayBuffer(8);
  let calls=0;
  const context={decodeAudioData(b){
    calls++;
    assert.equal(b,bytes);
    job.abort();
    return null;
  }};
  assert.equal(await openBank(context,'music','deck',job.signal,()=>bytes),undefined);
  assert.equal(await openBank(context,'music','ring',job.signal,()=>bytes),undefined);
  assert.equal(calls,1);
});

test('all eight songs are full, separate and joined only to their own preroll and tail',()=>{
  let total=0;
  for(const kind of allPlaces) {
    const reel=reels.music[kind];
    assert.equal(reel.channels,2);
    assert.deepEqual(Object.keys(reel.clips),[kind]);
    const bytes=packed(reel);
    total+=bytes.length;
    assert.ok(bytes.length<=4*1024*1024);
    assert.ok(bytes.length>128*1000/8*reel.frames/44100);
    assert.ok(bytes.includes('Xing') || bytes.includes('Info'));
  }
  assert.ok(total<32*1024*1024);
});
