import * as tf from '@tensorflow/tfjs-core';
import '@tensorflow/tfjs-backend-webgl';
import { createDetector as loadFaceMesh, SupportedModels } from '@tensorflow-models/face-landmarks-detection';

let available = Promise.resolve();

function localBlob(path) {
	const url = new URL(path);
	if (url.protocol !== 'blob:' || url.origin !== window.location.origin) {
		throw new Error('The local face model is unavailable.');
	}
	return url.href;
}

async function model(name, signal) {
	const url = localBlob(await window.aacHologramModel(name));
	const handler = tf.io.http(url, {
		requestInit: { signal },
		weightUrlConverter: async path => localBlob(path),
	});
	return tf.io.fromMemory(await handler.load());
}

function contextError() {
	return new Error('Face tracking lost its graphics context. Restart tracking.');
}

function guardFences(gpu) {
	const poll = gpu.pollFence.bind(gpu);
	gpu.pollFence = async fence => {
		await poll({ ...fence, isFencePassed: () => gpu.gl.isContextLost() || fence.isFencePassed() });
		if (gpu.gl.isContextLost()) throw contextError();
	};
}

export async function createDetector(signal, onError) {
	const previous = available;
	let release;
	available = new Promise(resolve => { release = resolve; });
	await previous;
	let mesh;
	let gl;
	let factory;
	let disposed = false;
	const lost = () => onError(contextError());

	function dispose() {
		if (disposed) return;
		disposed = true;
		gl?.canvas.removeEventListener('webglcontextlost', lost);
		try {
			mesh?.dispose();
		} finally {
			try {
				if (factory) {
					tf.removeBackend('webgl');
					tf.registerBackend('webgl', factory, 2);
				}
			} finally {
				release();
			}
		}
	}

	try {
		signal.throwIfAborted();
		factory = tf.findBackendFactory('webgl');
		tf.env().set('WEBGL_CPU_FORWARD', false);
		if (!factory || !await tf.setBackend('webgl') || tf.getBackend() !== 'webgl') {
			throw new Error('WebGL is required for face tracking.');
		}
		await tf.ready();
		const gpu = tf.backend().getGPGPUContext();
		gl = gpu.gl;
		if (gl.isContextLost()) throw contextError();
		gl.canvas.addEventListener('webglcontextlost', lost);
		guardFences(gpu);
		const [detectorModelUrl, landmarkModelUrl] = await Promise.all([
			model('detector', signal), model('landmarks', signal),
		]);
		signal.throwIfAborted();
		mesh = await loadFaceMesh(SupportedModels.MediaPipeFaceMesh, {
			runtime: 'tfjs', maxFaces: 1, refineLandmarks: false, detectorModelUrl, landmarkModelUrl,
		});
		signal.throwIfAborted();
		if (gl.isContextLost()) throw contextError();
		return {
			estimateFaces: video => mesh.estimateFaces(video, { flipHorizontal: false, staticImageMode: false }),
			reset: () => mesh.reset(),
			dispose,
		};
	} catch (error) {
		dispose();
		throw error;
	}
}
