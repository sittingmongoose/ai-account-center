import { Euler, MathUtils, Matrix4, PerspectiveCamera, Raycaster, Vector2, Vector3 } from 'three';
import { defaultEye, defaults, displayWindow, foldedTravel, manualBounds, nearWindowDepth, seatBounds, viewerTravel } from './eye.js';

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
	const lateral = manualBounds.x[1], lowest = manualBounds.y[0], [closest, farthest] = manualBounds.z;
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

export function modelSetback(config) {
  if (config?.mode !== 'duo' || !config.midGlass) return 0;
  const angle = Math.min(150, Math.max(90, config.angle ?? defaults.angle));
  return center.z + center.y * Math.tan((angle - 90) * Math.PI / 180);
}

function paneBend(config, angle) {
	const radius = config.auto && angle >= 90 && angle <= 150 && config.bendRadius > 0 && config.bendRadius <= 12
		? config.bendRadius : 0;
	const beta = (180 - angle) * Math.PI / 360;
	return { radius, beta, extension: radius ? radius * (Math.tan(beta) - beta) : 0 };
}

export function setbackScale(config, viewport, scale, setback) {
	if (!(setback > 0)) return scale;
	const { heightMm, angle, hinge } = { ...defaults, ...config };
	const tilt = (angle - 90) * Math.PI / 180;
	const y = config.seat?.y ?? config.eyeY ?? defaults.eyeY;
	const z = config.seat?.z ?? config.eyeZ ?? defaults.eyeZ;
	const header = viewport?.top / viewport?.height || 0;
	const reach = heightMm * (hinge - header) + paneBend(config, angle).extension;
	const rise = (y - reach * Math.cos(tilt)) / (reach * (y * Math.sin(tilt) + z * Math.cos(tilt)));
	return reach > 0 && rise > 0 && Number.isFinite(rise) ? scale / (1 + scale * setback * rise) : scale;
}

const profiles = {
	skyline: [37.2, 42, 32, 39],
	columns: [30, 31, 32, 38],
	ring: [39.4, 9.5, 43, 52],
	deck: [36, 33, 30, 39],
	beams: [36, 4, 43, 50.7],
	stack: [38, 35, 32, 41],
	ribbon: [38, 40, 30, 38],
	map: [36, 4, 45, 52],
	city: [36, 14, 44, 52],
	day: [35, 12, 44, 49],
	dial: [35, 11, 41, 60],
};

export function coastInset(config, model, angle = 0, spread = 0, detail = 0) {
	if (config.mode !== 'duo') return 0;
	if (config.tabletop && model?.kind === 'ribbon') return 7.2 * (1 - Math.max(spread, detail));
	if (config.tabletop && model?.kind === 'skyline') return 16.52 * (1 - Math.max(spread, detail));
	if (model?.kind !== 'heat') return 0;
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
	const scale = base + Math.max(0, overview - base) * (1 - Math.max(spread, detail));
	if (config.tabletop && model.kind==='deck') {
		const near = Math.max(150, (config.seat?.y ?? config.eyeY ?? defaults.eyeY)-24);
		const range = Math.max(120, (config.seat?.z ?? config.eyeZ ?? defaults.eyeZ)-24);
		const view = (angle-90)*Math.PI/180;
		const depth = Math.min(42/near,(42*Math.sin(view)+42*Math.cos(view))/(near*Math.sin(view)+range*Math.cos(view)));
		return Math.min(scale, half / (35.6+(115+half)*depth));
	}
	if (!config.tabletop || model.kind !== 'columns' && model.kind !== 'ribbon') return scale;
	const y = Math.max(seatBounds.y[0], (config.seat?.y ?? config.eyeY ?? defaults.eyeY) - foldedTravel.y);
	if (model.kind === 'ribbon') {
		const header = viewport?.top / viewport?.height || 0;
		const ceiling = Math.max(1, heightMm * (hinge - header) - 1.5);
		const base = Math.max(1, heightMm * (bottom - hinge) - 1);
		const tilt = (angle - 90)*Math.PI/180;
		const s = Math.sin(tilt), c = Math.cos(tilt);
		const topFit = (height, range) => ceiling * (height*s + range*c)
			/ (35.4*(range+ceiling*s) + (18+inset)*(height-ceiling*c));
		return Math.min(scale, half / (42.75 + (115 + half) * 34.6 / y), topFit(150,120),
			topFit(150,680), topFit(680,120), topFit(680,680), base / 50);
	}
	const z = config.seat?.z ?? config.eyeZ ?? defaults.eyeZ;
	const rise = 11.48 * MathUtils.clamp((y - 100) / 120, 0, 1);
	const heightLimit = 36.9 + rise + 9 * (1 - MathUtils.smoothstep(y / z, .15, .66));
	return Math.min(scale, half / (30.4 + (115 + half) * heightLimit / y));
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
	return distance;
}

