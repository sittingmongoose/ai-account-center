const eyeSpacingMm = 63;
const maxPoseAgeMs = 420;

function eye(a, b) {
	if (!a || !b) return null;
	return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, z: (a.z + b.z) / 2 };
}

function measure(points, width, height) {
	if (!points) return null;
	const a = eye(points[33], points[133]);
	const b = eye(points[362], points[263]);
	if (!a || !b || ![a, b].every(p => p.x >= 0 && p.x <= width && p.y >= 0 && p.y <= height)) return null;
	const span = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
	if (!(span >= 12 && span <= width * 0.75 && Math.abs(b.x - a.x) > span * 0.45)) return null;
	const mmPerPixel = eyeSpacingMm / span;
	return {
		x: (width - a.x - b.x) * mmPerPixel / 2,
		y: (height - a.y - b.y) * mmPerPixel / 2,
		span,
	};
}

function clamp(value, min, max) {
	return Math.min(max, Math.max(min, value));
}

function previewPose(offset, previous, time) {
	const x = clamp(offset.x, -180, 180);
	const y = clamp(offset.y, -150, 150);
	const z = clamp(offset.z, -180, 320);
	if (!previous) return { x, y, z };
	const elapsed = previous.valid ? clamp(time - previous.time, 1, 64) : 16;
	const distance = Math.hypot(x - previous.x, y - previous.y, z - previous.z);
	if (distance <= elapsed) return { x, y, z };
	const gain = elapsed / distance;
	return {
		x: previous.x + (x - previous.x) * gain,
		y: previous.y + (y - previous.y) * gain,
		z: previous.z + (z - previous.z) * gain,
	};
}

function frameTime(metadata, now) {
	for (const time of [metadata?.captureTime, metadata?.receiveTime, metadata?.presentationTime]) {
		if (Number.isFinite(time) && time >= 0 && time <= now) return time;
	}
	return now;
}

function orientation() {
	return window.screen.orientation?.angle ?? window.orientation ?? 0;
}

