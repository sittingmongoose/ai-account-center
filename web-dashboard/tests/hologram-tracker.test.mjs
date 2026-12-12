import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as tf from '@tensorflow/tfjs-core';
import { createDetector } from '../hologram/detector.js';
import { createTracker } from '../hologram/tracker.js';

function replace(t, name, value) {
	const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
	Object.defineProperty(globalThis, name, { configurable: true, value });
	t.after(() => {
		if (descriptor) Object.defineProperty(globalThis, name, descriptor);
		else delete globalThis[name];
	});
}

function localModels(t) {
	const urls = [];
	t.after(() => urls.forEach(url => URL.revokeObjectURL(url)));
	function blob(bytes) {
		const url = URL.createObjectURL(new Blob([bytes]));
		urls.push(url);
		return url;
	}
	const digests = {
		detector: ['c131145fade749f714d39811f282e973760a69cb9e1a9c22f91e132bd8dcd396', 'e9b69ee1c1f8cd33c58120bcd75bf8c56bfba20c880f447e9d293ec102059d4b'],
		landmarks: ['074a5d7143977d5e08a049c46a743e5b924aad79e7e69c7079bc2e083def62e6', '3826da640b0a3021161605369ee6af293f75d518040355b960ec71a3390c1c0b'],
	};
	return async name => {
		const root = new URL('../hologram/models/' + name + '/', import.meta.url);
		const bytes = readFileSync(new URL('model.json', root));
		const model = JSON.parse(bytes);
		assert.equal(model.format, 'graph-model');
		assert.deepEqual(model.weightsManifest.map(group => group.paths), [['group1-shard1of1.bin']]);
		const weights = readFileSync(new URL('group1-shard1of1.bin', root));
		assert.deepEqual([bytes, weights].map(data => createHash('sha256').update(data).digest('hex')), digests[name]);
		model.weightsManifest[0].paths = [blob(weights)];
		return blob(JSON.stringify(model));
	};
}

test('TFJS loads both pinned graphs from offline blobs, handles context loss and releases every tensor', async t => {
	const controller = new AbortController();
	await assert.rejects(createDetector(controller.signal, assert.fail), /WebGL/);
	const buffers = new Set();
	const errors = [];
	let lost = false;
	const gl = { canvas: new EventTarget(), isContextLost: () => lost };
	const gpu = { gl, pollFence: async fence => assert.ok(fence.isFencePassed()) };
	class TestDevice extends tf.KernelBackend {
		getGPGPUContext() { return gpu; }
		write() {
			const buffer = {};
			buffers.add(buffer);
			return buffer;
		}
		disposeData(buffer) { return buffers.delete(buffer); }
		dispose() { assert.equal(buffers.size, 0); }
	}
	tf.registerBackend('webgl', () => new TestDevice());
	t.after(() => tf.removeBackend('webgl'));
	replace(t, 'window', { location: { origin: 'null' }, aacHologramModel: localModels(t) });
	for (let cycle = 0; cycle < 2; cycle++) {
		lost = false;
		const detector = await createDetector(controller.signal, e => errors.push(e));
		assert.equal(tf.getBackend(), 'webgl');
		assert.equal(tf.env().get('WEBGL_CPU_FORWARD'), false);
		assert.equal(buffers.size, 216);
		detector.reset();
		lost = true;
		gl.canvas.dispatchEvent(new Event('webglcontextlost'));
		await assert.rejects(gpu.pollFence({ isFencePassed: () => false }), /graphics context/);
		detector.dispose();
		assert.equal(buffers.size, 0);
		gl.canvas.dispatchEvent(new Event('webglcontextlost'));
		assert.equal(errors.length, cycle + 1);
		assert.match(errors.at(-1).message, /graphics context/);
	}
	lost = false;
	const load = window.aacHologramModel;
	window.aacHologramModel = async name => {
		const url = await load(name);
		if (name === 'detector') URL.revokeObjectURL(url);
		return url;
	};
	await assert.rejects(createDetector(controller.signal, assert.fail));
	assert.equal(buffers.size, 0);
	window.aacHologramModel = async () => 'https://example.invalid/model.json';
	await assert.rejects(createDetector(controller.signal, assert.fail), /local face model/);
});