const portraits = {
	columns: [-0.038, 0.258, 15], ring: [0, .378, 11], skyline: [0.137, 0.224, 19],
	deck: [-0.063, 0.258, 13], heat: [-0.33, 0.82, 10],
	map: [0, .73, 15], day: [0, .111, 12.8], dial: [0, .053, 11.5], city:[-.063,.83,11],
	stack: [0.22, 0.36, 16], beams: [-0.03, 0.95, 3], ribbon: [-0.29, 0.46, 15],
};

class PortraitBounds {
	matrix = new Matrix4();
	coordinates = new Float64Array(0);
	count = 0;

	samePoints(points) {
		if (this.count !== points.length) return false;
		const data = this.coordinates;
		for (let i = 0, j = 0; i < points.length; i++, j += 3) {
			const p = points[i];
			if (data[j] !== p.x || data[j + 1] !== p.y || data[j + 2] !== p.z) return false;
		}
		return true;
	}

	measure(matrix, points, scratch) {
		if (this.matrix.equals(matrix) && this.samePoints(points)) return;
		this.matrix.copy(matrix);
		let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
		this.count = points.length;
		if (this.coordinates.length < points.length * 3) this.coordinates = new Float64Array(points.length * 3);
		for (let i = 0; i < points.length; i++) {
			const point = points[i];
			this.coordinates[i * 3] = point.x;
			this.coordinates[i * 3 + 1] = point.y;
			this.coordinates[i * 3 + 2] = point.z;
			const local = scratch.copy(point).applyMatrix4(matrix);
			const x = local.x / -local.z, y = local.y / -local.z;
			minX = Math.min(minX, x);
			maxX = Math.max(maxX, x);
			minY = Math.min(minY, y);
			maxY = Math.max(maxY, y);
		}
		this.minX = minX;
		this.maxX = maxX;
		this.minY = minY;
		this.maxY = maxY;
	}
}

function portrait(camera, eye, scratch, framing, width, height, seat, viewingDistance, bounds) {
	const { kind, points, top, bottom } = framing;
	const unpack = framing.spread || 0;
	const [originalYaw, originalPitch, originalLevel] = portraits[framing.heatView] ?? portraits[kind];
	const detail = framing.detail || 0;
	const yaw = originalYaw * (1 - unpack) * (1 - detail);
	const overview = viewingDistance ? Math.max(originalPitch, Math.atan2(eye.y - originalLevel, viewingDistance - center.z)) : originalPitch;
	const pitch = (overview * (1 - unpack) + 0.24 * unpack) * (1-detail) + (framing.inspection?.windowFrame?.pitch ?? framing.inspection?.pitch ?? 0)*detail;
	const level = (originalLevel * (1 - unpack) + 21 * unpack) * (1-detail) + (framing.inspection?.level || 0)*detail;
	const azimuth = yaw + Math.atan2(eye.x, eye.z - 26) * 2.3;
	const shore = framing.heatView === 'day' || framing.heatView === 'dial';
	const close = shore ? (1-detail)*(1-unpack)*(1-(framing.turn||0)) : 0;
	const tilt = Math.max(.2-.115*detail-.17*close, Math.min(1.24, pitch + Math.atan2(eye.y, eye.z) - Math.atan2(defaults.eyeY, defaults.eyeZ)));
	const radius = kind === 'ring' ? 72+82*unpack : 154 - (framing.heatView === 'dial' ? 102 : 93) * close;
	if (seat) {
		const base = Math.max(.2-.115*detail-.17*close, Math.min(1.24, pitch));
		seat.set(radius*Math.cos(base)*Math.sin(yaw), level+radius*Math.sin(base), 26+radius*Math.cos(base)*Math.cos(yaw));
	}
	camera.position.set(
		radius * Math.cos(tilt) * Math.sin(azimuth),
		level + radius * Math.sin(tilt),
		26 + radius * Math.cos(tilt) * Math.cos(azimuth),
	);
	camera.lookAt(0, level, 26);
	camera.updateMatrixWorld();
	bounds.measure(camera.matrixWorldInverse, points, scratch);
	let { minX, maxX, minY, maxY } = bounds;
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
	const chartWidth = width * (.888 + .092 * close);
	const chartHeight = (bottom - top) * (.865 + .089 * close);
	let px = Math.min(chartWidth / (maxX - minX), chartHeight / (maxY - minY));
	if (framing.airspace && detail < 1 && unpack < 1) {
		const { rotation, overflight, scale, lift } = framing.airspace;
		const c = Math.cos(rotation) * scale, s = Math.sin(rotation) * scale;
		const radius = overflight.radius * scale;
		let left = Infinity, right = -Infinity, low = Infinity, high = -Infinity;
		for (const p of overflight.path) {
			scratch.set(c * p.x + s * p.z, scale * p.y + lift, 26 + c * p.z - s * p.x).applyMatrix4(camera.matrixWorldInverse);
			left = Math.min(left, (scratch.x - radius) / -scratch.z);
			right = Math.max(right, (scratch.x + radius) / -scratch.z);
			low = Math.min(low, (scratch.y - radius) / -scratch.z);
			high = Math.max(high, (scratch.y + radius) / -scratch.z);
		}
		const room = (1 - MathUtils.smootherstep(detail, 0, 1)) * (1 - unpack);
		const dx = (right - left) * .5 * (1 - .888 / .96);
		const dy = (high - low) * .5 * (1 - .865 / .96);
		minX += Math.min(0, left + dx - minX) * room;
		maxX += Math.max(0, right - dx - maxX) * room;
		minY += Math.min(0, low + dy - minY) * room;
		maxY += Math.max(0, high - dy - maxY) * room;
		const full = Math.min(chartWidth / (maxX - minX), chartHeight / (maxY - minY));
		framing.airspace.captionScale = px / full;
		px = full;
	}
	const left = (minX + maxX) / 2 * (1-detail) - width / (2 * px);
	const upper = (minY + maxY) / 2 * (1-detail) + (top + bottom) / (2 * px);
	camera.projectionMatrix.makePerspective(
		left * near, (left + width / px) * near,
		upper * near, (upper - height / px) * near, near, far,
	);
	camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
	return radius;
}

