import test from 'node:test';
import assert from 'node:assert/strict';
import { reels } from '../hologram/recordings.js';
import { decode } from './sound-recordings.mjs';

function statistics(clip) {
  const left=clip.getChannelData(0);
  const right=clip.getChannelData(1);
  const length=clip.length;
  let peak=0, energy=0, side=0, mid=0, sum=0;
  const levels=[];
  const octave=[];
  const space=[];
  const samples=Math.round(clip.sampleRate*.2);
  const bins=Array.from({length:16},()=>0);
  let silence=0,longest=0;
  for(let start=0;start<length; start+=samples) {
    let s=0,w=0,treble=0,body=0;
    const end=Math.min(start+samples,length);
    let middle=0, low=0;
    for(let i=start;i<end;i++){
      const a=left[i],b=right[i];
      peak=Math.max(peak,Math.abs(a),Math.abs(b));
      const m=(a+b)/2, d=(a-b)/2;
      sum+=m;
      s+=m*m;
      w+=d*d;
      low+=.022*(m-low);
      middle+=.215*(m-middle);
      body+=low*low;
      treble+=(m-middle)**2;
    }
    mid+=s;side+=w;
    energy+=s+w;
    if(end-start>=samples*.96){
      levels.push(10*Math.log10((s+w)/samples));
      octave.push(10*Math.log10((1e-16+body)/(1e-16+treble)));
      space.push(10*Math.log10(w/s));
      if(treble>0 && body>0) {
        const index=Math.floor((octave.at(-1)+24)/4);
        bins[Math.min(15,Math.max(index,0))]++;
      }
      silence=levels.at(-1)<-40?silence+1:0;
      longest=Math.max(longest,silence);
    }
  }
  const transition = [
    ...[left,right].map(a => Math.abs(a[0]-a.at(-1))),
    ...[left,right].map(a => Math.abs((a[1]-a[0])-(a.at(-1)-a.at(-2)))),
  ];
  const leading=levels[0], final=levels.at(-1);
  const range = values=>{
    const sorted=values.toSorted((a,b)=>a-b);
    return [.05,.5,.95].map(q=>sorted[Math.floor(q*sorted.length)]);
  };
  return { peak,DC:Math.abs(sum/length),rms:10*Math.log10(energy/length),width:10*Math.log10(side/mid),
    levels:range(levels),tone:range(octave),buckets:bins.filter(n=>n>8).length,
    space:range(space),first:leading,last:final,seam:Math.max(...transition),
    longest };
}
function musicStage(kind) {
  const {clips}=decode(reels.music[kind]);
  const clip=clips.get(kind);
  return statistics(clip);
}

const performances=[];
for(const kind of ['skyline','beams','ring','columns','deck','heat','ribbon','stack']) {
  test(kind+' has a clear, dynamic stereo performance with changing instrumentation throughout a full loop',()=>{
    const music=musicStage(kind);
    assert.ok(music.peak>.32 && music.peak<.86, 'Leave space for effects');
    assert.ok(music.rms>-22 && music.rms<-18);
    assert.ok(music.DC<.0002);
    assert.ok(music.longest<=2,'No extended silence');
    assert.ok(music.levels[2]-music.levels[0]>4.5, 'Let quiet phrases breathe');
    assert.ok(music.tone[2]-music.tone[0]>7 && music.buckets>=4,'Vary low and high registers');
    assert.ok(music.width>-12 && music.width<-1,'Width without losing the melody in mono');
    assert.ok(music.space[2]-music.space[0]>4,'Change the balance as parts enter');
    assert.ok(music.seam<.016,'No step or sharp corner in the joined waveform');
    assert.ok(music.first>-33 && music.last>-34,'Audible music on either side of the loop');
    performances.push(music.rms);
  });
}

test('the eight arrangements stay within one decibel without live normalization',()=>{
  assert.ok(Math.max(...performances)-Math.min(...performances)<1);
});