export function createTracker({ onPose, onStatus, onError, distanceMm = () => 380, calibrated = () => false }) {
	const controller = new AbortController();
	const { signal } = controller;
	const stopped = new Promise(resolve => signal.addEventListener('abort', () => resolve(), { once: true }));
	let starting;
	let video;
	let stream;
	let track;
	let detector;
	let frame;
	let expiry;
	let stall;
	let busy = false;
	let revision = 0;
	let resetDetector = false;
	let format;
	let lastFrame;
	let lastCapture = -Infinity;
	let lastStatus;
	let neutral;
	let candidate;
	let lastPose;
	let due = false;

	function status(message) {
		if (signal.aborted || message === lastStatus) return;
		lastStatus = message;
		onStatus(message);
	}

	function releaseDetector() {
		const current = detector;
		detector = null;
		current?.dispose();
	}

	function stop() {
		if (signal.aborted) return;
		controller.abort();
		clearTimeout(expiry);
		clearTimeout(stall);
		if (frame != null) {
			if (video.requestVideoFrameCallback) video.cancelVideoFrameCallback(frame);
			else window.cancelAnimationFrame(frame);
		}
		stream?.getTracks().forEach(item => item.stop());
		if (video) {
			video.pause();
			video.srcObject = null;
		}
		if (!busy) releaseDetector();
	}

	function fail(error) {
		if (signal.aborted) return;
		stop();
		onError(error instanceof Error ? error : new Error('Face tracking failed.'));
	}

	function lose() {
		if (signal.aborted) return;
		clearTimeout(expiry);
		candidate = null;
		resetDetector = true;
		if (lastPose?.valid) {
			lastPose = { ...lastPose, valid: false };
			onPose(lastPose);
		}
	}

	function search() {
		due = false;
		lose();
		status('Looking for a face');
	}

	function resetReference() {
		if (signal.aborted) return;
		revision++;
		neutral = null;
		search();
		lastPose = null;
	}

	function recenter() {
		lastCapture = performance.now();
		resetReference();
	}

	function publish(sample, time, inferenceMs, age) {
		if (!sample) return search();
		due = true;
		status(`Tracking · ${video.width}×${video.height} · WebGL`);
		if (age >= maxPoseAgeMs) return lose();
		const world = calibrated();
		if (!lastPose?.valid && (!world || !neutral)) {
			const stable = candidate && time - candidate.time < maxPoseAgeMs &&
				Math.hypot(sample.x - candidate.x, sample.y - candidate.y) < 28 &&
				Math.abs(sample.span / candidate.span - 1) < 0.1;
			candidate = { ...sample, time };
			if (!stable) return;
			neutral ??= { ...sample, distanceMm: distanceMm() };
		}
		const offset = {
			x: sample.x - neutral.x,
			y: sample.y - neutral.y,
			z: neutral.distanceMm * (neutral.span / sample.span - 1),
		};
		const delta = world ? { ...offset, world } : previewPose(offset, lastPose, time);
		lastPose = { ...delta, time, inferenceMs, valid: true };
		clearTimeout(expiry);
		expiry = setTimeout(lose, maxPoseAgeMs - age);
		onPose(lastPose);
	}

	function schedule() {
		if (signal.aborted) return;
		frame = video.requestVideoFrameCallback
			? video.requestVideoFrameCallback(readFrame)
			: window.requestAnimationFrame(readFrame);
	}

	function watchStream() {
		clearTimeout(stall);
		stall = setTimeout(() => fail(new Error('Camera tracking stalled. Restart tracking.')), 12000);
	}

	async function readFrame(_, metadata) {
		frame = null;
		if (signal.aborted) return;
		if (track.muted || video.readyState < 2 || !video.videoWidth || !video.videoHeight ||
			(!video.requestVideoFrameCallback && lastFrame === video.currentTime)) {
			schedule();
			return;
		}
		lastFrame = video.currentTime;
		busy = true;
		try {
			const width = video.videoWidth;
			const height = video.videoHeight;
			const angle = orientation();
			const key = width + ':' + height + ':' + angle;
			if (format !== key) {
				video.width = width;
				video.height = height;
				format = key;
				resetReference();
			}
			if (signal.aborted) return;
			if (resetDetector) {
				detector.reset();
				resetDetector = false;
			}
			const generation = revision;
			const start = performance.now();
			const time = frameTime(metadata, start);
			if (time <= lastCapture) return;
			lastCapture = time;
			if (start - time >= maxPoseAgeMs) {
				due = true;
				return lose();
			}
			watchStream();
			const faces = await detector.estimateFaces(video);
			const end = performance.now();
			if (signal.aborted || generation !== revision) return;
			if (angle !== orientation() || width !== video.videoWidth || height !== video.videoHeight) {
				recenter();
				return;
			}
			publish(measure(faces[0]?.keypoints, width, height), time, end - start, end - time);
		} catch (error) {
			fail(error);
		} finally {
			busy = false;
			if (signal.aborted) releaseDetector();
			else schedule();
		}
	}

	async function open() {
		if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia) {
			throw new Error('Camera tracking needs a secure connection and camera support.');
		}
		if (navigator.userActivation?.isActive === false) throw new Error('Tap to start camera tracking.');
		status('Requesting the front camera');
		if (signal.aborted) return;
		const camera = await navigator.mediaDevices.getUserMedia({
			audio: false,
			video: { facingMode: { ideal: 'user' }, width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { ideal: 60 } },
		});
		if (signal.aborted) {
			camera.getTracks().forEach(item => item.stop());
			return;
		}
		stream = camera;
		track = stream.getVideoTracks()[0];
		const facing = track?.getSettings?.().facingMode;
		if (!track || track.readyState !== 'live' || (facing && facing !== 'user')) {
			throw new Error('The front camera is unavailable.');
		}
		track.addEventListener('ended', () => fail(new Error('Camera disconnected.')), { signal });
		track.addEventListener('mute', () => {
			revision++;
			search();
		}, { signal });
		video = document.createElement('video');
		video.muted = true;
		video.playsInline = true;
		video.srcObject = stream;
		video.addEventListener('error', () => fail(new Error('Camera playback failed.')), { signal });
		status('Loading local face tracking');
		if (signal.aborted) return;
		watchStream();
		await video.play();
		if (signal.aborted) return;
		clearTimeout(stall);
		const module = await window.aacLoadDetector();
		if (signal.aborted) return;
		watchStream();
		detector = await module.createDetector(signal, fail, watchStream, video);
		if (signal.aborted) {
			releaseDetector();
			return;
		}
		watchStream();
		status('Looking for a face');
		schedule();
	}

	function start() {
		if (signal.aborted) return Promise.resolve();
		starting ??= Promise.race([open().catch(fail), stopped]);
		return starting;
	}

	return { start, recenter, stop, get due() { return due; } };
}