const cornerTurn = MathUtils.degToRad(9), even = .04;
const upright = new Vector3(0, 1, 0), way = new Vector3();
const box = { middle: new Vector3(), edges: Array.from({ length: 3 }, () => ({ turned: new Vector3(), straight: new Vector3() })) };
const easement = (value, within) => Math.max(0, within - Math.abs(value)) ** 2 / (2 * within || 1);
const larger = (a, b) => Math.max(a, b) + easement(a - b, even * b) / 2;

function boxAround(corners, swing = 0) {
	box.middle.addVectors(corners[0], corners[7]).multiplyScalar(.5);
	box.edges.forEach(({ turned, straight }, i) => {
		turned.subVectors(corners[1 << i], corners[0]).multiplyScalar(.5);
		straight.copy(turned).applyAxisAngle(upright, -swing);
	});
	return box;
}

function outline({ edges }, x, y, z) {
	way.set(x, y, z);
	const level = cornerTurn * Math.hypot(x, z);
	return edges.reduce((reach, { turned, straight }) => {
		const within = level * Math.hypot(turned.x, turned.z), side = turned.dot(way);
		return reach + Math.abs(side) + easement(side, within) - easement(straight.dot(way), within);
	}, 0);
}

function windowView(pass, eye, width, height, distance, shift, neutralDepth, framing, pixels) {
	const { camera, seat } = pass;
	const p = camera.projectionMatrix.elements;
	let units = Math.max(2 * distance / (p[0] * width), 2 * distance / (p[5] * height));
	const centreX = distance * p[8] / p[0], centreY = distance * p[9] / p[5];
	const nearSeat = nearWindowDepth(neutralDepth);
	shift.set(centreX,centreY,-distance).applyQuaternion(camera.quaternion);
	camera.position.add(shift);
	const frame = framing?.inspection?.windowFrame;
	if (frame && framing.detail && framing.bottom - framing.top > 24) {
		const { top, bottom, detail } = framing;
		const centreY = height * (.5 - (bottom + top) * .5 / pixels);
		const horizontal = .44 * width, vertical = .44 * height * (bottom - top) / pixels;
		const m = camera.matrixWorldInverse.elements, subject = boxAround(frame.corners, frame.swing);
		const past = (right, up, toward) => outline(subject, m[0]*right + m[1]*up + m[2]*toward, m[4]*right + m[5]*up + m[6]*toward, m[8]*right + m[9]*up + m[10]*toward);
		const reach = (right, up, lean, travel) => Math.max(past(right, up, (lean + 1 + travel) / nearSeat), past(right, up, (lean - travel) / nearSeat));
		const side = way => reach(way / horizontal, 0, 0, viewerTravel.x / horizontal);
		const rise = way => reach(0, way / vertical, way * centreY / vertical, viewerTravel.y / vertical);
		const fit = larger(Math.max(side(1), side(-1)), Math.max(rise(1), rise(-1)));
		camera.position.lerp(frame.centre,detail);
		camera.position.add(shift.set(0,-centreY*fit*detail,0).applyQuaternion(camera.quaternion));
		units = MathUtils.lerp(units,fit,detail);
	}
	if (seat) seat.copy(camera.position).add(shift.set(0, 0, units * neutralDepth).applyQuaternion(camera.quaternion));
	camera.position.add(shift.copy(eye).multiplyScalar(units).applyQuaternion(camera.quaternion));
	camera.updateMatrixWorld();
	const scale = near / eye.z;
	camera.projectionMatrix.makePerspective(
		(-width / 2 - eye.x) * scale, (width / 2 - eye.x) * scale,
		(height / 2 - eye.y) * scale, (-height / 2 - eye.y) * scale, near, far,
	);
	camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
	pass.travelY = units * viewerTravel.y;
	pass.travelZ = units * viewerTravel.z;
	pass.approach = units * (neutralDepth - nearSeat);
	pass.seatDepth = units * neutralDepth;
}

