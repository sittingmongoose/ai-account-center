import test from 'node:test';
import assert from 'node:assert/strict';
import { displayRate, frameMeter } from '../hologram/cadence.js';
import { focusTransition, poseModel } from '../hologram/choreography.js';
import { Group } from 'three';

test('the full exhibit comes to rest before the cut at each display cadence', () => {
  for (const kind of ['ring','columns','deck','stack','heat','beams','ribbon','skyline']) {
    const model={kind,root:new Group(),phase:{sweep:{}},frame() {}};
    for (const direction of [-1,1]) {
      const pose=t=>{
        poseModel(model,t,direction,true);
        return model.stance;
      };
      const stop=pose(0);
      assert.ok(stop.width>=.69 && stop.width<.8);
      for(const hz of [30,60,90,120]) {
        const interval=1/(hz*1.8*.22);
        const last=pose(interval);
        const prior=pose(2*interval);
        assert.ok(Math.abs(last.width-stop.width)<.0018*(120/hz)**2,kind+' '+hz+' Hz');
        assert.ok(last.width-stop.width<prior.width-last.width);
        assert.ok(Math.abs(last.turn-stop.turn)<Math.abs(prior.turn-last.turn));
      }
      for(let i=1;i<=96;i++) {
        const {turn,width}=pose(i/96);
        assert.ok(width>=stop.width && width<=1);
        if(kind!=='ring') assert.ok(width*(22*Math.cos(turn)+40*Math.abs(Math.sin(turn)))<=22.000001);
      }
    }
  }
});

test('the display request is scoped to active motion and recovers with a new ticket', () => {
  const events = new AbortController();
  const target = new EventTarget();
  const messages = [];
  const link = displayRate({ postMessage: data => messages.push(data) }, target, events.signal);
  const send = (generation, hz) =>
    target.dispatchEvent(Object.assign(new Event('aac-native-display'), { detail: { generation, hz } }));
  link.preferFast(true);
  target.aacNativeHinge = { maximumFramesPerSecond: 60 };
  link.preferFast(true);
  assert.equal(messages.length, 0);
  target.aacNativeHinge.maximumFramesPerSecond = 120;
  for (let i = 0; i < 30; i++) link.preferFast(true);
  assert.equal(messages.length, 1);
  const a = target.aacHologramDisplay;
  assert.ok(Number.isSafeInteger(a) && a > 0);
  assert.deepEqual(messages[0], { action: 'display', active: true, generation: a });
  send(a, 340);
  assert.equal(link.nativeHz, undefined);
  send(a, 119.8);
  assert.equal(link.nativeHz, 119.8);
  link.preferFast(false);
  assert.equal(target.aacHologramDisplay, undefined);
  assert.equal(link.nativeHz, undefined);
  assert.deepEqual(messages[1], { action: 'display', active: false, generation: a });
  link.preferFast(true);
  assert.ok(target.aacHologramDisplay > a);
  send(a, 120);
  assert.equal(link.nativeHz, undefined);
  send(target.aacHologramDisplay, 80);
  assert.equal(link.nativeHz, 80);
  events.abort();
  link.preferFast(true);
  assert.equal(target.aacHologramDisplay, undefined);
  assert.equal(messages.length, 4);
  assert.equal(messages[3].active, false);
});

test('web frame reports measure actual submissions, include stalls and reset on suspension', () => {
  const meter = frameMeter();
  for (let i = 0; i < 60; i++) meter.add(1000 / 120, 2);
  assert.equal(meter.read(), undefined);
  for (let i = 0; i < 5; i++) meter.add(40, 5);
  const { fps, p95, cpu } = meter.read();
  assert.equal(Math.round(fps), 93);
  assert.equal(p95, 40);
  assert.equal(cpu, (60 * 2 + 25) / 65);
  assert.equal(meter.read(true), undefined);
  for (let i = 0; i < 60; i++) meter.add(1000 / 60, 1);
  assert.equal(Math.round(meter.read().fps), 60);
  meter.add(1320, 1);
  assert.equal(meter.read().p95, 1320);
  meter.add(1000, 2);
  meter.reset();
  assert.equal(meter.read(), undefined);
});

test('the reading cursor can retarget midflight and ends exactly on the reading', () => {
  function panel(position) {
    const root = new Group();
    const rack = new Group();
    rack.userData.motionId = 'cursor';
    rack.position.set(position, 0, position ? 1 : 16);
    rack.scale.setScalar(position ? 0.83 : 1);
    rack.rotation.y = position / 93;
    root.add(rack);
    return { root, kind: 'heat', rack };
  }
  const first = panel(11), second = panel(0), third = panel(-11);
  const transition = focusTransition(first, second);
  assert.equal(transition(0), true);
  assert.ok(second.rack.position.equals(first.rack.position));
  assert.equal(transition(172.5), true);
  assert.equal(second.rack.position.x, 5.5);
  assert.ok(second.rack.position.y > 0);
  const redirect = focusTransition(second, third);
  redirect(0);
  assert.ok(third.rack.position.equals(second.rack.position));
  assert.equal(redirect(500), false);
  assert.ok(third.rack.position.equals(panel(-11).rack.position));
  assert.ok(third.rack.quaternion.equals(panel(-11).rack.quaternion));
  assert.ok(third.rack.scale.equals(panel(-11).rack.scale));
});
