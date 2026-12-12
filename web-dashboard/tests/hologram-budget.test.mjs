import test from 'node:test';
import assert from 'node:assert/strict';
import { frameBudget } from '../hologram/budget.js';

function run(budget, frames, timings) {
  for (let i = 0; i < frames; i++) {
    const sample = typeof timings === 'function' ? timings(i) : timings;
    budget.sample({ moving: true, cpu: 2, ...sample });
  }
}

const fast = { interval: 1000 / 120 };
const capped = { interval: 1000 / 60, maximumHz: 120, nativeHz: 119.8 };
const late = { interval: 1000 / 30 };

test('the panel and native clock alone cannot establish fast web submissions', () => {
  const budget = frameBudget();
  run(budget, 720, i => ({
    ...capped,
    interval: i % 70 === 0 ? 8 : capped.interval + (i % 5 - 2) * 0.8,
    gpu: 12,
  }));
  assert.equal(budget.target, 60);
  assert.equal(budget.scale, 1);
  run(budget, 120, fast);
  assert.equal(budget.target, 120);
  run(budget, 240, { ...capped, gpu: 3 });
  assert.equal(budget.target, 60);
  assert.equal(budget.scale, 1);
});

test('actual cadence survives jitter, sparse misses and fluctuating native hints', () => {
  for (const hz of [60, 80, 90, 120]) {
    const budget = frameBudget();
    run(budget, 360, i => ({
      interval: i % 18 === 0 ? 45 : 1000 / hz + (i % 3 - 1) * 0.3,
      nativeHz: i % 7 ? 120 : 60,
    }));
    assert.equal(budget.target, hz);
    assert.equal(budget.scale, 1);
  }
  const budget = frameBudget();
  run(budget, 60, { ...fast, maximumHz: 60 });
  assert.equal(budget.target, 60);
});

test('a short burst of late frames or disconnected poses cannot build sustained pressure', () => {
  const budget = frameBudget();
  run(budget, 120, fast);
  run(budget, 12, late);
  run(budget, 120, fast);
  assert.equal(budget.scale, 1);
  for (let i = 0; i < 30; i++) {
    run(budget, 1, { interval: 0 });
    run(budget, 12, late);
    run(budget, 1, { interval: 800 });
    run(budget, 12, late);
    run(budget, 20, { ...late, moving: false });
    assert.equal(budget.scale, 1);
  }
  run(budget, 120, capped);
  assert.equal(budget.target, 60);
});

test('repeated misses on a 60 Hz browser reduce in bounded steps and recover more slowly', () => {
  const budget = frameBudget();
  let previous = 1;
  run(budget, 480, i => {
    assert.ok(budget.scale <= previous && budget.scale >= 0.72);
    if (budget.scale !== previous) assert.equal(budget.scale, Math.round(previous * 100 - 4) / 100);
    previous = budget.scale;
    return i % 4 === 0 ? late : capped;
  });
  assert.equal(budget.scale, 0.72);
  run(budget, 60, capped);
  assert.equal(budget.scale, 0.72);
  run(budget, 720, capped);
  assert.equal(budget.scale, 1);
});

test('CPU stalls and measured GPU headroom each veto pointless resolution cuts', () => {
  for (const load of [{ cpu: 9 }, { gpu: 3 }]) {
    const budget = frameBudget();
    run(budget, 48, fast);
    run(budget, 360, i => ({ ...(i % 2 ? fast : capped), ...load }));
    assert.equal(budget.target, 120);
    assert.equal(budget.scale, 1);
  }
});

test('one or two passes settle at the highest sustainable resolution with sparse GPU timings', () => {
  const budget = frameBudget();
  function draw(passes) {
    return i => {
      const cost = 5.5 * passes * budget.scale ** 2;
      return { ...(cost > fast.interval ? capped : fast), gpu: i % 5 ? undefined : cost };
    };
  }
  run(budget, 120, draw(1));
  assert.equal(budget.target, 120);
  assert.equal(budget.scale, 1);
  run(budget, 240, draw(2));
  assert.equal(budget.scale, 0.84);
  const stable = draw(2);
  run(budget, 1200, i => {
    assert.equal(budget.scale, 0.84);
    assert.equal(budget.target, 120);
    return stable(i);
  });
  run(budget, 480, draw(1));
  assert.equal(budget.scale, 1);
});

test('without GPU queries a proven fast display can escape half rate or relearn a real cap', () => {
  const budget = frameBudget();
  run(budget, 120, fast);
  run(budget, 144, () => 11 * budget.scale ** 2 > fast.interval ? capped : fast);
  assert.equal(budget.target, 120);
  assert.equal(budget.scale, 0.84);
  run(budget, 360, capped);
  assert.equal(budget.target, 60);
  assert.equal(budget.scale, 1);
});

test('a confirmed clock change never causes a resolution probe', () => {
  const budget = frameBudget();
  for (let i = 0; i < 8; i++) {
    run(budget, 72, fast);
    run(budget, 72, () => {
      assert.equal(budget.scale, 1);
      return { ...capped, nativeHz: 60 };
    });
    assert.equal(budget.target, 60);
  }
});

test('brief switches between full and half rate neither ratchet down detail nor change target', () => {
  const budget = frameBudget();
  run(budget, 48, fast);
  run(budget, 960, i => {
    assert.equal(budget.target, 120);
    assert.equal(budget.scale, 1);
    return i % 96 < 48 ? capped : fast;
  });
});

test('failed recovery probes become less frequent without GPU queries', () => {
  const budget = frameBudget();
  const attempts = [];
  let previous = 1;
  run(budget, 48, fast);
  run(budget, 1500, i => {
    if (budget.scale === 1 && i > 0 && budget.scale !== previous) attempts.push(i);
    previous = budget.scale;
    return budget.scale === 1 && i % 3 === 0 ? capped : fast;
  });
  assert.ok(attempts.length >= 3 && attempts.length <= 4);
  assert.ok(attempts[2] - attempts[1] > attempts[1] - attempts[0]);
  run(budget, 1800, fast);
  assert.equal(budget.scale, 1);
});

test('reset drops learned rate, scale and partial windows without affecting other displays', () => {
  const budget = frameBudget();
  const other = frameBudget();
  run(budget, 48, fast);
  run(budget, 72, { ...capped, gpu: 10 });
  assert.equal(budget.target, 120);
  assert.ok(budget.scale < 1);
  assert.equal(other.target, 60);
  assert.equal(other.scale, 1);
  budget.reset();
  run(budget, 24, late);
  assert.equal(budget.target, 60);
  assert.equal(budget.scale, 1);
});

test('a foreground hitch preserves learned cadence and repeated hitches can reduce GPU load', () => {
  const budget = frameBudget();
  run(budget, 48, fast);
  run(budget, 120, { ...capped, gpu: 12 });
  const previous = budget.scale;
  assert.equal(budget.target, 120);
  assert.ok(previous < 1);
  run(budget, 1, { interval: 112 });
  run(budget, 1, { interval: 0 });
  assert.equal(budget.scale, previous);
  assert.equal(budget.target, 120);
  run(budget, 160, { interval: 108, gpu: 99 });
  assert.equal(budget.scale, 0.72);
});
