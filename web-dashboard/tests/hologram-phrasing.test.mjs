import test from 'node:test';
import assert from 'node:assert/strict';
import { score, scoreChange } from '../hologram/score.js';
import { reels } from '../hologram/recordings.js';
import { studio, allPlaces, fixtureBank } from './sound-fixture.mjs';

for(const kind of allPlaces) {
  const reel=reels.music[kind];
  test(kind+' follows its own changing tempo, including the last beat and the repeat',()=>{
    const [first,frames,loop]=reel.clips[kind];
    assert.equal(reel.channels,2);
    assert.ok(loop && first>=529 && reel.frames-frames-first>=529);
    assert.ok(frames>44100*110 && frames<44100*170);
    assert.ok(reel.tempi.length>=32 && new Set(reel.tempi).size>=6);
    const song={...reel,start:7.64,offset:.13,duration:frames/44100};
    let clock=song.start-song.offset;
    let beats=0;
    for(const rate of reel.tempi){
      assert.ok(rate>65 && rate<125);
      const step=60/rate;
      for(let i=1;i<=reel.meter;i++){
        clock+=step;
        const next=scoreChange(song,clock-.167);
        assert.ok(Math.abs(next-clock)<1e-7,'land on an imminent downbeat');
        const later=scoreChange(song,clock+.01);
        assert.ok(later>=clock+.022 && later<clock+.27);
        const justOutside = clock - .256;
        const edge = scoreChange(song, justOutside);
        assert.ok(edge >= justOutside + .012 && edge <= justOutside + .25);
        beats++;
      }
    }
    assert.ok(beats>=144);
    assert.ok(Math.abs(clock-song.start+song.offset-song.duration)<.5/44100);
    const firstTurn=scoreChange(song,song.start+.753);
    for(let turns=1;turns<8;turns++){
      const elapsed=turns*song.duration;
      assert.ok(Math.abs(scoreChange(song,song.start+.753+elapsed)-firstTurn-elapsed)<1e-7);
    }
  });
}

test('the score changes orchestration, pace and time signature across all eight places',()=>{
  const tracks=allPlaces.map(k=>reels.music[k]);
  assert.deepEqual(new Set(tracks.map(t=>t.meter)),new Set([2,3,4,6]));
  for(const values of [tracks.map(t=>t.title), tracks.map(t=>t.tempi.join(',')), tracks.map(t=>t.url.split('/')[2])]){
    assert.ok(values.every(Boolean));
    assert.equal(new Set(values).size,8);
  }
  assert.equal(tracks[0].title,'Last Train in the Rain');
  assert.equal(reels.music.ribbon.meter,3);
  assert.equal(reels.music.beams.meter,2);
});

test('resuming after a long listen seeks to the exact note and wraps within the decoded recording',()=>{
  const {context,buffers}=studio();
  const now=43;
  const bank=fixtureBank(reels.music.beams,48000);
  const clip=bank.clips.get('beams');
  let offset=0;
  for (let j=0;j<5;j++) {
    const song=score(context,context.destination,bank,'beams',now,offset);
    const src=buffers.at(-1);
    assert.equal(src.loop,true);
    assert.equal(src.loopStart,clip.start);
    assert.equal(src.loopEnd,clip.start+clip.duration);
    assert.equal(src.offset,clip.start+offset%clip.duration);
    assert.equal(src.when,now);
    assert.equal(song.position(now-.1),offset);
    assert.ok(Math.abs(song.position(now+100*clip.duration)-offset)<1e-9);
    offset=song.position(now+clip.duration*.73);
    song.stop();
    assert.equal(src.off,true);
  }
  assert.equal(scoreChange(null,0),.012);
});
