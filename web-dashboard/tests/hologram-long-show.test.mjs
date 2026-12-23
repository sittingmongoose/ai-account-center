import assert from 'node:assert/strict';
import test from 'node:test';
import { arrival, kinds, open, refresh, settle, step } from './fixtures/hologram-native-run.mjs';

const second = 1000 / step, exact = 2 ** 14, week = 7 * 86400;

function show(run, kind) {
  let clock = 0;
  settle(run, arrival(kind));
  const next = ({ passed = step, ...options } = {}) => {
    clock += passed / 1000;
    const picture = run.draw(1, { time: clock, ...options });
    return { ...picture, clock, times: readers && times(picture) };
  };
  const times = ({ shown }) => [...new Set(shown.flatMap(({ key, values }) =>
    values.filter(([name]) => readers.has(key + ' ' + name)).map(([, value]) => value)))];
  let readers;
  for (let i = 0; i < 20; i++) next();
  const { shown } = next();
  readers = new Set(shown.flatMap(({ key, values }) =>
    values.filter(([, value, more]) => more === undefined && value === Math.fround(clock)).map(([name]) => key + ' ' + name)));
  assert.ok(readers.size > 3, `${kind} has only ${readers.size} shaders that read the clock`);
  return { next, leave(at) { clock = at; } };
}

const pictures = (scene, count, options) => Array.from({ length: count }, () => scene.next(options));
const covered = seen => seen.filter(({ dissolve }) => dissolve !== undefined);
const drawn = ({ shown }) => new Set(shown.map(draw => JSON.stringify(draw)));
const programs = ({ shown }) => [...new Set(shown.map(({ key }) => key))].sort();
const restarts = seen => seen.filter(({ dissolve }) => dissolve === 1).length;

test('After a week on one scene every shader still gets a time that moves on evenly from picture to picture', t => {
  const start = open(t);
  for (const kind of kinds) {
    const scene = show(start(), kind);
    scene.leave(week);
    pictures(scene, 2 * second);
    const seen = pictures(scene, 30).map(({ times }) => times);
    assert.ok(seen.every(times => times.length === 1), kind + ' gives its shaders different times');
    const steps = seen.slice(1).map(([time], i) => 1000 * (time - seen[i][0]));
    const uneven = Math.max(...steps.map(length => Math.abs(length - step)));
    assert.ok(uneven < 1, `${kind} moves on by ${Math.min(...steps)} to ${Math.max(...steps)} ms instead of ${step.toFixed(1)} ms`);
  }
});

test('The time of a scene starts again in one picture for all its readers, and that picture is fully covered', t => {
  const start = open(t);
  for (const kind of kinds) {
    const scene = show(start(), kind);
    scene.leave(exact - .5);
    const seen = pictures(scene, 2 * second);
    const again = seen.findIndex(({ times }) => times[0] < 1);
    assert.ok(again > 0, kind + ' never starts its time again');
    assert.ok(seen[again].clock < exact + 1, `${kind} goes on for ${(seen[again].clock - exact).toFixed(2)} s after its steps have grown longer than a millisecond`);
    for (const [i, { times, sound, clock, dissolve, defocus }] of seen.entries()) {
      const at = `${kind} at ${clock.toFixed(2)} s`;
      const expected = clock - (i < again ? 0 : seen[again].clock);
      assert.deepEqual(times, [Math.fround(expected)], at + ' has readers with another time');
      assert.ok(Math.abs(sound - expected) < 1e-9, at + ' plays the sound of another time');
      if (clock < exact) assert.deepEqual([dissolve, defocus], [undefined, undefined], at + ' is covered too early');
    }
    const leaving = covered(seen).filter(({ dissolve }) => dissolve < 0), coming = covered(seen).filter(({ dissolve }) => dissolve > 0);
    assert.equal(seen[again].dissolve, 1, kind + ' starts again in a picture that shows more than the old one');
    assert.equal(seen[again - 1].dissolve, -1, kind + ' does not keep the last picture of the old time');
    assert.ok(seen[again - 1].defocus > .99, kind + ' starts again before the old picture is out of focus');
    assert.ok(leaving.every(({ defocus = 0 }, i) => !i || defocus > (leaving[i - 1].defocus ?? 0)), kind + ' does not go out of focus steadily');
    assert.ok(coming.every(({ dissolve }, i) => !i || dissolve < coming[i - 1].dissolve), kind + ' does not come back steadily');
    assert.ok(covered(seen).length <= 1.1 * second, `${kind} is covered for ${covered(seen).length} pictures`);
    assert.equal(seen.at(-1).dissolve, undefined, kind + ' stays covered');
    const [prior, last, first] = [2, 1, 0].map(back => drawn(seen[again - back]));
    const still = [...last].filter(draw => prior.has(draw));
    assert.ok(still.length > 4 && still.every(draw => first.has(draw)), kind + ' changes something that stood still');
    assert.deepEqual(programs(seen[again]), programs(seen[again - 1]), kind + ' starts again as another scene');
  }
});