function face({ x = 0, y = 0, z = 0, yaw = 0, roll = 0 } = {}) {
	const keypoints = [];
	const scale = 380 / (380 + z);
	for (const [index, offset] of [[33, -44], [133, -19], [362, 19], [263, 44]]) {
		keypoints[index] = {
			x: 320 + scale * (offset * Math.cos(yaw) * Math.cos(roll) - x),
			y: 240 + scale * (offset * Math.cos(yaw) * Math.sin(roll) - y),
			z: scale * offset * Math.sin(yaw),
		};
	}
	return [{ keypoints }];
}

function rig(t, distanceMm) {
	const poses = [];
	const errors = [];
	const statuses = [];
	const requests = [];
	let now = 0;
	let pending;
	let result;
	let stopped = 0;
	let disposed = 0;
	const timers = new Map();
	replace(t, 'performance', { now: () => now });
	replace(t, 'setTimeout', (fn, ms) => {
		timers.set(fn, now + ms);
		return fn;
	});
	replace(t, 'clearTimeout', fn => timers.delete(fn));
	function advance(ms) {
		now += ms;
		for (const [fn, due] of timers) {
			if (now < due) continue;
			timers.delete(fn);
			fn();
		}
	}
	const track = Object.assign(new EventTarget(), {
		readyState: 'live', getSettings: () => ({ facingMode: 'user' }), stop: () => stopped++,
	});
	const stream = { getTracks: () => [track], getVideoTracks: () => [track] };
	const detector = {
		estimateFaces: async source => {
			assert.equal(source, video);
			assert.equal(source.width, source.videoWidth);
			assert.equal(source.height, source.videoHeight);
			now += 8;
			return result;
		},
		dispose: () => disposed++,
		reset: () => {},
	};
	function schedule(callback) {
		assert.equal(pending, undefined);
		pending = callback;
		return 1;
	}
	const cancel = () => { pending = undefined; };
	const video = Object.assign(new EventTarget(), {
		readyState: 4, currentTime: 0, videoWidth: 640, videoHeight: 480,
		play: async () => {}, pause: () => {},
		requestVideoFrameCallback: schedule, cancelVideoFrameCallback: cancel,
	});
	const module = { createDetector: async () => detector };
	replace(t, 'window', {
		isSecureContext: true, screen: { orientation: { angle: 0 } },
		requestAnimationFrame: schedule, cancelAnimationFrame: cancel,
		aacLoadDetector: async () => module,
	});
	replace(t, 'navigator', {
		userActivation: { isActive: true },
		mediaDevices: { getUserMedia: async constraints => { requests.push(constraints); return stream; } },
	});
	replace(t, 'document', { createElement: tag => { assert.equal(tag, 'video'); return video; } });
	const tracker = createTracker({
		distanceMm,
		onPose: pose => poses.push(pose), onError: error => errors.push(error), onStatus: message => statuses.push(message),
	});
	t.after(tracker.stop);
	async function frame(faces = face(), tick = 32) {
		assert.ok(pending);
		result = faces;
		advance(tick);
		video.currentTime += tick / 1000;
		const read = pending;
		pending = undefined;
		await read();
		return poses.at(-1);
	}
	async function settle(options) {
		for (let i = 0; i < 20; i++) await frame(face(options));
		return poses.at(-1);
	}
	return {
		track, stream, video, module, detector, tracker, requests, poses, errors, statuses, advance, frame, settle,
		get scheduled() { return !!pending; },
		get stops() { return stopped; },
		get disposals() { return disposed; },
		get timers() { return timers.size; },
	};
}

