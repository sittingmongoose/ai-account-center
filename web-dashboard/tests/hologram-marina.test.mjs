import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {gzipSync} from 'node:zlib';
import {marina,marinaVertex,marinaFragment} from '../hologram/worlds/marina.js';

function hotel() {
  const boxes=[], beams=[];
  marina((x,y,z,w,h,d,color,roll=0,yaw=0,pitch=0,kind=0,left=1,right=1)=>{
    boxes.push({x,y,z,w,h,d,color,roll,yaw,pitch,kind,left,right});
  },(a,b,w,d,color)=>beams.push({a,b,w,d,color}));
  return {boxes,beams};
}

const {boxes,beams}=hotel();
const close=(a,b)=>assert.ok(Math.abs(a-b)<1e-6,`${a} does not meet ${b}`);
const parts=kind=>boxes.filter(b=>b.kind===kind);
const spans=(b,x)=>Math.abs(b.x-x)<=b.w/2+1e-6;
const edges=b=>[b.x-b.w/2,b.x+b.w/2];

test('The hotel fits the fixed yard batch and replays deterministically',()=>{
  assert.deepEqual(hotel(),{boxes,beams});
  assert.ok(boxes.length+beams.length<=365);
  for(const b of boxes) {
    assert.ok(Object.values(b).every(Number.isFinite));
    assert.ok(b.w>0 && b.h>0 && b.d>0);
    assert.ok(b.x>=26 && b.x<=50 && b.z<-85 && b.z>-117);
  }
  for(const {a,b,w,d} of beams) {
    assert.ok([...a,...b,w,d].every(Number.isFinite));
    assert.ok(w>0 && d>0 && Math.hypot(...a.map((v,i)=>v-b[i]))>0);
  }
  const source=readFileSync(new URL('../hologram/worlds/marina.js',import.meta.url));
  assert.ok(gzipSync(source).length<=2200);
  assert.doesNotMatch(marinaVertex+marinaFragment,/\buniform\b/);
  assert.ok((marinaFragment.match(/texture2D\(/g)??[]).length<=8);
});

test('Three towers share a podium and roof with clear air between the bowed facades',()=>{
  const cores=parts(16);
  assert.deepEqual(cores.map(b=>b.x),[30,38,46]);
  const crosses=b=>cores.every(c=>edges(c).every(x=>spans(b,x)) && Math.abs(b.z-c.z)<(b.d+c.d)/2);
  for(const c of cores) {
    assert.ok(c.y-c.h/2<3 && c.y+c.h/2>22);
    for(const y of [c.y-c.h/2,c.y+c.h/2]) {
      assert.ok(boxes.some(b=>crosses(b) && Math.abs(b.y-y)<=b.h/2));
    }
    const panes=parts(18).filter(b=>spans(c,b.x));
    assert.ok(panes.length>=5);
    close(edges(panes[0])[0],edges(c)[0]);
    close(edges(panes.at(-1))[1],edges(c)[1]);
    for(const [i,b] of panes.entries()) {
      if(i) {
        close(edges(panes[i-1])[1],edges(b)[0]);
        close(panes[i-1].right,b.left);
      }
      const rib=beams.find(({a})=>Math.abs(a[0]-edges(b)[0])<1e-6 && a[1]<3);
      close(rib.a[2],b.z-b.d/2+b.d*b.left);
      close(rib.b[2],b.z-b.d/2+b.d*b.left*.25);
    }
    assert.ok(Math.max(...panes.map(p=>p.left))>panes[0].left*1.5);
  }
  for(const gap of [34,42]) {
    assert.ok(!boxes.some(b=>b.y>4 && b.y<22 && spans(b,gap)));
  }
});

function contour(slices) {
  assert.ok(slices.length>=8);
  close(slices[0].left,0);
  close(slices.at(-1).right,0);
  for(const [i,b] of slices.entries()) {
    if(!i) continue;
    close(edges(slices[i-1])[1],edges(b)[0]);
    close(slices[i-1].right,b.left);
  }
  return x=>{
    const b=slices.find(b=>spans(b,x));
    const radius=b.d/2*(b.left+(b.right-b.left)*(x-edges(b)[0])/b.w);
    return [b.z-radius,b.z+radius];
  };
}

test('The water stays inside the coping and the curved roof at every seam',()=>{
  const water=parts(20);
  const stone=parts(19);
  const deck=stone.filter(b=>b.y===24.31);
  const rim=stone.filter(b=>b.y===24.4);
  const poolAt=contour(water), rimAt=contour(rim), deckAt=contour(deck);
  for(const x of [...water,...rim,...deck].flatMap(edges)) {
    if(!water.some(b=>spans(b,x))) continue;
    const [a,b]=poolAt(x), [c,d]=rimAt(x), [e,f]=deckAt(x);
    assert.ok(e<c && c<a && b<d && d<f);
  }
  const chairs=boxes.filter(b=>b.pitch!==0);
  assert.ok(chairs.length>=4);
  for(const chair of chairs) {
    assert.ok(chair.z+chair.d/2<poolAt(chair.x)[0]);
    assert.ok(parts(23).every(b=>b.y<24 || Math.abs(chair.x-b.x)>(chair.w+b.w)/2));
  }
  const palms=beams.filter(({a,b})=>a[1]>24 && b[1]-a[1]>1);
  assert.ok(palms.length>=5 && new Set(palms.map(p=>p.b[1])).size>=5);
  for(const palm of palms) assert.ok(beams.filter(({a})=>a.every((v,i)=>Math.abs(v-palm.b[i])<1e-6)).length>=6);
});
