import { PerspectiveCamera, Raycaster, Vector2, Vector3 } from 'three';
import { defaultEye, defaults } from './eye.js';

export { defaultEye, defaults };
export const floorLayer = 1;

const center = new Vector3(0, 21, 26);
const model = { halfWidth: 40, height: 45, back: 4, front: 48 };
const modelCorners = [];
for (const x of [-model.halfWidth, model.halfWidth]) {
	for (const y of [0, model.height]) {
		for (const z of [model.back, model.front]) modelCorners.push(new Vector3(x, y, z));
	}
}
const near = 5;
const far = 3000;
const sceneClearance = 70;

function validDimensions(widthMm, heightMm) {
	return [widthMm, heightMm].every(v => Number.isFinite(v) && v >= 1 && v <= 10000);
}

export function fitScale(config = defaults) {
	const { widthMm, heightMm, angle } = { ...defaults, ...config };
	if (!validDimensions(widthMm, heightMm)) return 0;
	const lateral = 70, lowest = 180, closest = 240, farthest = 490;
	const tilt = (Math.min(180, Math.max(150, angle)) - 90) * Math.PI / 180;
	const sin = Math.sin(tilt), cos = Math.cos(tilt);
	const usable = 0.96;
	const halfWidth = widthMm * 0.5 * usable;
	const panelLength = heightMm * 0.4 * usable;
	const depthRatio = (model.height * sin + model.front * cos) / (lowest * sin + closest * cos);
	const horizontal = halfWidth / (model.halfWidth + (lateral + halfWidth) * depthRatio);
	const top = panelLength * (lowest * sin + farthest * cos)
		/ (model.height * farthest - model.back * lowest + panelLength * (model.height * sin + model.back * cos));
	return Math.min(1, horizontal, top, panelLength / model.front);
}

const profiles = {
	skyline: [37.2, 42, 32, 39],
	columns: [30, 31, 32, 38],
	ring: [39.4, 9.5, 43, 52],
	deck: [36, 33, 30, 39],
	beams: [36, 4, 43, 47],
	stack: [38, 35, 32, 41],
	ribbon: [38, 40, 30, 38],
	map: [36, 4, 45, 52],
	city: [36, 14, 44, 52],
	day: [35, 12, 44, 49],
	dial: [35, 11, 41, 60],
};

export function coastInset(config, model, angle = 0, spread = 0, detail = 0) {
	if (config.mode !== 'duo' || model?.kind !== 'heat') return 0;
	const inset = model.heatView === 'dial' ? 13 : 7;
	const turn = Math.min(1, 2.25 * Math.abs(Math.sin(angle * .5)));
	return inset * (1 - Math.max(turn, spread, detail));
}

export function landscapeScale(config, model, viewport, spread = 0, detail = 0, inset = 0) {
	if (config.mode !== 'duo') return 1;
	const fit = fitScale(config);
	const profile = profiles[model?.heatView ?? model?.kind];
	if (!profile || !fit) return fit;
	const [width, height, depth, front] = profile;
	const { widthMm, heightMm, angle, hinge } = { ...defaults, ...config };
	const tilt = (Math.max(120, angle) - 90) * Math.PI / 180;
	const sin = Math.sin(tilt), cos = Math.cos(tilt);
	const nearLimit = Math.min(height / 180, (height * sin + depth * cos) / (180 * sin + 240 * cos));
	const half = widthMm * .48;
	const across = half / (width + (70 + half) * nearLimit);
	const bottom = viewport?.bottom / viewport?.height || 1;
	const floor = heightMm * Math.max(.02, Math.min(.44, bottom - hinge - .018)) / (front - inset);
	const top = heightMm * Math.min(.44, hinge) * .96;
	const upper = top * (180 * sin + 490 * cos) / (42 * 490 - 6 * 180 + top * (42 * sin + 6 * cos));
	const overview = Math.min(1.36, across, floor, upper);
	const base = Math.min(fit, floor);
	return base + Math.max(0, overview - base) * (1 - Math.max(spread, detail));
}

function preview(camera, eye, aspect, corner) {
	camera.position.copy(eye).sub(center).multiplyScalar(0.5).clampLength(120, 300).add(center);
	camera.lookAt(center);
	camera.updateMatrixWorld();
	camera.aspect = aspect;
	const distance = camera.position.distanceTo(center);
	const height = Math.max(82, 108 / aspect);
	const framing = Math.max(0.95, Math.min(1.1, distance / 200));
	let slope = height * framing / (2 * distance);
	for (const point of modelCorners) {
		corner.copy(point).applyMatrix4(camera.matrixWorldInverse);
		const extent = Math.max(Math.abs(corner.x) / aspect, Math.abs(corner.y));
		slope = Math.max(slope, extent * 1.1 / -corner.z);
	}
	camera.fov = 360 / Math.PI * Math.atan(slope);
	camera.updateProjectionMatrix();
}