test('From its first picture on, a scene that started its time again equals one that was just entered', t => {
  const start = open(t);
  for (const kind of kinds) {
    const long = start(), fresh = start();
    settle(long, arrival(kind));
    long.draw(1, { time: exact });
    settle(fresh, arrival(kind));
    let clock = exact, began;
    for (let i = 0; i < 3 * second; i++) {
      clock += step / 1000;
      const { dissolve, shown } = long.draw(1, { time: clock });
      if (dissolve === 1) began = clock;
      if (began === undefined) continue;
      assert.deepEqual(shown, fresh.draw(1, { time: clock - began }).shown, `${kind} differs ${(clock - began).toFixed(2)} s after its new start`);
    }
    assert.ok(began, kind + ' never starts its time again');
  }
});

test('A scene shown for less than four and a half hours is never covered', t => {
  const start = open(t);
  for (const kind of kinds) {
    const scene = show(start(), kind);
    for (const at of [60, 3600, 4 * 3600, exact - 2.1]) {
      scene.leave(at);
      for (const { dissolve, defocus, times, clock } of pictures(scene, second)) {
        assert.deepEqual([dissolve, defocus, times], [undefined, undefined, [Math.fround(clock)]], `${kind} at ${clock}`);
      }
    }
  }
});

test('A new start waits until the hand and the head have rested for a second', t => {
  const start = open(t);
  const lean = reach => (run, swing) => ({ head: [reach * swing, 380, 430] });
  const turn = (run, swing) => {
    run.world.control(JSON.stringify({ angle: .1 * swing }));
    return {};
  };
  for (const [what, move, waits] of [['a hand that turns it', turn, true], ['a swift head', lean(60), true], ['a calm head', lean(5), false]]) {
    const run = start(), scene = show(run, 'skyline');
    let last;
    scene.leave(exact - .1);
    const during = Array.from({ length: 4 * second }, (_, i) => scene.next(last = move(run, Math.sin(4 * i / second))));
    assert.equal(restarts(during), waits ? 0 : 1, 'with ' + what);
    if (!waits) continue;
    assert.deepEqual(covered(during), [], 'with ' + what);
    assert.deepEqual(covered(pictures(scene, .9 * second, last)), [], 'too early after ' + what);
    assert.equal(restarts(pictures(scene, 1.2 * second, last)), 1, 'after ' + what);
  }
});

test('With reduced motion, with the animation off or on a still scene no new start is ever seen', t => {
  const start = open(t);
  for (const still of [{ passed: 0, delta: 500 }, { passed: 0, effects: false }, { passed: 0 }]) {
    const run = start(), scene = show(run, 'columns');
    scene.leave(exact + 1);
    scene.next({ effects: still.effects });
    assert.deepEqual(covered(pictures(scene, 3 * second, still)), [], JSON.stringify(still));
    assert.ok(Array.from({ length: 2 * second }).some(() => scene.next().dissolve === -1), 'no new start after ' + JSON.stringify(still));
    pictures(scene, 10);
    const [{ dissolve }, ...rest] = pictures(scene, second, still);
    assert.deepEqual([dissolve, covered(rest)], [undefined, []], 'half way with ' + JSON.stringify(still));
    assert.equal(restarts(pictures(scene, 2 * second)), 1);
  }
});

test('A page change and a replay begin with their own time, also in the middle of a new start', t => {
  const start = open(t);
  for (const [after, phase] of [[.3, undefined], [.9, 'out'], [1.1, 'out'], [1.3, 'back'], [1.5, 'back'], [2, undefined]]) {
    const run = start(), scene = show(run, 'columns');
    scene.leave(exact);
    const { dissolve } = pictures(scene, Math.round(after * second)).at(-1);
    assert.equal(dissolve < 0 ? 'out' : dissolve > 0 ? 'back' : undefined, phase, `after ${after} s`);
    run.swap(arrival('ribbon'));
    const page = [0, .1, .2, .3, .5, 1].map(progress => run.draw(progress, { time: progress * 1.8 }));
    assert.deepEqual([page.at(-1).dissolve, page.at(-1).sound], [undefined, 1.8]);
    scene.leave(exact);
    pictures(scene, Math.round(after * second));
    run.world.restart();
    for (const progress of [0, .1, .5, 1]) {
      const { dissolve, sound } = run.draw(progress, { time: progress * 1.8 });
      assert.deepEqual([dissolve, sound], [undefined, progress * 1.8]);
    }
  }
});

test('New data that arrives after or during a new start keeps the time and the cover of the scene', t => {
  const start = open(t);
  for (const [i, kind] of kinds.entries()) {
    const after = [.5, 1.2, 1.7, 2.5][i % 4];
    const shown = start(), direct = start(), built = start();
    let clock = exact;
    for (const run of [shown, direct]) {
      settle(run, arrival(kind));
      clock = exact;
      for (let picture = 0; picture < after * second; picture++) run.draw(1, { time: clock += step / 1000 });
    }
    built.swap(refresh(kind));
    built.world.restore(shown.world.capture());
    direct.swap(refresh(kind));
    for (let picture = 0; picture < second; picture++) {
      clock += step / 1000;
      const [handed, applied] = [built, direct].map(run => run.draw(1, { time: clock }));
      assert.deepEqual(handed, applied, `${kind} differs ${picture} pictures after new data at ${after} s`);
    }
  }
});