test('front camera opens only on a gesture in a secure context, once, with no audio', async t => {
	const r = rig(t);
	assert.equal(r.requests.length, 0);
	await Promise.all([r.tracker.start(), r.tracker.start()]);
	assert.equal(r.requests.length, 1);
	assert.deepEqual(r.requests[0].video.facingMode, { exact: 'user' });
	assert.equal(r.requests[0].audio, false);
	assert.ok(r.video.muted && r.video.playsInline);
	assert.equal(r.video.srcObject, r.stream);
	r.tracker.stop();
	r.tracker.stop();
	assert.equal(r.stops, 1);
	assert.equal(r.disposals, 1);
	assert.equal(r.video.srcObject, null);
	assert.equal(r.scheduled, false);
	assert.equal(r.timers, 0);
	assert.deepEqual(r.errors, []);
});

for (const reason of ['insecure', 'no gesture', 'permission denied', 'rear camera']) {
	test('rejects ' + reason + ' and cleans up', async t => {
		const r = rig(t);
		if (reason === 'insecure') window.isSecureContext = false;
		if (reason === 'no gesture') navigator.userActivation.isActive = false;
		if (reason === 'permission denied') navigator.mediaDevices.getUserMedia = async () => { throw new Error('Denied'); };
		if (reason === 'rear camera') r.track.getSettings = () => ({ facingMode: 'environment' });
		await r.tracker.start();
		assert.equal(r.errors.length, 1);
		assert.ok(r.errors[0] instanceof Error);
		assert.equal(r.requests.length, reason === 'rear camera' ? 1 : 0);
		assert.equal(r.stops, reason === 'rear camera' ? 1 : 0);
		assert.equal(r.scheduled, false);
	});
}

test('mirrors front camera translation once, compensates yaw and roll, and estimates relative depth', async t => {
	const r = rig(t);
	await r.tracker.start();
	assert.equal(await r.frame(), undefined);
	assert.deepEqual(await r.frame(), { x: 0, y: 0, z: 0, time: 72, valid: true, inferenceMs: 8 });
	assert.match(r.statuses.at(-1), /640×480/);
	const rotated = await r.settle({ yaw: 0.8, roll: 0.43 });
	assert.ok(Math.hypot(rotated.x, rotated.y, rotated.z) < 0.01);
	for (const expected of [{ x: 35, y: 18, z: -80 }, { x: -45, y: -20, z: 85 }]) {
		const pose = await r.settle({ ...expected, yaw: 0.65, roll: -0.3 });
		for (const axis of ['x', 'y', 'z']) assert.ok(Math.abs(pose[axis] - expected[axis]) < 0.1);
	}
	r.tracker.recenter();
	const neutral = await r.settle({ x: -45, y: -20, z: 85 });
	assert.equal(Math.hypot(neutral.x, neutral.y, neutral.z), 0);
	assert.deepEqual(r.errors, []);
});

test('loss invalidates the last sample, bounds stale and extreme movement, and eases back after two stable frames', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.settle();
	const last = await r.settle({ x: 45 });
	assert.deepEqual(await r.frame([]), { ...last, valid: false });
	const count = r.poses.length;
	await r.frame([{ keypoints: [] }]);
	await r.frame(face({ x: -80 }));
	assert.equal(r.poses.length, count);
	const acquired = await r.frame(face({ x: -80 }));
	assert.ok(acquired.valid && acquired.x < last.x && acquired.x >= last.x - 16);
	const capped = await r.settle({ x: -300, y: 170, z: 345 });
	assert.ok(capped.x >= -180 && capped.y <= 150 && capped.z <= 320);
	r.advance(421);
	assert.deepEqual(r.poses.at(-1), { ...capped, valid: false });
	r.advance(12000);
	assert.equal(r.stops, 1);
	assert.match(r.errors[0].message, /stalled/);
});

test('stop while awaiting permission immediately silences callbacks and releases a late camera', async t => {
	const r = rig(t);
	const camera = Promise.withResolvers();
	navigator.mediaDevices.getUserMedia = () => camera.promise;
	const starting = r.tracker.start();
	r.tracker.stop();
	const statuses = [...r.statuses];
	await starting;
	camera.resolve(r.stream);
	await camera.promise;
	assert.equal(r.stops, 1);
	assert.equal(r.scheduled, false);
	assert.deepEqual(r.statuses, statuses);
	assert.deepEqual(r.errors, []);
});