const portraits = {
	columns: [-0.038, 0.258, 15], ring: [0, .378, 11], skyline: [0.137, 0.224, 19],
	deck: [-0.063, 0.258, 13], heat: [-0.33, 0.82, 10],
	map: [0, .73, 15], day: [0, .111, 12.8], dial: [0, .053, 11.5], city:[-.063,.83,11],
	stack: [0.22, 0.36, 16], beams: [-0.03, 0.95, 3], ribbon: [-0.29, 0.46, 15],
};

function portrait(camera, eye, scratch, framing, width, height) {
	const { kind, points, top, bottom } = framing;
	const unpack = framing.spread || 0;
	const [originalYaw, originalPitch, originalLevel] = portraits[framing.heatView] ?? portraits[kind];
	const detail = framing.detail || 0;
	const yaw = originalYaw * (1 - unpack) * (1 - detail);
	const pitch = (originalPitch * (1 - unpack) + 0.24 * unpack) * (1-detail) + (framing.inspection?.pitch || 0)*detail;
	const level = (originalLevel * (1 - unpack) + 21 * unpack) * (1-detail) + (framing.inspection?.level || 0)*detail;
	const azimuth = yaw + Math.atan2(eye.x, eye.z - 26) * 2.3;
	const shore = framing.heatView === 'day' || framing.heatView === 'dial';
	const close = shore ? (1-detail)*(1-unpack)*(1-(framing.turn||0)) : 0;
	const tilt = Math.max(.2-.115*detail-.17*close, Math.min(1.24, pitch + Math.atan2(eye.y, eye.z) - Math.atan2(defaults.eyeY, defaults.eyeZ)));
	const radius = kind === 'ring' ? 72+82*unpack : 154 - (framing.heatView === 'dial' ? 102 : 93) * close;
	camera.position.set(
		radius * Math.cos(tilt) * Math.sin(azimuth),
		level + radius * Math.sin(tilt),
		26 + radius * Math.cos(tilt) * Math.cos(azimuth),
	);
	camera.lookAt(0, level, 26);
	camera.updateMatrixWorld();
	let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
	for (const point of points) {
		scratch.copy(point).applyMatrix4(camera.matrixWorldInverse);
		const x = scratch.x / -scratch.z, y = scratch.y / -scratch.z;
		minX = Math.min(minX, x);
		maxX = Math.max(maxX, x);
		minY = Math.min(minY, y);
		maxY = Math.max(maxY, y);
	}
	if (framing.heatView === 'dial') {
		const { x, z } = camera.position;
		const q = 9 / Math.hypot(x, z - 56.9);
		for (const side of [-q, q]) {
			scratch.set((z - 56.9) * side, .16, 56.9 - x * side).applyMatrix4(camera.matrixWorldInverse);
			minX = Math.min(minX, scratch.x / -scratch.z);
			maxX = Math.max(maxX, scratch.x / -scratch.z);
			minY = Math.min(minY, scratch.y / -scratch.z);
		}
	}
	const blend = Math.max(unpack, framing.turn || 0);
	if (blend > 0) {
		let left = Infinity, right = -Infinity, bottomEdge = Infinity, topEdge = -Infinity;
		for (const point of modelCorners) {
			scratch.copy(point).applyMatrix4(camera.matrixWorldInverse);
			const x = scratch.x / -scratch.z, y = scratch.y / -scratch.z;
			left = Math.min(left, x);
			right = Math.max(right, x);
			bottomEdge = Math.min(bottomEdge, y);
			topEdge = Math.max(topEdge, y);
		}
		minX += (left - minX) * blend;
		maxX += (right - maxX) * blend;
		minY += (bottomEdge - minY) * blend;
		maxY += (topEdge - maxY) * blend;
	}
	const px = Math.min(width * (.888+.092*close) / (maxX - minX), (bottom - top) * (.865+.089*close) / (maxY - minY));
	const left = (minX + maxX) / 2 * (1-detail) - width / (2 * px);
	const upper = (minY + maxY) / 2 * (1-detail) + (top + bottom) / (2 * px);
	camera.projectionMatrix.makePerspective(
		left * near, (left + width / px) * near,
		upper * near, (upper - height / px) * near, near, far,
	);
	camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
}

function panel(camera, eye, rotation, widthMm, bottom, top) {
	const cosine = Math.cos(rotation);
	const sine = Math.sin(rotation);
	const vertical = eye.y * cosine + eye.z * sine;
	const distance = eye.z * cosine - eye.y * sine;
	if (distance <= sceneClearance) return false;
	camera.position.copy(eye);
	camera.rotation.set(rotation, 0, 0);
	camera.updateMatrixWorld();
	const scale = near / distance;
	camera.projectionMatrix.makePerspective(
		(-widthMm / 2 - eye.x) * scale,
		(widthMm / 2 - eye.x) * scale,
		(top - vertical) * scale,
		(bottom - vertical) * scale,
		near, far,
	);
	camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
	return true;
}

