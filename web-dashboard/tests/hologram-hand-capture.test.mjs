import test from 'node:test';
import assert from 'node:assert/strict';
import {manipulation} from '../hologram/direct.js';

function sample(kind, direction, step, ages, recorded = true, captureSpacing = 50) {
  const cues = [];
  const user = manipulation({hit(){}, changed(){}, cue(name){cues.push(name)}});
  let last = 0;
  for (let i = 0; i < ages.length; i++) {
    const time = 200 + i * captureSpacing + ages[i];
    const data = {x: 0.5 + direction * step * i, y: 0.47, time};
    if (recorded) data.capturedAt = 9018250 + i * captureSpacing;
    user.accept(kind, data);
    user.sample(time, time - last, false);
    last = time;
  }
  if (kind === 'pinch') user.accept('release', {time:last + 5});
  const state = user.sample(last + 30, 30, false);
  return {spin: state.spinning, sign: Math.sign(state.angle), pointer: !!state.pointer, cues: cues.filter(n => n === 'spin').length,
    expired: !user.sample(last + 2200, 30, false).active};
}

for (const dir of [-1, 1]) {
  for (const [kind, slow, fast] of [['point', .049, .066], ['pinch', .036, .052]]) {
    test(kind + ' speed is independent of recognition delay in direction ' + dir, () => {
      for (const [step, count, spin] of [[slow, 5, false], [fast, 5, true]]) {
        const constant = sample(kind, dir, step, Array(count).fill(48));
        assert.equal(constant.spin, spin);
        assert.equal(constant.cues, +spin);
        if (spin) assert.equal(constant.sign, dir);
        if (kind === 'point') assert.equal(constant.pointer, !spin);
        const ages = spin ? [22, 36, 52, 68, 82] : [82, 68, 52, 36, 22];
        assert.deepEqual(sample(kind, dir, step, ages), constant);
        assert.deepEqual(sample(kind, dir, step, Array(count).fill(48), false), constant);
      }
    });
  }
}
test('a new camera clock cannot turn separate finger motions into a flick', () => {
  const user = manipulation({changed(){}, hit(){}});
  for (const [i, capturedAt] of [1050,1100,1030,1110].entries()) {
    user.accept('point',{x:.3+i*.071, y:.47, time:50*i, capturedAt});
  }
  assert.equal(user.sample(160,10,false).spinning,false);
  user.accept('point',{x:.585, y:.47, time:210, capturedAt:1150});
  assert.equal(user.sample(211,1,false).spinning,true);
});


function grip(aim, duration, first, pressed, up, measured = true) {
  const taps = [];
  const user = manipulation({ hit(x, y) { taps.push([x,y]); }, changed(){} });
  const send = (kind, t, delay) => {
    const data = { x:.5, y:.47, time:400+t+delay };
    if (measured) data.capturedAt = 554000+t;
    user.accept(kind, data);
    return user.sample(data.time, 12, false);
  };
  send('point', 0, first);
  send('point', aim / 2, (first+pressed)/2);
  send('pinch', aim, pressed);
  send('pinch', aim + duration / 2, (pressed + up)/2);
  const state = send('release', aim+duration, up);
  return {taps, progress:state.flash?.progress};
}

test('a deliberate aim must last 150 ms on the camera even with delayed recognition', () => {
  assert.equal(grip(149, 122, 20, 95, 60).taps.length, 0);
  assert.deepEqual(grip(150, 122, 95, 20, 60), {taps:[[.5,.46]], progress:0});
  for (const aim of [149,150,210]) {
    assert.deepEqual(grip(aim, 166, 50, 50, 50, false), grip(aim, 166, 50, 50, 50));
  }
});

test('a held grip cannot become a tap when its last recognition is faster', () => {
  assert.deepEqual(grip(217,394,40,22,92), {taps:[[.5,.46]], progress:0});
  assert.equal(grip(217,395,40,92,22).taps.length, 0);
  for (const hold of [90,394,395,414]) {
    assert.deepEqual(grip(215,hold,40,40,40,false), grip(215,hold,40,40,40));
  }
});

test('a flick stops at 245 ms of stillness on the camera clock', () => {
  function motion(gap, priorAge, upAge) {
    const user = manipulation({ changed(){}, hit(){} });
    for (let i=0; i<=3; i++) {
      user.accept('pinch',{x:.31+i*.064, y:.48, time:400+50*i+priorAge, capturedAt:9000300+50*i});
    }
    const time = 550+gap+upAge;
    user.accept('release',{time,capturedAt:9000450+gap});
    return user.sample(time+10,10,false).spinning;
  }
  for (const ages of [[35,35],[22,88],[88,22]]) {
    assert.equal(motion(244, ...ages), true);
    assert.equal(motion(245, ...ages), false);
  }
});
