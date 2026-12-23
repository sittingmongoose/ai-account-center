import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as tf from '@tensorflow/tfjs-core';
import { MathBackendWebGL, setWebGLContext } from '@tensorflow/tfjs-backend-webgl';
import { createDetector } from '../hologram/detector.js';
import { createTracker } from '../hologram/tracker.js';
import { createMotion } from '../hologram/pose.js';
import { calibrate } from '../hologram/calibration.js';
import { frameLayout, openOutput } from '../hologram/index.js';
import { createProjection, defaults } from '../hologram/projection.js';
import { Vector3 } from 'three';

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

const camera = { videoWidth: 640, videoHeight: 480 };

function graphicsDevice(t, pollsPerProgram = 0) {
	const detectors = [];
	const device = {
		textures: new Set(), programs: new Map(), lost: false, linked: 0, blocked: 0,
		async start(...options) {
			detectors.push(await createDetector(...options, camera));
			return detectors.at(-1);
		},
	};
	const make = kind => () => {
		const item = {};
		device[kind].add(item);
		return item;
	};
	const finished = program => device.lost || !(device.programs.get(program) > 0);
	const calls = {
		TEXTURE0: 0,
		canvas: new EventTarget(),
		isContextLost: () => device.lost,
		getError: () => 'NO_ERROR',
		checkFramebufferStatus: () => 'FRAMEBUFFER_COMPLETE',
		getExtension: () => ({ COMPLETION_STATUS_KHR: 'COMPLETION_STATUS_KHR' }),
		getParameter: name => name === 'MAX_TEXTURE_IMAGE_UNITS' ? 16 : 16384,
		getShaderParameter: () => true,
		getAttribLocation: () => 0,
		clientWaitSync: () => 'CONDITION_SATISFIED',
		createTexture: make('textures'),
		deleteTexture: texture => device.textures.delete(texture),
		linkProgram(program) {
			device.linked++;
			device.programs.set(program, pollsPerProgram);
		},
		deleteProgram: program => device.programs.delete(program),
		getProgramParameter(program, name) {
			if (name === 'COMPLETION_STATUS_KHR') {
				if (finished(program)) return true;
				device.programs.set(program, device.programs.get(program) - 1);
				return false;
			}
			if (!finished(program)) device.blocked++;
			return true;
		},
	};
	const gl = new Proxy(calls, {
		get: (_, name) => calls[name] ?? (/^[A-Z0-9_]+$/.test(name) ? name : () => ({})),
	});
	setWebGLContext(2, gl);
	tf.registerBackend('webgl', () => new MathBackendWebGL(), 2);
	t.after(() => {
		detectors.forEach(detector => detector.dispose());
		tf.removeBackend('webgl');
	});
	replace(t, 'window', { location: { origin: 'null' }, aacHologramModel: localModels(t) });
	return Object.assign(device, { gl });
}

function assertReleased(device) {
	assert.equal(tf.engine().state.numTensors, 0);
	assert.equal(device.textures.size, 0);
	assert.equal(device.programs.size, 0);
}

test('TFJS loads both pinned graphs from offline blobs, handles context loss and releases every tensor', async t => {
	const controller = new AbortController();
	await assert.rejects(createDetector(controller.signal, assert.fail), /WebGL/);
	const device = graphicsDevice(t);
	const errors = [];
	for (let cycle = 0; cycle < 2; cycle++) {
		device.lost = false;
		const detector = await device.start(controller.signal, e => errors.push(e), () => {});
		assert.equal(tf.getBackend(), 'webgl');
		assert.equal(tf.env().get('WEBGL_CPU_FORWARD'), false);
		assert.equal(tf.engine().state.numTensors, 216);
		detector.reset();
		const { pollFence } = tf.backend().getGPGPUContext();
		device.lost = true;
		device.gl.canvas.dispatchEvent(new Event('webglcontextlost'));
		await assert.rejects(pollFence({ isFencePassed: () => false }), /graphics context/);
		detector.dispose();
		assertReleased(device);
		device.gl.canvas.dispatchEvent(new Event('webglcontextlost'));
		assert.equal(errors.length, cycle + 1);
		assert.match(errors.at(-1).message, /graphics context/);
	}
	device.lost = false;
	const load = window.aacHologramModel;
	window.aacHologramModel = async name => {
		const url = await load(name);
		if (name === 'detector') URL.revokeObjectURL(url);
		return url;
	};
	await assert.rejects(device.start(controller.signal, assert.fail, assert.fail));
	assertReleased(device);
	window.aacHologramModel = async () => 'https://example.invalid/model.json';
	await assert.rejects(device.start(controller.signal, assert.fail, assert.fail), /local face model/);
});