export const marginInset = .1;
const windowInset = .065, foreshore = 7;

export function windowOpening({ widthMm, heightMm }) {
	const inset = windowInset * Math.min(widthMm, heightMm);
	const halfHeight = heightMm / 2 - inset;
	return { halfWidth: widthMm / 2 - inset, halfHeight };
}

function clearOpening(size, { top, bottom, detail = 0, spread = 0 }, rows) {
	const { halfWidth, halfHeight } = windowOpening(size);
	const strip = foreshore * (1 - Math.max(detail, spread));
	const ceiling = Math.min(halfHeight, size.heightMm * (.5 - top / rows));
	const sill = Math.max(strip - halfHeight, size.heightMm * (.5 - bottom / rows));
	return { halfWidth, halfHeight: (ceiling - sill) / 2, ceiling, sill };
}

const stageAspect = .59;
const subjectFill = .97;
const heroLead = 85;
const heroRow = 26;
const heroClimb = 1.15;
const foreground = .6;
export const tilts = { wide: .7, close: .54, unfolded: .24, steepest: 1.24 };
const stages = {
	skyline: { turn: .137, foot: 43, span: 76, height: 17 },
	beams: { turn: -.03, foot: 63.6, span: 85, height: 1.5 },
	heat: { turn: 0, foot: 59.6, span: 93, height: 12 },
	map: { turn: 0, foot: 54.5, span: 92, height: 12 },
	city: { turn: 0, foot: 54.5, span: 92, height: 12 },
	ring: { turn: 0, foot: 63.4, span: 134, height: 2 },
	deck: { turn: -.063, foot: 61, span: 89, height: 19 },
	columns: { turn: -.038, foot: 44.6, span: 80, height: 14.4, hero: 5 },
	stack: { turn: .22, foot: 51.4, span: 79, height: 10, hero: 24 },
	ribbon: { turn: -.25, foot: 53, span: 90, height: 16.8, hero: -12 },
};
const sideways = new Vector3(1, 0, 0);
const heading = new Euler(0, 0, 0, 'YXZ');
const toward = new Vector3();
const lifted = new Vector3();
const headroom = 7;
const easing = 2;

function subjectStage(out, corners, { tilt, fill = subjectFill, aside = 0, rise = .04, hero = 0, swing }, { halfWidth, halfHeight, sill }, distance) {
	const across = halfWidth * fill, upward = halfHeight * fill, cos = Math.cos(tilt), sin = Math.sin(tilt), subject = boxAround(corners, swing), { middle } = subject;
	const depth = middle.y * sin + middle.z * cos, height = middle.y * cos - middle.z * sin;
	let front = 0, units, wide, tall;
	const past = (x, y, slope) => outline(subject, x, y * cos + slope * sin, slope * cos - y * sin) + slope * (depth - front);
	const reach = (x, y, room, travel) => Math.max(past(x, y, (room - travel) / distance), past(x, y, (room + travel) / distance));
	for (let pass = 0; pass < 6; pass++) {
		wide = [1, -1].map(way => reach(way, 0, across, viewerTravel.x));
		tall = [1, -1].map(way => reach(0, way, upward, viewerTravel.y));
		units = larger((wide[0] + wide[1]) / across, (tall[0] + tall[1]) / upward) * .5;
		front = depth - units * heroLead;
	}
	out.tilt = tilt;
	out.hero = hero;
	out.units = units;
	out.centre.set(
		middle.x + (wide[0] - wide[1]) * .5 - units * halfWidth * aside,
		height + (tall[0] - tall[1]) * .5 - units * (sill + halfHeight * (1 + rise)),
		front,
	).applyAxisAngle(sideways, -tilt);
	return out;
}

