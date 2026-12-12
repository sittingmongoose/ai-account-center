import test from 'node:test';
import assert from 'node:assert/strict';
import { instrument } from '../hologram/orchestra.js';
import { orchestra, sampleRate } from '../hologram/sound-bank.js';
import { scoreBar } from '../hologram/score.js';
import { scenes } from '../hologram/score-scenes.js';

const pitch = note => 440 * Math.pow(2,(note-69)/12);

function renderer() {
  const nodes = [], buffers = [];
  const parameter = () => ({
    value: 0, events: [],
    setValueAtTime(value, time) { this.events.push([value,time]); },
    linearRampToValueAtTime(value, time) { this.events.push([value,time]); },
    setValueCurveAtTime(curve, time, length) {
      this.events.push([curve[0], time],[curve.at(-1), time+length]);
    },
  });
  const node = data => ({
    ...data,
    connect(target) { this.bus=target; return target; },
    disconnect() { this.bus=null; },
  });
  return {
    nodes, buffers,
    createBuffer(channels, size, rate) {
      assert.equal(channels, 1);
      assert.equal(rate, 24000);
      const data = new Float32Array(size);
      buffers.push(data);
      return { duration:size/rate,getChannelData:()=>data };
    },
    createBufferSource() {
      const source = node({
        playbackRate:parameter(), detune:parameter(),
        start(time) { this.begin=time; },
        stop(time) { this.end=time; },
      });
      nodes.push(source);
      return source;
    },
    createPeriodicWave() { return {}; },
    createOscillator() {
      return Object.assign(this.createBufferSource(),{frequency:parameter(), setPeriodicWave(){}});
    },
    createGain: () => node({ gain:parameter() }),
    createStereoPanner: () => node({ pan:parameter() }),
  };
}

test('recorded instruments decode individually and share decoded samples only within the same mix',()=>{
  const first = renderer(), second = renderer();
  const note = instrument(first,'felt',pitch(60));
  assert.equal(first.buffers.length,1);
  assert.equal(note.playbackRate.value,1);
  assert.equal(instrument(first,'felt',pitch(61)).buffer,note.buffer);
  assert.equal(first.buffers.length,1);
  assert.notEqual(instrument(second,'felt',pitch(61)).buffer,note.buffer);
  assert.ok(Math.abs(instrument(first,'felt',pitch(61)).playbackRate.value-2**(1/12))<1e-6);
});

test('all 34 orchestral recordings have clean sustained loops or natural decaying tails',()=>{
  const context=renderer();
  let bytes=0;
  for(const [name,takes] of Object.entries(orchestra)) {
    for(const [note,repeat] of takes) {
      const voice = instrument(context,name,pitch(note));
      const data = voice.buffer.getChannelData(0);
      bytes += data.byteLength;
      assert.ok(data.every(value=>Number.isFinite(value) && Math.abs(value)<4));
      assert.ok(Math.abs(data[0]) < .002 && Math.abs(voice.playbackRate.value-1)<1e-6);
      assert.ok(voice.buffer.duration>.65 && voice.buffer.duration<=3.3);
      if (!repeat) {
        assert.ok(!voice.loop && Math.abs(data.at(-1)) < .01);
        continue;
      }
      assert.ok(voice.loop);
      assert.equal(voice.loopStart*sampleRate,repeat);
      assert.equal(voice.loopEnd,voice.buffer.duration);
      assert.ok(voice.loopEnd-voice.loopStart>1.4);
      let power=0,slope=0;
      for(let i=repeat;i<data.length;i++){
        power+=data[i]**2;
        slope+=(data[i]-data[i-1])**2;
      }
      const rms=Math.sqrt(power/(data.length-repeat));
      assert.ok(rms>.42 && rms<.65);
      assert.ok(Math.abs(data.at(-1)-data[repeat]) < 3.3*Math.sqrt(slope/(data.length-repeat)));
    }
  }
  assert.equal(context.buffers.length,34);
  assert.ok(bytes < 8*1024*1024);
});

test('the entire landscape score uses the tuned samples and releases foreground voices through the supplied bus',()=>{
  const context = renderer();
  for (const kind of Object.keys(scenes)) {
    const bus = {};
    const from = context.nodes.length;
    for(let i=0;i<16;i++) scoreBar(context,bus,1+i*6,i,kind);
    const notes = context.nodes.slice(from);
    assert.ok(notes.filter(n=>n.buffer).length > 96,kind);
    for(const voice of notes){
      assert.ok(voice.begin < voice.end && voice.end-voice.begin <= 8);
      assert.equal(voice.bus.bus.bus,bus);
      const envelope=voice.bus.gain.events;
      assert.deepEqual(envelope[0],[0,voice.begin]);
      assert.deepEqual(envelope.at(-1),[0,voice.end]);
      for(let i=1;i<envelope.length;i++) {
        assert.ok(envelope[i][1]>envelope[i-1][1]);
        assert.ok(envelope[i][0]>=0 && envelope[i][0]<.18);
      }
      if(voice.buffer) assert.ok(voice.playbackRate.value>=.5 && voice.playbackRate.value<2);
      voice.onended();
      assert.equal(voice.bus,null);
    }
  }
  assert.ok(context.buffers.length<=34);
});
