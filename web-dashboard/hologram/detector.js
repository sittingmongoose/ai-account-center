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

function compileOnly(on) {
	tf.env().set('ENGINE_COMPILE_ONLY', on);
	tf.env().set('WEBGL_CPU_FORWARD', on);
}

async function buildPrograms(mesh, gpu, signal, onProgress, { videoWidth, videoHeight }) {
	const { gl, pollFence, parallelCompilationExtension: parallel } = gpu;
	const backend = tf.backend();
	let built = 0;
	async function finishPrograms() {
		const programs = Object.values(backend.binaryCache);
		while (built < programs.length && !signal.aborted) {
			if (parallel && !gl.getProgramParameter(programs[built].webGLProgram, parallel.COMPLETION_STATUS_KHR)) {
				await tf.nextFrame();
			} else {
				built++;
				onProgress();
			}
		}
	}
	gpu.pollFence = async fence => {
		await finishPrograms();
		return pollFence(fence);
	};
	tf.engine().startScope();
	compileOnly(true);
	try {
		const picture = tf.zeros([videoHeight, videoWidth, 3]);
		await mesh.detector.detectFaces(picture, false);
		signal.throwIfAborted();
		await mesh.faceLandmark({ xCenter: 0.5, yCenter: 0.5, width: 1, height: 1, rotation: 0 }, picture);
		signal.throwIfAborted();
	} finally {
		compileOnly(false);
		tf.engine().endScope();
		gpu.pollFence = pollFence;
	}
	await backend.checkCompileCompletionAsync();
	backend.getUniformLocations();
}

export async function createDetector(signal, onError, onProgress, camera) {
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
		await buildPrograms(mesh, gpu, signal, onProgress, camera);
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