test('a late model is disposed once when stop races initialization', async t => {
	const r = rig(t);
	const loading = Promise.withResolvers();
	const entered = Promise.withResolvers();
	r.module.createDetector = signal => {
		entered.resolve(signal);
		return loading.promise;
	};
	const starting = r.tracker.start();
	const signal = await entered.promise;
	r.tracker.stop();
	assert.ok(signal.aborted);
	assert.equal(r.stops, 1);
	await starting;
	loading.resolve(r.detector);
	await loading.promise;
	assert.equal(r.disposals, 1);
	assert.equal(r.scheduled, false);
	assert.deepEqual(r.errors, []);
});

test('stop releases the camera immediately but waits for the one active inference before disposing', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.frame();
	const inference = Promise.withResolvers();
	const reading = r.frame(inference.promise);
	assert.equal(r.scheduled, false);
	r.tracker.stop();
	assert.equal(r.stops, 1);
	assert.equal(r.disposals, 0);
	inference.resolve(face());
	await reading;
	assert.equal(r.disposals, 1);
	assert.equal(r.scheduled, false);
	assert.deepEqual(r.poses, []);
	assert.deepEqual(r.errors, []);
});

test('late, muted, recentered and rotated frames cannot overwrite calibration', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.settle();
	for (const change of [
		() => r.advance(500),
		() => r.track.dispatchEvent(new Event('mute')),
		() => r.tracker.recenter(),
		() => { window.screen.orientation.angle += 90; },
		() => { r.video.videoHeight = 640; r.video.videoWidth = 480; },
	]) {
		const inference = Promise.withResolvers();
		const reading = r.frame(inference.promise);
		change();
		inference.resolve(face({ x: 150 }));
		await reading;
		assert.equal(r.poses.at(-1).valid, false);
		const count = r.poses.length;
		await r.frame();
		assert.equal(r.poses.length, count);
		const pose = await r.frame();
		assert.equal(pose.valid, true);
		assert.equal(pose.x, 0);
	}
	assert.deepEqual(r.errors, []);
});

test('animation fallback skips duplicate video frames until the stream advances', async t => {
	const r = rig(t);
	delete r.video.requestVideoFrameCallback;
	let calls = 0;
	r.detector.estimateFaces = async () => { calls++; return face(); };
	await r.tracker.start();
	await r.frame();
	await r.frame(face(), 0);
	assert.equal(calls, 1);
	await r.frame();
	assert.equal(calls, 2);
	assert.equal(r.poses.length, 1);
	r.tracker.stop();
	assert.equal(r.scheduled, false);
});

for (const reason of ['inference failed', 'camera ended', 'context lost']) {
	test(reason + ' tears down exactly once', async t => {
		const r = rig(t);
		let fail;
		r.module.createDetector = async (_, onError) => { fail = onError; return r.detector; };
		await r.tracker.start();
		if (reason === 'inference failed') await r.frame(Promise.reject(new Error(reason)));
		if (reason === 'camera ended') r.track.dispatchEvent(new Event('ended'));
		if (reason === 'context lost') fail(new Error(reason));
		r.track.dispatchEvent(new Event('ended'));
		r.tracker.stop();
		assert.equal(r.errors.length, 1);
		assert.equal(r.stops, 1);
		assert.equal(r.disposals, 1);
		assert.equal(r.scheduled, false);
		assert.equal(r.timers, 0);
	});
}

test('calibrated camera-axis distance sets the scale of forward movement', async t => {
	const r = rig(t, () => 600);
	await r.tracker.start();
	await r.frame();
	await r.frame();
	const sample = await r.settle({ z: 380 / 6 });
	assert.ok(Math.abs(sample.z - 100) < 0.5, String(sample.z));
});