test('both models are built while the detector loads without holding up the page, and the first picture finds them ready', async t => {
	const device = graphicsDevice(t, 3);
	let finished = 0;
	const detector = await device.start(new AbortController().signal, assert.fail, () => finished++);
	assert.equal(device.blocked, 0);
	const { videoWidth: width, videoHeight: height } = camera;
	const shapesWithoutDevice = tf.env().get('WEBGL_CPU_FORWARD');
	tf.env().set('WEBGL_CPU_FORWARD', true);
	t.after(() => tf.env().set('WEBGL_CPU_FORWARD', shapesWithoutDevice));
	await detector.estimateFaces({ width, height, data: new Uint8Array(width * height * 4) });
	assert.ok(device.blocked < 10, `The first picture held up the page for ${device.blocked} programs.`);
	assert.ok(device.linked > 200);
	assert.equal(finished, device.linked - device.blocked);
});

test('stopping while programs are built ends at the next one, releases everything and frees the way for the next start', async t => {
	const device = graphicsDevice(t, 3);
	const controller = new AbortController();
	let finished = 0;
	await assert.rejects(device.start(controller.signal, assert.fail, () => {
		if (++finished === 10) controller.abort();
	}), { name: 'AbortError' });
	assert.equal(finished, 10);
	assertReleased(device);
	const next = await device.start(new AbortController().signal, assert.fail, () => {});
	next.dispose();
	assertReleased(device);
});

test('a graphics context lost while programs are built is reported and releases everything', async t => {
	const device = graphicsDevice(t, 3);
	let finished = 0;
	await assert.rejects(device.start(new AbortController().signal, assert.fail, () => {
		if (++finished === 10) device.lost = true;
	}), /graphics context/);
	assertReleased(device);
});

function face({ x = 0, y = 0, z = 0, yaw = 0, roll = 0, distance = 380 } = {}) {
	const keypoints = [];
	const scale = distance / (distance + z);
	for (const [index, offset] of [[33, -44], [133, -19], [362, 19], [263, 44]]) {
		keypoints[index] = {
			x: 320 + scale * (offset * Math.cos(yaw) * Math.cos(roll) - x),
			y: 240 + scale * (offset * Math.cos(yaw) * Math.sin(roll) - y),
			z: scale * offset * Math.sin(yaw),
		};
	}
	return [{ keypoints }];
}

function chosenFacing(cameras, { exact, ideal }) {
	const allowed = cameras.filter(facing => exact === undefined || facing === exact);
	if (!allowed.length) throw Object.assign(new Error(), { name: 'OverconstrainedError', constraint: 'facingMode' });
	return allowed.find(facing => facing === ideal) ?? allowed[0];
}

