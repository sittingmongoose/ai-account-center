import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { createProjection, defaults } from '../hologram/projection.js';

const duo = { ...defaults, mode: 'duo' };
const centered = { x: duo.eyeX, y: duo.eyeY, z: duo.eyeZ };
const portrait = { width: 667, height: 949, bufferWidth: 667, bufferHeight: 949 };

function eyeView(eye, pixelsPerMm) {
	const horizontal = Math.hypot(eye.x, eye.z);
	const distance = Math.hypot(horizontal, eye.y);
	return ({ x, y, z }) => {
		const along = (eye.x * x + eye.z * z) / horizontal;
		const depth = distance - (along * horizontal + y * eye.y) / distance;
		const scale = pixelsPerMm * distance / depth;
		return [
			scale * (eye.z * x - eye.x * z) / horizontal,
			scale * (horizontal * y - eye.y * along) / distance,
		];
	};
}

function deviation([x, y], [ax, ay], [bx, by]) {
	return Math.abs((x - ax) * (by - ay) - (y - ay) * (bx - ax)) / Math.hypot(bx - ax, by - ay);
}

function bufferPoint(point, pass, rows) {
	const { x, y, z } = point.clone().project(pass.camera);
	assert.ok(Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) <= 1 + 1e-10);
	return [pass.x + (1 + x) * pass.width / 2, rows - pass.y - (1 + y) * pass.height / 2];
}

function measure(config, eye, size) {
	const { widthMm, heightMm, angle, hinge, stripMm } = config;
	const { bufferWidth: columns, bufferHeight: rows } = size;
	const passes = createProjection().update({ ...size, config, eye });
	assert.equal(passes.length, 2);
	const sin = Math.sin(angle * Math.PI / 180), cos = Math.cos(angle * Math.PI / 180);
	const view = eyeView(eye, columns / widthMm);
	const crease = rows * hinge;
	const gap = rows * stripMm / heightMm;
	assert.equal(rows - passes[0].y, Math.round(crease - gap / 2));
	assert.equal(rows - passes[1].height, Math.round(crease + gap / 2));

	function display(x, row) {
		const mm = (crease - row) * heightMm / rows;
		return view({
			x: (x / columns - 0.5) * widthMm,
			y: mm > 0 ? mm * sin : 0,
			z: mm > 0 ? mm * cos : -mm,
		});
	}

	const errors = { buffer: 0, eye: 0, sampled: 0, flat: 0 };
	const pivot = eye.y * 0.045;
	for (const [left, right, depth] of [[-0.27, -0.27, 0], [0.27, 0.27, 0], [-0.26, 0.18, 5], [0.21, -0.24, 1]]) {
		const a = new Vector3(left * widthMm, pivot + 15, eye.z * 0.045 - depth);
		const b = new Vector3(right * widthMm, 0, eye.z * 0.045 + depth);
		const top = view(a), bottom = view(b);
		const rawTop = bufferPoint(a, passes[0], rows), rawBottom = bufferPoint(b, passes[1], rows);
		let upper = 0, lower = 0, hidden = 0;
		for (let i = 0; i <= 128; i++) {
			const point = a.clone().lerp(b, i / 128);
			const above = point.y * eye.z > point.z * eye.y;
			const normal = above ? p => sin * p.z - cos * p.y : p => p.y;
			const t = normal(eye) / (normal(eye) - normal(point));
			const hit = point.clone().sub(eye).multiplyScalar(t).add(eye);
			const mm = above ? hit.y / sin : -hit.z;
			if (Math.abs(mm) < stripMm / 2) {
				assert.ok(point.clone().project(passes[0].camera).y <= -1 + 1e-10);
				assert.ok(point.clone().project(passes[1].camera).y >= 1 - 1e-10);
				hidden++;
				continue;
			}
			if (above) upper++;
			else lower++;
			const [x, row] = bufferPoint(point, passes[above ? 0 : 1], rows);
			const expectedX = columns * (hit.x / widthMm + 0.5);
			const expectedRow = crease - rows * mm / heightMm;
			assert.ok(Math.abs(x - expectedX) < 1e-8);
			errors.buffer = Math.max(errors.buffer, Math.abs(row - expectedRow));
			errors.eye = Math.max(errors.eye, deviation(display(x, row), top, bottom));
			const pixel = display(Math.floor(x) + 0.5, Math.floor(row) + 0.5);
			errors.sampled = Math.max(errors.sampled, deviation(pixel, top, bottom));
			errors.flat = Math.max(errors.flat, deviation([x, row], rawTop, rawBottom));
		}
		assert.ok(upper >= 10 && lower >= 10);
		assert.equal(hidden > 0, stripMm > 0);
	}
	return errors;
}

test('a fold on a drawing-buffer boundary preserves straight lines to numerical precision', t => {
	const size = { width: 540, height: 768, bufferWidth: 1080, bufferHeight: 1536 };
	const errors = measure(duo, centered, size);
	t.diagnostic(JSON.stringify(errors));
	assert.ok(errors.flat > 5);
	assert.ok(errors.buffer < 1e-8);
	assert.ok(errors.eye < 1e-8);
	assert.ok(errors.sampled < Math.SQRT1_2);
});

test('flattening the default Duo bends a straight line that is straight at the eye', t => {
	const errors = measure(duo, centered, portrait);
	t.diagnostic(JSON.stringify(errors));
	assert.ok(errors.flat > 5);
	assert.ok(errors.buffer <= 0.5 + 1e-8);
	assert.ok(errors.eye < 0.5);
	assert.ok(errors.sampled < 1.25);
});

test('straight lines meet through the physical fold across the calibrated eye and display range', t => {
	const worst = { buffer: 0, eye: 0, sampled: 0 };
	const eyes = [centered];
	for (const x of [-70, 70]) for (const y of [180, 380]) for (const z of [240, 490]) eyes.push({ x, y, z });
	const screens = [
		[duo, portrait],
		[{ ...duo, widthMm: 80, heightMm: 95, hinge: 0.4, stripMm: 6 },
			{ width: 512.5, height: 608.5, bufferWidth: 1025, bufferHeight: 1217 }],
		[{ ...duo, widthMm: 190, heightMm: 220, hinge: 0.6, stripMm: 3.7 },
			{ width: 800, height: 926, bufferWidth: 1400, bufferHeight: 1621 }],
		[{ ...duo, hinge: 0.437 }, { width: 626.5, height: 889.25, bufferWidth: 1097, bufferHeight: 1557 }],
	];
	for (const [display, size] of screens) {
		for (const angle of [90, 95, 100, 105, 110, 115, 120, 125, 130, 135, 140, 145, 150, 170]) {
			for (const eye of eyes) {
				const config = { ...display, angle };
				const errors = measure(config, eye, size);
				for (const key of Object.keys(worst)) worst[key] = Math.max(worst[key], errors[key]);
				assert.ok(errors.buffer <= 0.5 + 1e-8 && errors.eye < 0.6 && errors.sampled < 1.25,
					JSON.stringify({ config, eye, size, errors }));
			}
		}
	}
	t.diagnostic(JSON.stringify(worst));
});
