import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {gzipSync} from 'node:zlib';
import {marina} from '../hologram/worlds/marina.js';
import {terraces} from '../hologram/worlds/port-gardens.js';

function boxes(build) {
  const parts=[];
  build((x,y,z,w,h,d,color,roll,yaw,pitch,kind,left,right)=>{
    parts.push({x,y,z,w,h,d,kind,left,right,pitch});
  },()=>{});
  return parts;
}

const hotel=boxes(marina);
const overlap=(a,b)=>Math.abs(a.x-b.x)<(a.w+b.w)/2 &&
  Math.abs(a.y-b.y)<(a.h+b.h)/2 && Math.abs(a.z-b.z)<(a.d+b.d)/2;

test('Each hanging garden joins its terrace, with a stepped stone return at both ends',()=>{
  const shelves=boxes(terraces).filter(b=>b.kind===27);
  const beds=boxes(terraces).filter(b=>b.kind===23);
  assert.equal(shelves.length,9);
  for(const shelf of shelves) {
    const bed=beds.find(b=>b.x===shelf.x && b.y>shelf.y && b.y<shelf.y+.5);
    assert.ok(bed);
    const planted=hotel.filter(b=>overlap(bed,b));
    assert.equal(planted.filter(b=>b.kind===24).length,2);
    assert.ok(planted.some(b=>b.kind===43 && b.y<shelf.y));
    const returns=hotel.filter(b=>b.kind===42 && Math.abs(b.y+b.h/2-shelf.y)<1e-5 && Math.abs(b.x-shelf.x)<3);
    assert.equal(returns.length,2);
    for(const stone of returns) {
      const above=hotel.find(b=>b.kind===42 && b.x===stone.x && Math.abs(b.y-b.h/2-shelf.y)<1e-5);
      assert.ok(above && above.d<stone.d);
    }
  }
});

test('Palm beds fit on the curved terrace and each parasol has a post between two loungers',()=>{
  const deck=hotel.filter(b=>b.kind===19 && b.y===24.31);
  const beds=hotel.filter(b=>b.kind===23 && b.y>24 && b.y-b.h/2<=24.36);
  assert.equal(beds.length,6);
  for(const bed of beds) for(const x of [bed.x-bed.w/2,bed.x+bed.w/2]) {
    const s=deck.find(b=>Math.abs(x-b.x)<=b.w/2);
    const r=s.left+(s.right-s.left)*(.5+(x-s.x)/s.w);
    assert.ok(Math.abs(bed.z-s.z)+bed.d/2<s.d*r/2);
  }
  const umbrellas=hotel.filter(b=>b.kind===41);
  assert.equal(umbrellas.length,4);
  for(const shade of umbrellas) {
    const post=hotel.find(b=>b.x===shade.x && b.z===shade.z && b.y-b.h/2<=24.36 && overlap(b,shade));
    assert.ok(post);
    const seats=hotel.filter(b=>b.kind===44 && !b.pitch && Math.abs(b.x-post.x)<shade.w/2);
    assert.equal(seats.length,2);
    assert.ok(seats[0].x<post.x && seats[1].x>post.x && seats.every(b=>!overlap(post,b)));
  }
  const helper=readFileSync(new URL('../hologram/worlds/marina-light.js',import.meta.url));
  assert.ok(gzipSync(helper).length<=2350);
});