function rig(t, distanceMm, cameras = ['user']) {
	const poses = [];
	const errors = [];
	const statuses = [];
	const requests = [];
	let now = 0;
	let pending;
	let result;
	let facing;
	let opened = 0;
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
		readyState: 'live', getSettings: () => facing ? { facingMode: facing } : {}, stop: () => stopped++,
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
		mediaDevices: { getUserMedia: async constraints => {
			requests.push(constraints);
			facing = chosenFacing(cameras, constraints.video.facingMode);
			opened++;
			return stream;
		} },
	});
	replace(t, 'document', { createElement: tag => { assert.equal(tag, 'video'); return video; } });
	const tracker = createTracker({
		distanceMm,
		onPose: pose => poses.push(pose), onError: error => errors.push(error), onStatus: message => statuses.push(message),
	});
	t.after(tracker.stop);
	async function frame(faces = face(), tick = 32, metadata) {
		assert.ok(pending);
		result = faces;
		advance(tick);
		video.currentTime += tick / 1000;
		const read = pending;
		pending = undefined;
		await read(now, metadata);
		return poses.at(-1);
	}
	async function settle(options) {
		for (let i = 0; i < 20; i++) await frame(face(options));
		return poses.at(-1);
	}
	return {
		track, stream, video, module, detector, tracker, requests, poses, errors, statuses, advance, frame, settle,
		get scheduled() { return !!pending; },
		get facing() { return facing; },
		get opened() { return opened; },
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

for (const [device, cameras, facing] of [
	['a computer webcam that reports no facing', [undefined], undefined],
	['the front one of the cameras of a phone', ['environment', 'user'], 'user'],
]) {
	test('head tracking opens ' + device, async t => {
		const r = rig(t, undefined, cameras);
		await r.tracker.start();
		assert.deepEqual(r.errors, []);
		assert.equal(r.opened, 1);
		assert.equal(r.facing, facing);
		assert.equal(r.statuses.at(-1), 'Looking for a face');
		assert.ok((await r.settle()).valid);
	});
}

for (const reason of ['insecure', 'no gesture', 'permission denied', 'rear camera']) {
	test('rejects ' + reason + ' and cleans up', async t => {
		const r = rig(t, undefined, reason === 'rear camera' ? ['environment'] : undefined);
		if (reason === 'insecure') window.isSecureContext = false;
		if (reason === 'no gesture') navigator.userActivation.isActive = false;
		if (reason === 'permission denied') navigator.mediaDevices.getUserMedia = async () => { throw new Error('Denied'); };
		await r.tracker.start();
		assert.equal(r.errors.length, 1);
		assert.ok(r.errors[0] instanceof Error);
		assert.equal(r.requests.length, reason === 'rear camera' ? 1 : 0);
		assert.equal(r.stops, r.opened);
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

test('a slow first download of the detector is waited for, and the camera is watched again after it', async t => {
	const r = rig(t);
	const download = Promise.withResolvers();
	const asked = Promise.withResolvers();
	window.aacLoadDetector = () => {
		asked.resolve();
		return download.promise;
	};
	const starting = r.tracker.start();
	await asked.promise;
	r.advance(90000);
	assert.deepEqual(r.errors, []);
	assert.equal(r.stops, 0);
	assert.equal(r.statuses.at(-1), 'Loading local face tracking');
	download.resolve(r.module);
	await starting;
	assert.equal(r.statuses.at(-1), 'Looking for a face');
	assert.ok((await r.settle()).valid);
	r.advance(12000);
	assert.match(r.errors[0].message, /stalled/);
	assert.equal(r.stops, 1);
});

test('a detector that gets ready slowly is waited for while it advances, and the camera is watched after it', async t => {
	const r = rig(t);
	const ready = Promise.withResolvers();
	let advance;
	r.module.createDetector = (signal, onError, onProgress) => {
		advance = onProgress;
		return ready.promise;
	};
	const starting = r.tracker.start();
	await new Promise(setImmediate);
	for (let step = 0; step < 10; step++) {
		r.advance(11999);
		advance?.();
	}
	assert.deepEqual(r.errors, []);
	assert.equal(r.statuses.at(-1), 'Loading local face tracking');
	ready.resolve(r.detector);
	await starting;
	assert.ok((await r.settle()).valid);
	r.advance(12000);
	assert.match(r.errors[0].message, /stalled/);
	assert.equal(r.stops, 1);
});

for (const [step, hang] of [
	['a camera that never starts to play', r => { r.video.play = () => new Promise(() => {}); }],
	['a detector that never gets ready', r => { r.module.createDetector = () => new Promise(() => {}); }],
	['a detector that stops half way', r => {
		r.module.createDetector = (signal, onError, onProgress) => {
			onProgress?.();
			return new Promise(() => {});
		};
	}],
]) {
	test(step + ' ends after 12 seconds and releases the camera', async t => {
		const r = rig(t);
		hang(r);
		const starting = r.tracker.start();
		await new Promise(setImmediate);
		r.advance(11999);
		assert.deepEqual(r.errors, []);
		r.advance(1);
		await starting;
		assert.match(r.errors[0].message, /stalled/);
		assert.equal(r.stops, 1);
		assert.equal(r.timers, 0);
	});
}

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

test('ordinary camera steps reach the observer without a second low-pass filter', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.frame();
	await r.frame();
	for (const x of [3, 18, 3, 0]) {
		const pose = await r.frame(face({ x }));
		assert.equal(pose.x, x);
	}
});

test('pose time and expiry include camera buffering while inference time stays separate', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.frame(face(), 32, { captureTime: 1 });
	const pose = await r.frame(face(), 32, {captureTime: 21, receiveTime: 35, presentationTime: 55});
	assert.equal(pose.time, 21);
	assert.equal(pose.inferenceMs, 8);
	r.advance(360);
	assert.ok(r.poses.at(-1).valid);
	r.advance(1);
	assert.equal(r.poses.at(-1).valid, false);
});

test('stale or repeated captures cannot center a new webcam session', async t => {
	const r = rig(t);
	await r.tracker.start();
	r.advance(500);
	await r.frame(face({ x: 8 }), 32, { captureTime: 120 });
	await r.frame(face({ x: 8 }), 32, { captureTime: 120 });
	assert.equal(r.poses.length, 0);
	await r.frame(face(), 32, { captureTime: 560 });
	await r.frame(face(), 32, { captureTime: 560 });
	assert.equal(r.poses.length, 0);
	const pose = await r.frame(face(), 32, { captureTime: NaN, receiveTime: 636 });
	assert.equal(pose.time, 636);
	assert.equal((await r.frame(face(), 32, { captureTime: 10000, presentationTime: 670 })).time, 670);
	assert.equal((await r.frame()).time, performance.now() - 8);
});

test('a frame buffered before Recenter cannot establish the new neutral', async t => {
	const r = rig(t);
	await r.tracker.start();
	await r.frame();
	await r.frame();
	r.tracker.recenter();
	const count = r.poses.length;
	await r.frame(face(), 32, {captureTime: 77});
	await r.frame(face(), 32, {captureTime: 100});
	assert.equal(r.poses.length, count);
	assert.ok((await r.frame(face(), 32, {captureTime: 140})).valid);
});

async function webcam(t, config) {
	const r = rig(t);
	const ready = Promise.withResolvers();
	const schedule = r.video.requestVideoFrameCallback;
	r.video.requestVideoFrameCallback = callback => {
		const id = schedule(callback);
		ready.resolve();
		return id;
	};
	let status;
	const motion = createMotion(() => {}, text => { status = text; });
	t.after(() => motion.stop(false));
	motion.start(config);
	await ready.promise;
	const sample = () => motion.sample(performance.now(), 40, config);
	async function step(options) {
		await r.frame(face({ distance: config.eyeZ, ...options }), 32, { captureTime: performance.now() + 12 });
		return sample();
	}
	await step();
	const origin = await step();
	const text = reading => reading.notice ?? status;
	async function play(seconds, rate, latency, faceAt) {
		const interval = 1000 / 60, shown = [];
		let next = 0;
		for (let time = 0; time < seconds * 1000; time += interval) {
			if (time >= next) {
				next += 1000 / rate;
				await r.frame(faceAt(time - latency), interval - 8, { captureTime: performance.now() + interval - latency });
			} else r.advance(interval);
			const reading = motion.sample(performance.now(), interval, config);
			shown.push({ x: reading.eye.x, text: text(reading) });
		}
		return shown;
	}
	return { origin, motion, sample, step, play, frame: r.frame, advance: r.advance, video: r.video, requests: r.requests };
}

const display = { ...defaults, window: true, auto: true, gentle: true, widthMm: 480, heightMm: 300, eyeY: 0, eyeZ: 600 };

for (const hz of [30, 60]) {
	test(`a ${hz} Hz webcam lean stays smooth between captures without losing depth response`, async t => {
		const r = await webcam(t, display);
		const interval = 1000 / 120;
		const latency = hz === 30 ? 60 : 38;
		const depth = time => 120 * Math.sin(Math.max(0, time) * Math.PI / 1100);
		let previous = 0, speed = 0, acceleration = 0, error = 0, count = 0;
		for (let i = 0; i < 720; i++) {
			const time = i * interval;
			if (i % (120 / hz) === 0) {
				const captureTime = performance.now() + interval - latency;
				await r.frame(face({ distance: display.eyeZ, z: depth(time - latency) }), interval - 8, { captureTime });
			} else r.advance(interval);
			const { eye, valid } = r.motion.sample(performance.now(), interval, display);
			assert.ok(valid);
			const z = eye.z - display.eyeZ;
			if (i >= 120) {
				acceleration += (z - previous - speed) ** 2;
				error += (z / 1.5 - depth(time)) ** 2;
				count++;
			}
			speed = z - previous;
			previous = z;
		}
		const rms = sum => Math.sqrt(sum / count);
		t.diagnostic(JSON.stringify({ hz, acceleration: rms(acceleration), error: rms(error) }));
		assert.ok(rms(acceleration) < .25);
		assert.ok(rms(error) < 22.5);
	});
}

test('measured webcam travel crosses the preview limits and keeps the display plane fixed', async t => {
	const r = await webcam(t, display);
	const projection = createProjection();
	const size = { width: 1440, height: 900, bufferWidth: 1440, bufferHeight: 900 };
	function mark(eye) {
		const [pass] = projection.update({ ...size, config: display, eye });
		const pin = new Vector3(0, 21, 26);
		const right = new Vector3(1, 0, 0).applyQuaternion(pass.camera.quaternion);
		const front = pin.clone().add(new Vector3(0, 0, 16).applyQuaternion(pass.camera.quaternion));
		const span = front.clone().add(right).project(pass.camera).x - front.project(pass.camera).x;
		return { pin: pin.project(pass.camera), span };
	}
	const start = mark(r.origin.eye);
	const travel = [];
	for (const move of [{ x: 235 }, { z: -210 }, { z: 410 }, {}]) {
		let reading;
		for (let n = 0; n < 28; n++) reading = await r.step(move);
		travel.push(reading.eye);
	}
	const [side, near, far, back] = travel;
	t.diagnostic(JSON.stringify({side, near, far, back}));
	assert.ok(side.x > 115 && side.x < 125);
	assert.ok(near.z < 400 && far.z > 990);
	assert.ok(mark(near).span > start.span && mark(far).span < start.span);
	for (const eye of travel) {
		const { pin } = mark(eye);
		assert.ok(Math.hypot(pin.x - start.pin.x, pin.y - start.pin.y) < 1e-8);
	}
	assert.ok(Math.hypot(back.x, back.y, back.z - 600) < .001);
	assert.equal(r.origin.age, 28);
	assert.equal(r.origin.inferenceMs, 8);
	assert.equal(r.requests[0].video.frameRate.ideal, 60);
	assert.equal(r.requests[0].video.frameRate.min, undefined);
});

test('a missing face leaves a still measured view in place, a longer absence reports it gone and Stop restores the manual preview', async t => {
	const r = await webcam(t, display);
	let previous;
	for (let n = 0; n < 14; n++) previous = await r.step({ x: 90 });
	await r.frame([]);
	const held = r.sample();
	assert.ok(held.valid);
	assert.deepEqual(held.eye, previous.eye);
	assert.deepEqual((await r.step({ x: -90 })).eye, held.eye);
	const rejoined = await r.step({ x: -90 });
	assert.ok(rejoined.valid);
	assert.deepEqual(rejoined.eye, held.eye);
	let gone;
	for (let n = 0; n < 20; n++) {
		await r.frame([]);
		gone = r.sample();
	}
	assert.equal(gone.valid, false);
	r.motion.stop();
	assert.equal(r.video.srcObject, null);
	assert.deepEqual(r.motion.sample(performance.now(), 16, defaults).eye, { x: 0, y: 260, z: 350 });
});

const swaying = time => face({ distance: display.eyeZ, x: 60 * Math.sin(Math.max(0, time) * Math.PI / 1000) });

for (const [view, config, paces] of [
	['measured view', display, { follows: [[30, 60], [30, 205], [10, 100], [7.5, 100]],
		stands: [[30, 240], [30, 425], [30, 440], [10, 240], [6.5, 100], [5, 100], [2, 100]] }],
	['preview', defaults, { follows: [[30, 60], [30, 240], [5, 100]], stands: [[30, 425], [30, 440], [2, 100]] }],
]) {
	for (const [rate, latency] of paces.follows) {
		test(`a ${view} fed ${rate} pictures a second, ${latency} ms old, moves and says that it is tracking`, async t => {
			const r = await webcam(t, config);
			const shown = (await r.play(5, rate, latency, swaying)).slice(150);
			assert.ok(Math.max(...shown.map(frame => frame.x)) - Math.min(...shown.map(frame => frame.x)) > 20);
			for (const { text } of shown) assert.match(text, /^Tracking · 640×480/);
		});
	}
	for (const [rate, latency] of paces.stands) {
		test(`a ${view} fed ${rate} pictures a second, ${latency} ms old, stands still and says that tracking is too slow`, async t => {
			const r = await webcam(t, config);
			const shown = (await r.play(5, rate, latency, swaying)).slice(150);
			assert.ok(Math.max(...shown.map(frame => frame.x)) - Math.min(...shown.map(frame => frame.x)) < .1);
			for (const { text } of shown) assert.match(text, /too slow/);
		});
	}
}

test('a face that leaves and returns, or a short pause between pictures, is never called slow', async t => {
	const r = await webcam(t, display);
	const texts = async (...options) => new Set((await r.play(...options)).map(frame => frame.text));
	const tracking = new Set(['Tracking · 640×480 · WebGL']);
	assert.deepEqual(await texts(1, 30, 60, swaying), tracking);
	assert.deepEqual(await texts(3, 30, 60, () => []), new Set(['Looking for a face']));
	assert.deepEqual(await texts(1, 30, 60, swaying), tracking);
	r.advance(700);
	assert.deepEqual(await texts(2, 30, 60, swaying), tracking);
});

test('only a measured, unchanged flat canvas uses webcam window geometry', t => {
	const surface = Object.assign(new EventTarget(), { width: 1920, height: 1080, orientation: { angle: 0 } });
	const resolution = new EventTarget();
	const viewport = { scale: 1 };
	replace(t, 'screen', surface);
	replace(t, 'window', Object.assign(new EventTarget(), {
		innerWidth: 1440, innerHeight: 900, devicePixelRatio: 1, screen: surface, visualViewport: viewport,
		matchMedia: () => resolution,
	}));
	const ui = new Proxy({ canvas: { clientWidth: 1440, clientHeight: 900 } }, {
		get: (target, k) => target[k] ??= { parentElement: {}, nextElementSibling: {}, value: '', toggleAttribute(name, on) { this[name] = on; } },
	});
	const dialog = { dataset: {}, style: { setProperty() {} } };
	const calibration = calibrate({dialog, ui, choose() {}}, new AbortController().signal, () => {}, () => {}, () => {});
	const preview = calibration.config;
	const view = () => calibration.view(true);
	const enter = (key, value) => {
		ui[key].value = String(value);
		ui[key].onchange();
	};
	assert.equal(view(), preview);
	for (const width of [0, 1, 10001, NaN]) {
		enter('windowWidth', width);
		enter('windowDistance', 600);
		assert.equal(view(), preview);
	}
	enter('windowDistance', '');
	enter('windowWidth', 480);
	assert.equal(view(), preview);
	for (const value of ['', 0, 179, 1510, 'oops']) {
		enter('windowDistance', value);
		assert.equal(view(), preview);
	}
	enter('windowDistance', 600);
	for (const [key, value] of Object.entries(display)) assert.equal(view()[key], value, key);
	assert.equal(calibration.view(false), preview);
	assert.equal(preview.eyeZ, 350);
	enter('mode', 'duo');
	assert.equal(view(), preview);
	enter('mode', 'flat');
	assert.ok(view().window);
	calibration.drag(22, 272);
	assert.equal(view().eyeX, 22);
	assert.equal(view().eyeY, 12);
	ui.center.onclick();
	assert.equal(view().eyeX, 0);
	assert.equal(view().eyeY, 12);
	for (const change of [
		() => { ui.canvas.clientWidth -= 120; calibration.sizeChanged(); },
		() => { window.devicePixelRatio = 2; resolution.dispatchEvent(new Event('change')); },
		() => { surface.width = 1600; surface.dispatchEvent(new Event('change')); },
		() => { viewport.scale = 1.25; calibration.sizeChanged(); },
	]) {
		change();
		assert.equal(view(), preview);
		assert.equal(ui.windowWidth.value, '');
		viewport.scale = 1;
		calibration.sizeChanged();
		enter('windowWidth', 440);
		assert.equal(view().heightMm, 300);
	}
	ui.reset.onclick();
	assert.equal(view(), preview);
	assert.equal(ui.windowDistance.value, '');
});

test('Home and Analytics open the folded scene with the same border and head follow as the Landscapes demo', () => {
	const kit = readFileSync(new URL('../../KitSource/AccountCenterApp.swift', import.meta.url), 'utf8');
	const looks = readFileSync(new URL('../../KitSource/LandscapeLooks.swift', import.meta.url), 'utf8');
	const usual = kit.match(/static let usual = HeadTravel\.(\w+)/)[1];
	const share = Number(kit.match(/var share: Double\? \{[^}]*/)[0].match(new RegExp('case \\.' + usual + ': ([\\d.]+)'))[1]);
	const border = looks.match(/static let foldedGlass = "(\w+)"/)[1];
	assert.ok(share > 0 && share < 1);
	const ui = { grid: {value: 'lines'}, tabletop: {checked: true}, depthRaise: {}, depthSide: {value: '0'} };
	const folded = frameLayout({ ...defaults, mode: 'duo', auto: true }, ui, { running: true }, true, false, false, 0);
	assert.equal(folded.reference, border);
	assert.equal(folded.headShare, share);
	const flat = frameLayout(defaults, ui, { running: true }, true, false, false, 0);
	assert.equal(flat.reference, undefined);
	assert.equal(flat.headShare, undefined);
});

test('Home and Analytics open with the highlight intensity of the Landscapes demo, and the slider still sets it', t => {
	const kit = readFileSync(new URL('../../KitSource/AccountCenterApp.swift', import.meta.url), 'utf8');
	const intensities = [...kit.matchAll(/"intensity": ([\d.]+)/g)].map(match => Number(match[1]));
	assert.equal(intensities.length, 1);
	for (const metal of [true, false]) {
		const shown = {};
		const brilliance = { nextElementSibling: shown, toggleAttribute(name, on) { this[name] = on; }, addEventListener(type, heard) { this[type] = heard; } };
		const canvas = { parentElement: { append() {} } };
		const ui = { canvas, brilliance, hdr: {}, hdrOptions: {}, hdrStatus: {}, resolve: {}, nativeOptions: {} };
		const output = openOutput(ui, metal, () => {});
		t.after(() => output.dispose());
		output.resume(false);
		assert.equal(Number(brilliance.value) / 100, intensities[0], metal ? 'Metal' : 'web');
		assert.equal(shown.textContent, brilliance.value + '%');
		brilliance.value = '35';
		brilliance.oninput();
		brilliance.input();
		assert.equal(brilliance.value, '35');
		assert.equal(shown.textContent, '35%');
		assert.equal(brilliance['data-changed'], true);
		brilliance.restore();
		assert.equal(Number(brilliance.value) / 100, intensities[0]);
		assert.equal(shown.textContent, brilliance.value + '%');
		assert.equal(brilliance['data-changed'], false);
	}
});

test('only automatic Metal tabletop and its depth check use the measured response, and the check keeps the full lean', () => {
	const duo = { ...defaults, mode: 'duo', auto: true };
	const ui = { grid: {value: 'dots'}, depthGrid: {value: 'lines'}, tabletop: {checked: true}, depthRaise: {}, depthSide: {value: '27'} };
	const motion = { running: true };
	const layout = (config = duo, metal = true, check = false) => frameLayout(config, ui, motion, metal, check, false, 2);
	assert.deepEqual(layout(), { ...duo, reference: 'margin', tabletop: true, grid: 'dots', viewResponse: 'window', gentle: true, headShare: 0.55 });
	assert.deepEqual(layout(duo, false), { ...duo, grid: 'dots' });
	assert.deepEqual(layout(defaults, false), { ...defaults, grid: 'dots' });
	assert.deepEqual(layout(defaults), { ...defaults, grid: 'dots' });
	for (const change of [{auto: false}, {eyeZ: 420}, {eyeY: 315}]) {
		assert.deepEqual(layout({...duo, ...change}), {...duo, ...change, reference: 'margin', tabletop: true, grid: 'dots'});
	}
	motion.running = false;
	motion.manualCenter = true;
	const check = { instrument: true, grid: 'lines', raise: 2, manualSide: true, eyeX: 27 };
	assert.deepEqual(layout(duo, true, true), { ...duo, ...check, viewResponse: 'window' });
	assert.deepEqual(layout({...duo, eyeZ: 420}, true, true), { ...duo, ...check, eyeZ: 420 });
	ui.tabletop.checked = false;
	assert.deepEqual(layout(), { ...duo, grid: 'dots', manualSide: true });
});