function approachStage(out, { centre, tilt, units, hero }, amount) {
	out.turn *= 1 - amount;
	out.heroRise = heroClimb * Math.abs(hero - out.hero) * MathUtils.smoothstep(amount, 0, .4) * (1 - MathUtils.smoothstep(amount, .5, 1));
	out.hero = MathUtils.lerp(out.hero, hero, MathUtils.smoothstep(amount, .08, .68));
	out.tilt = MathUtils.lerp(out.tilt, tilt, amount);
	out.units = MathUtils.lerp(out.units, units, amount);
	out.centre.lerp(centre, amount);
}

function floorStage(out, { turn, foot, span, height, hero = 0 }, { halfWidth, halfHeight, sill }, distance) {
	out.turn = turn;
	out.hero = hero;
	out.heroRise = 0;
	out.tilt = tilts.wide;
	const units = span * .5 * Math.max(1 / halfWidth, stageAspect / halfHeight), middle = foreground * sill;
	const apron = distance * (middle - sill) / (distance * Math.sin(out.tilt) - sill * Math.cos(out.tilt));
	out.centre.set(0, -units * middle, 0).applyEuler(heading.set(-out.tilt, turn, 0));
	out.centre.z += foot - units * apron;
	toward.set(0, 0, 1).applyEuler(heading);
	const reach = units * distance + toward.dot(out.centre) - toward.y * height - toward.z * heroRow;
	out.units = reach / (distance - heroLead);
	out.centre.addScaledVector(toward, (units - out.units) * distance);
	return out;
}

function windowStage(out, inner, { kind, heatView, detail, spread, inspection }, opening, distance) {
	const set = stages[heatView] ?? stages[kind];
	floorStage(out, set, opening, distance);
	out.waterline = out.centre.x * Math.sin(out.turn) + out.centre.y * Math.tan(out.tilt) + out.centre.z * Math.cos(out.turn);
	if (spread) approachStage(out, subjectStage(inner, modelCorners, { tilt: tilts.unfolded }, opening, distance), spread);
	const frame = inspection?.windowFrame;
	if (detail && frame) approachStage(out, subjectStage(inner, frame.corners, frame, opening, distance), detail);
	return out;
}

function aboveLand(position, land) {
	const spare = position.y - land(position) - headroom;
	if (spare >= easing) return 0;
	return spare > -easing ? (easing - spare) ** 2 / (4 * easing) : -spare;
}

function windowCamera(pass, head, { widthMm, heightMm }, { centre, turn, tilt, units, hero, heroRise, waterline }, opening, neutralDepth, scratch, land) {
	const { camera, seat } = pass;
	camera.quaternion.setFromEuler(heading.set(-tilt, turn, 0));
	seat.copy(centre).add(scratch.set(0, 0, units * neutralDepth).applyQuaternion(camera.quaternion));
	camera.position.copy(centre).add(scratch.copy(head).multiplyScalar(units).applyQuaternion(camera.quaternion));
	const lift = land ? aboveLand(camera.position, land) : 0;
	camera.position.y += lift;
	const eye = lifted.set(0, Math.cos(tilt), Math.sin(tilt)).multiplyScalar(lift / units).add(head);
	camera.updateMatrixWorld();
	const scale = near / eye.z;
	camera.projectionMatrix.makePerspective(
		(-widthMm / 2 - eye.x) * scale, (widthMm / 2 - eye.x) * scale,
		(heightMm / 2 - eye.y) * scale, (-heightMm / 2 - eye.y) * scale, near, far,
	);
	camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
	pass.hero = hero;
	pass.heroRise = heroRise;
	pass.opening = opening;
	pass.safeTop = 2 * opening.ceiling / heightMm;
	pass.safeBottom = 2 * opening.sill / heightMm;
	pass.travelY = units * viewerTravel.y;
	pass.travelZ = units * viewerTravel.z;
	pass.approach = units * (neutralDepth - nearWindowDepth(neutralDepth));
	pass.seatDepth = units * neutralDepth;
	pass.halfWidthMm = widthMm / 2;
	pass.nearMm = -heightMm / 2;
	pass.farMm = heightMm / 2;
	pass.unitsPerMm = units;
	pass.glassDistance = units * eye.z;
	pass.shore = -centre.y / (units * Math.cos(tilt));
	pass.waterline = waterline;
}

