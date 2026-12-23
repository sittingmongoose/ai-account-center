import assert from 'node:assert/strict';
import test from 'node:test';
import { raster } from '../hologram/raster.js';

test('Duo has panel-sized output and a separate budget for lighting the two halves together',()=>{
  const plan = raster(626,890,3,3,1,true);
  assert.deepEqual([plan.outputWidth,plan.outputHeight],[1878,2670]);
  assert.deepEqual([plan.bufferWidth,plan.bufferHeight],[1546,2199]);
  for (let q=72;q<=100;q+=4) {
    const next=raster(626,890,3,3,q/100,true);
    assert.equal(next.outputWidth,plan.outputWidth);
    assert.equal(next.outputHeight,plan.outputHeight);
    assert.ok(Math.abs(next.bufferWidth-plan.bufferWidth*q/100)<1);
    assert.ok(Math.abs(next.bufferHeight-plan.bufferHeight*q/100)<1);
  }
});

test('native points win over the browser ratio and a compact toolbar occupies just its own rows',()=>{
  assert.deepEqual(raster(626,846,2,3,1,true),raster(626,846,3,undefined,1,true));
  assert.equal(raster(626,846,2,3,1,true).outputHeight,2538);
  const wide=raster(890,626,2,3,.88,true);
  assert.equal(wide.outputWidth,2670);
  assert.equal(wide.outputHeight,1878);
  const mobile=raster(669,951,3,1878/669,.8,true);
  assert.equal(mobile.outputWidth,1878);
  assert.ok(Math.abs(mobile.outputHeight-2670)<=1);
});

test('the fallback renders directly, and malformed scale hints cannot expand the pixel budget',()=>{
  for (const scale of [undefined,NaN,Infinity,50,-3,0,.2]) {
    const direct=raster(626,890,3,scale,.92,false);
    assert.equal(direct.bufferWidth,direct.outputWidth);
    assert.equal(direct.bufferHeight,direct.outputHeight);
    const high=raster(4000,3500,3,scale,.72,true);
    assert.ok(high.outputHeight*high.outputWidth<5020000);
    assert.ok(high.bufferHeight*high.bufferWidth<1770000);
    assert.ok(Object.values(high).every(Number.isSafeInteger));
  }
});