function visible(hit) {
	for (let node = hit.object; node; node = node.parent) {
		if (!node.visible) return false;
	}
	const material = hit.object.material;
	return (Array.isArray(material) ? material[hit.face?.materialIndex] : material)?.visible !== false;
}

export function createProjection() {
	const upper = new PerspectiveCamera(45, 1, near, far);
	const lower = new PerspectiveCamera(45, 1, near, far);
	lower.layers.enable(floorLayer);
	const raycaster = new Raycaster();
	const pointer = new Vector2();
	const scratch = new Vector3();
	let passes = [];
	let cssWidth, cssHeight, rows;

	function update({ width, height, bufferWidth, bufferHeight, config = {}, eye, framing } = {}) {
		passes = [];
		if (!config || typeof config !== 'object') return passes;
		if (eye === undefined) eye = defaultEye(config);
		if (!(width > 0 && height > 0 && Number.isFinite(width) && Number.isFinite(height)
			&& width / height > 0 && Number.isFinite(width / height)
			&& Number.isSafeInteger(bufferWidth) && bufferWidth > 0
			&& Number.isSafeInteger(bufferHeight) && bufferHeight > 0)) return passes;
		if (!eye || !(eye.y > sceneClearance && eye.z > sceneClearance)
			|| ![eye.x, eye.y, eye.z].every(v => Number.isFinite(v) && Math.abs(v) <= 1500)) return passes;

		cssWidth = width;
		cssHeight = height;
		rows = bufferHeight;
		const { mode, widthMm, heightMm, angle, hinge, stripMm } = { ...defaults, ...config };
		if (mode === 'flat') {
			upper.layers.enable(floorLayer);
			if (framing?.points?.length && portraits[framing.kind] && framing.bottom - framing.top > 24) {
				portrait(upper, eye, scratch, framing, width, height);
			} else preview(upper, eye, width / height, scratch);
			passes.push({ camera: upper, x: 0, y: 0, width: bufferWidth, height: rows });
			return passes;
		}
		upper.layers.disable(floorLayer);
		if (mode !== 'duo' || !validDimensions(widthMm, heightMm)
			|| ![angle, hinge, stripMm].every(Number.isFinite)
			|| angle <= 0 || angle > 180 || hinge <= 0 || hinge >= 1 || stripMm < 0) return passes;

		const halfGap = stripMm / 2;
		const upperMm = heightMm * hinge;
		const lowerMm = heightMm - upperMm;
		if (Math.min(upperMm, lowerMm) <= halfGap) return passes;
		const topRows = Math.round(rows * (hinge - halfGap / heightMm));
		const floorRows = rows - Math.round(rows * (hinge + halfGap / heightMm));
		if (topRows < 1 || floorRows < 1) return passes;
		if (!panel(upper, eye, (90 - angle) * Math.PI / 180, widthMm, halfGap, upperMm)
			|| !panel(lower, eye, -Math.PI / 2, widthMm, -lowerMm, -halfGap)) return passes;
		passes.push(
			{ camera: upper, x: 0, y: rows - topRows, width: bufferWidth, height: topRows },
			{ camera: lower, x: 0, y: 0, width: bufferWidth, height: floorRows },
		);
		return passes;
	}

	function aim(x, y) {
		if (!Number.isFinite(x) || !Number.isFinite(y)
			|| x < 0 || x >= cssWidth || y < 0 || y >= cssHeight) return null;
		const row = y / cssHeight * rows;
		const pass = passes.find(p => row >= rows - p.y - p.height && row < rows - p.y);
		if (!pass) return null;
		const { camera } = pass;
		pointer.set(2 * x / cssWidth - 1, 2 * (rows - row - pass.y) / pass.height - 1);
		raycaster.setFromCamera(pointer, camera);
		const depth = raycaster.ray.direction.dot(camera.getWorldDirection(scratch));
		raycaster.near = near / depth;
		raycaster.far = far / depth;
		return raycaster.ray;
	}

	function pick(x, y, objects) {
		if (!objects?.length || !aim(x, y)) return null;
		for (const object of objects) object.updateWorldMatrix(true, true);
		const hits = raycaster.intersectObjects(objects, true);
		return hits.find(hit => hit.object.userData.overlay && visible(hit))
			?? hits.find(visible) ?? null;
	}

	function cursor(x, y, anchor) {
		const ray = aim(x, y);
		if (!ray) return null;
		const normal = scratch.subVectors(anchor, ray.origin);
		const along = normal.dot(ray.direction);
		if (along <= 0) return null;
		return ray.at(normal.lengthSq() / along, new Vector3());
	}

	return { update, pick, cursor };
}