function panel(camera, eye, unitsPerMm, rotation, widthMm, bottom, top) {
	const cosine = Math.cos(rotation);
	const sine = Math.sin(rotation);
	const vertical = eye.y * cosine + eye.z * sine;
	const distance = eye.z * cosine - eye.y * sine;
	if (distance <= sceneClearance) return false;
	camera.position.copy(eye).multiplyScalar(unitsPerMm);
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

function span(arc) {
	if (!arc) return 1;
	const sag = arc[0] * (1 - Math.cos(arc[1] / arc[0]));
	return 1 + (1 + Math.abs(arc[4])) * sag / (arc[6] - sag);
}

function bentEdge(arc, position, pointer) {
	const radius=arc[0], bend=arc[1], lateral=arc[5], distance=arc[6];
	const a = Math.max(0, bend - position) / radius;
	const height = radius * (1 - Math.cos(a));
	const flat = position + radius * (a - Math.sin(a));
	const change = height / (distance - height);
	const hinge = flat + change * (flat - lateral);
	if (pointer) {
		const length=arc[2], start=arc[3], focus=arc[4], sign=arc[7];
		pointer.x = (pointer.x + (pointer.x - focus) * change) / span(arc);
		pointer.y = sign * (2 * (hinge - start) / (length - start) - 1);
	}
	return hinge;
}

function bendPanel(values, radius, bend, length, eye, vertical, distance, sign) {
	values[0] = radius;
	values[1] = bend;
	values[2] = length;
	values[4] = eye;
	values[5] = vertical;
	values[6] = distance;
	values[7] = sign;
	values[3] = bentEdge(values, 0);
	return values;
}

function onGlass(pane, screen) {
	const arc=pane.arc;
	if (!arc) return;
	const radius=arc[0], bend=arc[1], length=arc[2], start=arc[3];
	const focus=arc[4], distance=arc[6], sign=arc[7];
	screen.x*=span(arc);
	let along=start+.5*(1+sign*screen.y)*(length-start);
	if (along<bend) {
		let low=0,high=bend;
		for(let i=0;i<24;i++) {
			const middle=(low+high)*.5;
			if (bentEdge(arc,middle)<along) low=middle;
			else high=middle;
		}
		along=(low+high)*.5;
		const height=radius*(1-Math.cos((bend-along)/radius));
		screen.x+=(focus-screen.x)*height/distance;
	}
	screen.y=sign*(2*along/length-1);
}

export function projectedPan(passes,source,screen) {
	let pane=passes[0];
	screen.copy(source).project(pane.camera);
	if (screen.y < -1 && passes[1]) {
		pane=passes[1];
		screen.copy(source).project(pane.camera);
	}
	onGlass(pane,screen);
	return Number.isFinite(screen.x) ? MathUtils.clamp(screen.x,-1,1) : 0;
}

export function createProjection() {
	const upper = new PerspectiveCamera(45, 1, near, far);
	const lower = new PerspectiveCamera(45, 1, near, far);
	lower.layers.enable(floorLayer);
	const raycaster = new Raycaster();
	const pointer = new Vector2();
	const scratch = new Vector3();
	const bounds = new PortraitBounds();
	const neutral = new Vector3();
	const stage = { centre: new Vector3(), turn: 0, tilt: 0, hero: 0, units: 1 };
	const inner = { centre: new Vector3(), tilt: 0, units: 1 };
	const studio = defaultEye();
	const plate = new Float64Array(8), base = new Float64Array(8);
	let passes = [];
	let cssWidth, cssHeight, rows, frameDistance;

	function update({ width, height, bufferWidth, bufferHeight, config = {}, eye, framing } = {}) {
		passes = [];
		if (!config || typeof config !== 'object') return passes;
		if (eye === undefined) eye = defaultEye(config);
		if (!(width > 0 && height > 0 && Number.isFinite(width) && Number.isFinite(height)
			&& width / height > 0 && Number.isFinite(width / height)
			&& Number.isSafeInteger(bufferWidth) && bufferWidth > 0
			&& Number.isSafeInteger(bufferHeight) && bufferHeight > 0)) return passes;
		const calibrated = displayWindow(config);
		if (!eye || !((calibrated || eye.y > sceneClearance) && eye.z > sceneClearance)
			|| ![eye.x, eye.y, eye.z].every(v => Number.isFinite(v) && Math.abs(v) <= 1500)) return passes;

		cssWidth = width;
		cssHeight = height;
		rows = bufferHeight;
		const { mode, widthMm, heightMm, angle, hinge, stripMm } = { ...defaults, ...config };
		if (mode === 'flat') {
			if (calibrated && !validDimensions(widthMm, heightMm)) return passes;
			upper.layers.enable(floorLayer);
			const seat = calibrated || framing?.kind === 'beams' || framing?.kind === 'ribbon' ? neutral : undefined;
			const viewingDistance = calibrated ? config.eyeZ ?? defaults.eyeZ : undefined;
			const framed = framing?.points?.length && portraits[framing.kind] && framing.bottom - framing.top > 24;
			const pass = { camera: upper, x: 0, y: 0, width: bufferWidth, height: rows, seat,
				safeTop: framed ? 1 - 2 * framing.top / height : 1,
				safeBottom: framed ? 1 - 2 * framing.bottom / height : -1 };
			passes.push(pass);
			if (framed && calibrated && config.tabletop) {
				const size = { widthMm, heightMm }, opening = clearOpening(size, framing, height);
				windowCamera(pass, eye, size, windowStage(stage, inner, framing, opening, viewingDistance), opening, viewingDistance, scratch, framing.land);
				if (framing.airspace) framing.airspace.captionScale = 1;
				return passes;
			}
			const view = calibrated ? studio : eye;
			let distance;
			if (framed) {
				distance = portrait(upper, view, scratch, framing, width, height, seat, viewingDistance, bounds);
			} else {
				distance = preview(upper, view, width / height, scratch);
				seat?.copy(studio).sub(center).multiplyScalar(.5).clampLength(120,300).add(center);
			}
			if (calibrated) windowView(pass, eye, widthMm, heightMm, distance, scratch, viewingDistance, framing, height);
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
		const rotation = (90 - angle) * Math.PI / 180;
		const { radius, beta, extension } = paneBend(config, angle);
		const start = halfGap + extension;
		const top = upperMm + extension;
		const floor = lowerMm + extension;
		const bend = radius * beta - halfGap;
		let wallArc, floorArc;
		if (bend > 0 && Math.min(upperMm, lowerMm) > radius * beta) {
			const horizontal = 2 * eye.x / widthMm;
			const c = Math.cos(rotation), s = Math.sin(rotation);
			wallArc = bendPanel(plate, radius, bend, upperMm - halfGap, horizontal,
				eye.y * c + eye.z * s - start, eye.z * c - eye.y * s, 1);
			floorArc = bendPanel(base, radius, bend, lowerMm - halfGap, horizontal, eye.z - start, eye.y, -1);
		}
		const topStart = start + (wallArc?.[3] ?? 0);
		const floorStart = start + (floorArc?.[3] ?? 0);
		const upperWidth = widthMm * span(wallArc), lowerWidth = widthMm * span(floorArc);
		const { growth = 1 } = eye, unitsPerMm = 1 / growth;
		if (!panel(upper, eye, unitsPerMm, rotation, upperWidth, topStart, top)
			|| !panel(lower, eye, unitsPerMm, -Math.PI / 2, lowerWidth, -floor, -floorStart)) return passes;
		passes.push(
			{ camera: upper, growth, unitsPerMm, arc: wallArc, widthMm, heightMm, halfWidthMm: upperWidth / 2, nearMm: topStart, farMm: top, x: 0, y: rows - topRows, width: bufferWidth, height: topRows },
			{ camera: lower, growth, unitsPerMm, arc: floorArc, widthMm, heightMm, halfWidthMm: lowerWidth / 2, nearMm: floorStart, farMm: floor, x: 0, y: 0, width: bufferWidth, height: floorRows },
		);
		return passes;
	}

	function aim(x, y, frame) {
		const height = frame?.rows ?? rows;
		if (!Number.isFinite(x) || !Number.isFinite(y)
			|| x < 0 || x >= cssWidth || y < 0 || y >= cssHeight) return null;
		const row = y / cssHeight * height;
		const pass = (frame?.passes ?? passes).find(p => row >= height - p.y - p.height && row < height - p.y);
		if (!pass) return null;
		const { camera } = pass;
		pointer.set(2 * x / cssWidth - 1, 2 * (height - row - pass.y) / pass.height - 1);
		if (pass.arc) bentEdge(pass.arc, (1 + pointer.y * pass.arc[7]) * pass.arc[2] * .5, pointer);
		raycaster.setFromCamera(pointer, camera);
		const depth = raycaster.ray.direction.dot(camera.getWorldDirection(scratch));
		frameDistance = (pass.frameDepth?.(pass, pointer.x, pointer.y) ?? Infinity) / depth;
		raycaster.near = near / depth;
		raycaster.far = far / depth;
		return raycaster.ray;
	}

	function pick(x, y, objects, frame) {
		if (!objects?.length || !aim(x, y, frame)) return null;
		if (!frame) for (const object of objects) object.updateWorldMatrix(true, true);
		const hits = raycaster.intersectObjects(objects, true);
		return hits.find(hit => hit.object.userData.readingId !== undefined && visible(hit))
			?? hits.find(hit => hit.object.userData.overlay && visible(hit))
			?? hits.find(hit => (hit.distance <= frameDistance || hit.object.material?.depthTest === false) && visible(hit)) ?? null;
	}

	const center = new Vector3(), pixel = new Vector3();
	const instance = new Matrix4(), anchor = new Vector3();

	function nearby(x, y, objects, targets, frame) {
		if (!aim(x,y,frame)) return null;
		const views=frame?.passes ?? passes;
		const height=frame?.rows ?? rows;
		const glass=views.length===2 ? views[0] : null;
		const dx=glass ? glass.widthMm/cssWidth : 1;
		const dy=glass ? glass.heightMm/cssHeight : 1;
		const reach=glass ? 3 : 20;
		const quantization=1e-6;
		function printed() {
			const labels=[];
			for (const mesh of targets.keys()) mesh.touchRaycast?.(raycaster,labels);
			return labels.filter(visible).sort((a,b)=>a.distance-b.distance)[0];
		}
		const marker=printed();
		if (marker) return marker;
		const candidates=[];
		function project(mesh,index,local) {
			center.copy(local);
			if (index!=null) {
				instance.fromArray(mesh.instanceMatrix.array,index*16);
				center.applyMatrix4(instance);
			}
			center.applyMatrix4(mesh.matrixWorld);
			let exposed=false, nearest;
			for (const pass of views) {
				pixel.copy(center).project(pass.camera);
				if (Math.abs(pixel.z)>1 || Math.abs(pixel.y)>1) continue;
				onGlass(pass,pixel);
				if (Math.abs(pixel.x)>1 || Math.abs(pixel.y)>1) continue;
				exposed=true;
				const sx=(pixel.x+1)*cssWidth*.5;
				const sy=(1-(pass.y+(pixel.y+1)*pass.height*.5)/height)*cssHeight;
				const distance=Math.hypot((sx-x)*dx,(sy-y)*dy);
				if (distance<=reach+quantization && (!nearest || distance<nearest.distance))
					nearest={sx,sy,distance,mesh,index};
			}
			return nearest ?? (exposed ? null : undefined);
		}
		function visibleAt(candidate) {
			const {sx,sy,mesh,index}=candidate;
			const hit=pick(sx,sy,objects,frame) ?? (mesh.touchRaycast && printed());
			return hit?.object===mesh && hit.instanceId===index ? hit : null;
		}
		function exposedPart(mesh,index) {
			let closest, hit;
			for (const point of mesh.geometry.userData.touchPoints ?? []) {
				const part=project(mesh,index,point);
				if (!part || (closest && closest.distance<=part.distance)) continue;
				const visible=visibleAt(part);
				if (visible) {
					closest=part;
					hit=visible;
				}
			}
			if (closest) candidates.push({...closest,hit});
		}
		for (const mesh of targets.keys()) {
			const level=mesh.userData.touchCenter;
			if (level==null || !mesh.visible) continue;
			const count=mesh.isInstancedMesh ? mesh.count : 1;
			for (let i=0;i<count;i++) {
				const index=mesh.isInstancedMesh ? i : undefined;
				const origin=project(mesh,index,anchor.set(0,level,0));
				if (origin) candidates.push(origin);
				else if (origin===undefined) exposedPart(mesh,index);
			}
		}
		const order=c=>c.mesh.userData.cells?.[c.index]?.col ?? Infinity;
		while(candidates.length) {
			const first=Math.min(...candidates.map(c=>c.distance));
			let best;
			for (const c of candidates) {
				if (c.distance>first+quantization) continue;
				if (!best || order(c)<order(best) || (order(c)===order(best) && c.distance<best.distance)) best=c;
			}
			if (best.hit) return best.hit;
			const hit=visibleAt(best);
			if (hit) return hit;
			candidates.splice(candidates.indexOf(best),1);
			exposedPart(best.mesh,best.index);
		}
		return null;
	}

	function cursor(x, y, anchor) {
		const ray = aim(x, y);
		if (!ray) return null;
		const normal = scratch.subVectors(anchor, ray.origin);
		const along = normal.dot(ray.direction);
		if (along <= 0) return null;
		return ray.at(normal.lengthSq() / along, new Vector3());
	}

	return { update, pick, nearby, cursor };
}
