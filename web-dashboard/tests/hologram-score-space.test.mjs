import assert from 'node:assert/strict';
import test from 'node:test';
import {scoreSpace} from '../hologram/score-space.js';

function studio(sampleRate) {
  const spaces=[];
  function node(values={}) {
    return {
      ...values,outputs:new Set(),
      connect(next){this.outputs.add(next);},
      disconnect(){this.outputs.clear();},
    };
  }
  const context={
    sampleRate,currentTime:0,state:'running',destination:node(),
    createBiquadFilter:()=>node({gain:{},frequency:{},Q:{}}),
    createGain:()=>node({gain:{}}),
    createConvolver(){
      const space=node({normalize:true});
      spaces.push(space);
      return space;
    },
    createBuffer(channels,length,rate){
      assert.equal(channels,2);
      assert.equal(rate,sampleRate);
      const data=[new Float32Array(length),new Float32Array(length)];
      return {getChannelData:i=>data[i],duration:length/rate};
    },
  };
  return {context,spaces,open:(kind)=>scoreSpace(context,node(),kind)};
}

test('the eight stereo impulse responses preserve the room sizes, first arrivals and energy at speaker rates',()=>{
  for(const rate of [44100,48000,96000]){
    const {open,spaces}=studio(rate);
    for(const [kind,delay,tail] of [
      ['skyline',19,440],['heat',51,640],['deck',11,290],['columns',42,370],
      ['stack',78,730],['beams',27,490],['ribbon',64,810],['ring',31,610],
    ]){
      const room=open(kind);
      const space=spaces.at(-1);
      assert.equal(space.normalize,false);
      const ir=space.buffer;
      assert.ok(Math.abs(ir.duration-(delay+tail)/1000)<=1.001/rate,kind);
      for(const ear of [0,1]){
        const sample=ir.getChannelData(ear);
        assert.equal(sample.findIndex(x=>x!==0),Math.round(rate*.001*delay*(ear?1.117:1)),kind);
        const energy=sample.reduce((sum,x)=>sum+x*x,0);
        assert.ok(energy>.73 && energy<1.03,kind+' '+energy);
      }
      room.stop();
    }
    assert.equal(spaces.length,8);
  }
});

test('each place holds only one muted tail and waits for audio time before lending its reverb again',()=>{
  const {open,context,spaces}=studio(48000);
  const first=open('ribbon'), second=open('ribbon');
  const [a,b]=spaces;
  assert.equal(a.buffer,b.buffer);
  assert.notEqual(a,b);
  first.stop();
  first.stop();
  const [sink]=a.outputs;
  assert.equal(sink.gain.value,0);
  assert.ok(sink.outputs.has(context.destination));
  context.currentTime+=a.buffer.duration*.9;
  second.stop();
  assert.equal(b.outputs.size,0);
  const overlap=open('ribbon');
  assert.equal(spaces.length,3);
  assert.ok(a.outputs.has(sink));
  context.currentTime+=.3;
  const elsewhere=open('deck');
  const again=open('ribbon');
  assert.equal(spaces.length,4);
  assert.equal(a.outputs.size,1);
  assert.equal(a.outputs.has(sink),false);
  assert.equal(first.input.outputs.size,0);
  assert.equal(second.input.outputs.size,0);
  overlap.stop();
  again.stop();
  assert.equal(a.outputs.size,0);
  assert.ok(spaces[2].outputs.has(sink));
  context.state='closed';
  elsewhere.stop();
  assert.equal(spaces[3].outputs.size,0);
});
