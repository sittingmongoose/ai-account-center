import assert from 'node:assert/strict';
import test from 'node:test';
import { score } from '../hologram/score.js';
import { reels } from '../hologram/recordings.js';
import { fixtureBank, allPlaces, studio } from './sound-fixture.mjs';
import { decode } from './sound-recordings.mjs';

test('each finished recording carries a distinct stereo room through its loop and sums to mono without cancellation',()=>{
  const opens=new Set();
  for (const kind of allPlaces) {
    const song=decode(reels.music[kind]).clips.get(kind);
    const left=song.getChannelData(0),right=song.getChannelData(1);
    assert.ok(song.loop);
    assert.equal(song.numberOfChannels,2);
    assert.equal(left.length,right.length);
    let a=0,b=0,c=0,d=0,peak=0;
    for(let i=0;i<left.length;i++){
      const l=left[i],r=right[i];
      a+=l*l;
      b+=r*r;
      c+=(l+r)**2;
      d+=(l-r)**2;
      peak=Math.max(peak,Math.abs(l),Math.abs(r));
    }
    const mono=Math.sqrt(c/(4*left.length));
    const side=Math.sqrt(d/(4*left.length));
    assert.ok(a/b>.6 && a/b<1.66,kind);
    assert.ok(mono>.035 && mono<.22 && side>.006 && c/(c+d)>.6 && c/(c+d)<.96,kind+' '+[mono,side]);
    assert.ok(peak<.97 && peak>.14,kind+' '+peak);
    for(const ear of [left,right]) {
      assert.equal(ear[0],ear.at(-1));
      const seam=ear.slice(-4410);
      let sum=0;
      for (const x of seam) sum+=x*x;
      assert.ok(sum>1e-4,kind);
    }
    opens.add(left.subarray(2205,2217).join());
  }
  assert.equal(opens.size,8);
});

test('at speaker and headphone rates a stopped score leaves no tail in a restarted or overlapping player',()=>{
  for (const rate of [44100,48000,96000]) {
    for (const kind of allPlaces) {
      const {context,buffers}=studio();
      const recording=fixtureBank(reels.music[kind],rate);
      const open=at=>score(context,context.destination,recording,kind,at,.55);
      const first=open(0);
      const overlap=open(.13);
      const [one,two]=buffers;
      assert.notEqual(one,two);
      assert.equal(one.buffer,two.buffer);
      first.stop();
      assert.equal(one.off,true);
      assert.equal(one.until,context.currentTime);
      assert.equal(two.off,undefined);
      const replay=open(.89);
      overlap.stop();
      const final=buffers[2];
      assert.equal(two.off,true);
      assert.equal(final.off,undefined);
      assert.equal(final.buffer,two.buffer);
      assert.equal(final.offset,two.offset);
      assert.equal(final.loopEnd,two.loopEnd);
      assert.equal(final.loopStart,two.loopStart);
      assert.equal(final.when,.89);
      assert.equal(final.buffer.sampleRate,rate);
      assert.equal(final.buffer.numberOfChannels,2);
      replay.stop();
      assert.ok(buffers.every(b=>b.off && b.until===context.currentTime));
    }
  }
});
