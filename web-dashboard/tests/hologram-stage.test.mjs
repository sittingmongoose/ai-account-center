import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import * as THREE from 'three';
import { focusTransition, manipulate, poseModel } from '../hologram/choreography.js';
import { constellationFlight } from '../hologram/constellation.js';
import { coastInset, createProjection, defaults, fitScale, landscapeScale } from '../hologram/projection.js';
import { acceptedShares } from '../hologram/guides.js';
import { readingTitle } from '../hologram/listing.js';
import { chooseItem } from '../hologram/readings.js';
import { assembly, createWorld } from '../hologram/stage.js';

const styles = ['sculpted', 'mechanical', 'holographic', 'cinematic'];
const viewport = { width: 625, height: 890, bufferWidth: 1250, bufferHeight: 1780 };

function chart(kind, values, id = kind, unit = '%') {
	const items = values.map((value, index) => ({
		id: 'item-' + index, label: 'Reading ' + index, value,
		state: value === null ? 'unavailable' : unit === '%' && value > 100 ? 'over' : 'measured',
		text: value === null ? 'Unavailable' : unit === 'USD' ? '$' + value : value + unit,
	}));
	return { kind, id, items, max: Math.max(100, ...values), unit };
}

function daily(days) {
	const result = chart('stack', days.flat(), 'daily', 'USD');
	result.items.forEach((item, i) => {
		const row = i % 3, col = Math.floor(i / 3);
		Object.assign(item, { row, col, at: col * 86400000, end: (col + 1) * 86400000,
			series: 'series-' + row, label: 'Day ' + col + ' · ' + row });
	});
	return result;
}

const heat = chart('heat', Array.from({ length: 168 }, (_, i) => {
	if (i % 13 === 0) return null;
	if (i % 7 === 0) return 0;
	return i % 3 ? 100 : 12.5;
}), 'heat', 'USD');
heat.items.forEach((item, i) => Object.assign(item, { row: Math.floor(i / 24), col: i % 24 }));
heat.items[145].state = 'cached';
heat.items[146].state = 'partial';
const ribbon = chart('ribbon', [125, 0, 20, 10, 0, 100, null, 125], 'focus-test');
ribbon.items.forEach((item, i) => Object.assign(item, { at: (i % 4) * 3600000, series: 'lane-' + Math.floor(i / 4) }));
ribbon.items[3].state = 'projected';
const quota = chart('columns', [0, null, 25, 100, 125]);
quota.items[4].cached = true;
const families = [
	quota,
	chart('skyline', [0, null, 125]),
	chart('ring', [25, 0.01, 74.99, 0, null], 'donut', 'USD'),
	chart('deck', [1, 2, 3, 4, 5]),
	chart('stack', [100, 0, null, 50, 20, 50, 90, 45, 100], 'models', 'USD'),
	daily(Array.from({ length: 9 }, (_, i) => i % 2 ? [40, 20, 40] : [100, 0, null])),
	...['map', 'city', 'day', 'dial'].map(heatView => ({ ...heat, heatView })),
	ribbon,
];

function label(text, width, height) {
	const plane = new THREE.Mesh(new THREE.PlaneGeometry(width, height),
		new THREE.MeshBasicMaterial({ map: new THREE.Texture(), transparent: true, depthWrite: false }));
	plane.userData.text = text;
	return plane;
}

function near(actual, expected, tolerance = 1e-6) {
	assert.ok(Math.abs(actual - expected) < tolerance, actual + ' differs from ' + expected);
}

function folded(config, x, y, z) {
	config = { ...defaults, mode: 'duo', ...config };
	const eye = { x, y, z };
	const projection = createProjection();
	const passes = projection.update({ ...viewport, config, eye });
	assert.equal(passes.length, 2);
	return { config, projection, passes, scale: fitScale(config) };
}

const views = [
	folded({}, 0, 260, 350),
	folded({ angle: 90, hinge: 0.4, widthMm: 80 }, -70, 180, 240),
	folded({ angle: 150, hinge: 0.4, heightMm: 95 }, 70, 180, 490),
	folded({ angle: 150, hinge: 0.6, widthMm: 190, heightMm: 95 }, -70, 380, 240),
	folded({ angle: 105, hinge: 0.6, widthMm: 190, heightMm: 220 }, 70, 180, 240),
];

function scene(t, exhibit, index = 0, style = 'cinematic') {
	const model = assembly(exhibit, exhibit.items[index].id, style, style !== 'mechanical', label);
	t.after(() => model.dispose());
	const world = new THREE.Group();
	world.add(model.root, model.expanded);
	const projection = createProjection();
	const framing = { kind: model.kind, heatView: model.heatView, points: model.points, top: 90, bottom: 690 };
	const passes = projection.update({ ...viewport, framing });
	const flat = { passes, projection, scale: 1 };
	function frame(view = flat, options = {}) {
		const { time = 1, departing = false, clock = 0, direction = 1, spread = 0, angle = 0, flight, progress = 1 } = options;
		view.inset = view.config ? coastInset(view.config, model, angle, spread) : 0;
		if (view.config) view.scale = landscapeScale(view.config, model, view.bounds ?? viewport, spread, 0, view.inset);
		world.position.z = -view.inset * view.scale;
		world.scale.setScalar(view.scale);
		model.phase.folded = !!view.config;
		model.phase.passes = view.passes;
		model.phase.config = view.config ?? defaults;
		model.phase.scale.value = view.scale;
		model.phase.expanded = spread > .35;
		model.phase.time.value = model.phase.enabled ? clock : 0;
		poseModel(model, time, direction, departing);
		if (!departing) manipulate(model, angle, 0, spread, view !== flat);
		model.tick();
		const viewer = view.passes[0].camera.position;
		model.unfold(spread, angle, viewer.clone().sub(world.position).divideScalar(view.scale), flight, progress);
		world.updateMatrixWorld(true);
		model.prepareView(viewer);
		model.root.updateMatrixWorld(true);
	}
	frame();
	return { model, root: model.root, frame, flat };
}

function nodes(root, match) {
	const found = [];
	root.traverseVisible(node => {
		if (typeof match === 'string' ? node.name === match : match(node)) found.push(node);
	});
	return found;
}

const isLabel = node => node.userData.text !== undefined;

function panel(view, point) {
	const eye = view.passes[0].camera.position;
	return view.passes[view.passes.length === 1 || point.y * eye.z >= point.z * eye.y ? 0 : 1];
}

function pixel(view, point) {
	const pass = panel(view, point);
	const { x, y } = point.clone().project(pass.camera);
	assert.ok(Math.abs(x) <= 1 && Math.abs(y) <= 1, JSON.stringify({ point, x, y }));
	return [(1 + x) * viewport.width / 2, (1 - (pass.y + (1 + y) * pass.height / 2) / viewport.bufferHeight) * viewport.height];
}

function center(node, instance) {
	const m = new THREE.Matrix4();
	if (instance !== undefined) node.getMatrixAt(instance, m);
	return new THREE.Vector3().applyMatrix4(m).applyMatrix4(node.matrixWorld);
}

function vertices(node, visit) {
	const { attributes, drawRange, index } = node.geometry;
	const partial = index && (drawRange.start > 0 || drawRange.count < index.count);
	const end = Math.min(drawRange.start + drawRange.count, (partial ? index : attributes.position).count);
	const point = new THREE.Vector3();
	const matrix = new THREE.Matrix4();
	for (let i = 0; i < (node.isInstancedMesh ? node.count : 1); i++) {
		if (node.isInstancedMesh) {
			node.getMatrixAt(i, matrix);
			matrix.premultiply(node.matrixWorld);
		} else matrix.copy(node.matrixWorld);
		for (let j = drawRange.start; j < end; j++) {
			point.fromBufferAttribute(attributes.position, partial ? index.getX(j) : j);
			visit(point.applyMatrix4(matrix));
		}
	}
}

function target(node) {
	if (!node.geometry || node.material.visible === false) return false;
	return !node.userData.light || isLabel(node) || node.name === 'Summit trace' || node.geometry.attributes.reading;
}

function checkBounds({ root }, view, step) {
	const anchor = center(root);
	near(anchor.x, 0);
	near(anchor.y, 0);
	near(anchor.z, (26 - view.inset) * view.scale);
	if (view.config) {
		const { widthMm, heightMm, hinge } = view.config;
		const projected = anchor.clone().project(view.passes[1].camera);
		near(projected.x * widthMm / 2, 0);
		near((1 - projected.y) * heightMm * (1 - hinge) / 2, anchor.z);
	}
	const matrices = view.passes.map(({ camera }) =>
		new THREE.Matrix4().multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse));
	const ndc = new THREE.Vector3();
	let high = 0;
	root.traverseVisible(node => {
		assert.ok(node.matrixWorld.elements.every(Number.isFinite), step + ' ' + node.name);
		if (!target(node)) return;
		vertices(node, point => {
			const upper = panel(view, point) === view.passes[0];
			ndc.copy(point).applyMatrix4(matrices[upper ? 0 : 1]);
			const y = (1 - ndc.y) * viewport.height / 2;
			if (!(point.z >= 0 && Math.max(Math.abs(ndc.x), Math.abs(ndc.y), Math.abs(ndc.z)) <= 1 + 1e-6
				&& (view.config || (y >= 90 && y <= 690)))) {
				assert.fail(JSON.stringify({ step, node: node.name || node.userData.text || node.geometry.type,
					point, ndc, config: view.config, eye: view.passes[0].camera.position }));
			}
			high = Math.max(high, point.y);
		});
	});
	return high;
}

function hangingPosition(sign) {
	const slot = sign.parent;
	const pivot = (34.7 + .00076 * slot.position.x ** 2 - slot.position.y) / slot.scale.y;
	const { x, y, z } = sign.position;
	const length = Math.hypot(x, pivot - y);
	assert.ok(Math.abs(Math.sin(sign.rotation.z) * length - x) < 1e-7);
	return [pivot, length.toFixed(8), z];
}

function fingerprint(root, allowSway = false) {
	const hash = createHash('sha256');
	const add = value => hash.update(JSON.stringify(value));
	const seen = new Set();
	for (const node of nodes(root, target)) {
		const { geometry, material } = node;
		const sign = allowSway && node.parent.name === 'Silk lantern' ? node.parent : null;
		const transform = sign ? [sign.parent.matrixWorld.elements, hangingPosition(sign), sign.scale, node.matrix.elements]
			: node.matrixWorld.elements;
		add([node.name, node.userData.text, geometry.drawRange, node.count, transform]);
		for (const key of ['level', 'limit', 'known', 'cached', 'focused', 'levelY', 'limitY', 'chosen', 'over', 'reveal']) {
			if (material.uniforms?.[key]) add([key, material.uniforms[key].value]);
		}
		if (node.isInstancedMesh) hash.update(node.instanceMatrix.array.subarray(0, node.count * 16));
		if (seen.has(geometry)) continue;
		seen.add(geometry);
		if (geometry.index) hash.update(geometry.index.array);
		for (const attribute of Object.values(geometry.attributes)) hash.update(attribute.array);
	}
	return hash.digest('hex');
}

function assertPick(model, view, point, item) {
	const xy = pixel(view, point);
	const hit = model.locate(view.projection, ...xy);
	assert.equal(hit?.item, item, JSON.stringify({ kind: model.kind, xy, point, expected: item.id, actual: hit?.item?.id }));
	const actual = pixel(view, hit.point);
	near(actual[0], xy[0]);
	near(actual[1], xy[1]);
}

function displayName(exhibit) {
	return exhibit.heatView ? 'heat ' + exhibit.heatView : exhibit.id;
}

test('short folded layouts keep the selected time and dial chips above the dock', t => {
	const rig = scene(t, { ...heat, heatView: 'dial' }, 167);
	const bounds = { width: 390, height: 650, bufferWidth: 1170, bufferHeight: 1950, bottom: 500 };
	for (const side of [-70, 0, 70]) {
		const config = { ...defaults, mode: 'duo', hinge: .6 };
		const eye = { x: side, y: 180, z: 240 };
		const projection = createProjection();
		const passes = projection.update({ ...bounds, config, eye });
		rig.frame({ config, passes, projection, bounds });
		const { camera } = passes[1];
		let count = 0;
		rig.root.traverseVisible(node => {
			if (!target(node)) return;
			vertices(node, point => {
				point.project(camera);
				if (point.y > 1) return;
				const row = bounds.height * (config.hinge + (1 - config.hinge) * (1 - point.y) / 2);
				assert.ok(row < bounds.bottom, node.name + ' at ' + row);
				count++;
			});
		});
		assert.ok(count > 100);
	}
});

test('angled flat previews frame the selected time, extreme hour ticks, caldera edge and Alpine caption', t => {
	for (const chart of families.filter(entry => ['day','dial'].includes(entry.heatView) || ['ribbon','ring'].includes(entry.kind))) {
		const rig = scene(t,chart,chart.items.length-1);
		const { kind, heatView, points } = rig.model;
		for (const [width,height,top,bottom] of [[390,844,90,690],[844,390,55,276]]) {
			const framing = { kind, heatView, points, top, bottom };
			for (const x of [-70,0,70]) for (const z of [240,490]) for (const y of [180,380]) {
				const eye = { x, y, z };
				rig.flat.passes = rig.flat.projection.update({ ...viewport,width,height,eye,framing });
				rig.frame(rig.flat);
				const { camera } = rig.flat.passes[0];
				rig.root.traverseVisible(node => {
					if (!target(node)) return;
					vertices(node, point => {
						point.project(camera);
						const row = height * (1 - point.y) * .5;
						if (Math.abs(point.x) > 1 || row < top || row > bottom) {
							assert.fail(JSON.stringify({ kind, heatView, eye, point, row, width, node: node.name }));
						}
					});
				});
			}
		}
	}
});

test('leaving a live chart starts at its displayed rotation, lift, inspection and projection', t => {
	const dial = { ...heat, heatView:'dial' }, day = { ...heat, heatView:'day' };
	const view = { ...viewport, top:90, bottom:690 };
	const stage = createWorld({
		textures: { acquire() { return null; }, dispose() {} }, label,
		init() {}, begin() {}, measure: () => view, present() {}, dispose() {}, reflect() {},
		draw(scene,pass) {
			const hand = scene.getObjectByName('Hour hand');
			if (hand) {
				last = [ ...hand.matrixWorld.elements, ...pass.camera.projectionMatrix.elements ];
			}
		},
	});
	let last;
	t.after(stage.dispose);
	stage.resize();
	const eye = {x:22,y:260,z:350};
	for (const mode of ['duo','flat']) {
		const config = { ...defaults, mode };
		for (const controls of [{ angle:1.1,lift:.5 }, { angle:-.34,lift:.42 }, { inspect:true }]) {
			stage.set(dial,heat.items[42].id,'cinematic',true,'filter');
			stage.restart();
			stage.frame(config,eye,1,10,true,500,controls);
			const before = last;
			last = undefined;
			stage.set(day,heat.items[42].id,'cinematic',true,'exhibit');
			stage.frame(config,eye,0,10,true,0,{});
			assert.equal(last.length,32);
			for (const [i,v] of before.entries()) near(last[i],v);
			stage.frame(config,eye,.12,10,true,60,{});
			assert.notDeepEqual(last,before);
			stage.frame(config,eye,.45,10,true,60,{});
		}
	}
});

test('a folded lighthouse turns around the dial while its full clock and sign remain legible', t => {
	const chart = families.find(item => item.heatView === 'dial');
	const rig = scene(t, chart, chart.items.length - 1);
	const home = center(rig.root.getObjectByName('Hour hand'));
	for (const view of [views[0], views[1], folded({}, 70, 180, 240), folded({}, -70, 180, 240)]) {
		for (let n = 0; n <= 72; n++) {
			const angle = n * Math.PI / 36;
			rig.frame(view, { angle });
			checkBounds(rig, view, 'clock pivot ' + n);
			assert.ok(rig.root.scale.x > .71);
			if (n >= 12 && n <= 60) {
				const centerPoint = center(rig.root.getObjectByName('Hour hand'));
				near(centerPoint.x, 0);
				near(centerPoint.z, (26 - view.inset) * view.scale);
			}
		}
	}
	rig.frame();
	near(center(rig.root.getObjectByName('Hour hand')).distanceTo(home), 0);
});

test('a full turn keeps the clock, selected trace and measurement geometry in both projections', t => {
	const eyes = [views[0], folded({},70,180,240), folded({},-70,180,240), views[1]];
	for (const exhibit of families) {
		const rig = scene(t, exhibit, exhibit.items.length - 1);
		for (const view of eyes) {
			for (const angle of [-.48, .13, .57, Math.PI/2, 2.5, Math.PI, -3.04]) {
				rig.frame(view, { angle });
				checkBounds(rig, view, exhibit.heatView ?? exhibit.kind);
			}
		}
	}
});

for (const exhibit of families) {
	for (const style of styles) {
		test(style + ' ' + displayName(exhibit) + ' keeps its readings and labels inside the panels through entry, exit and replay', t => {
			const rig = scene(t, exhibit, exhibit.items.length - 1, style);
			const { model, root, frame, flat } = rig;
			assert.equal(model.kind, exhibit.id === 'models' ? 'beams' : exhibit.kind);
			assert.ok(model.points.length && model.points.every(p => p.toArray().every(Number.isFinite)));
			const settled = fingerprint(root);
			for (const view of [flat, ...views]) {
				frame(view);
				const height = checkBounds(rig, view, 'settled');
				assert.ok(height > 0);
				assert.ok(nodes(root, isLabel).length);
				for (const time of [0.82, 0.48, 0.12, 0]) {
					frame(view, { time, departing: true, clock: 2 - time });
					const top = checkBounds(rig, view, 'exit ' + time);
					if (!time) assert.ok(top < height);
				}
				for (const time of [0, 0.08, 0.12, 0.18, 0.31, 0.54, 0.76, 0.94, 1]) {
					frame(view, { time, clock: time * 2 });
					checkBounds(rig, view, 'entry ' + time);
					if (model.kind === 'heat' && [0, .31, 1].includes(time)) {
						heatPrisms(root, exhibit, time);
						if (time === 1) heatLabels(root, view, exhibit.heatView);
					}
					assert.ok(model.phase.sweep.value >= 0 && model.phase.sweep.value <= 1);
				}
			}
			for (const time of [0.18, 0.48, 0.82]) {
				frame(flat, { time, direction: -1, clock: 3 });
				checkBounds(rig, flat, 'reverse entry ' + time);
				frame(flat, { time, direction: -1, departing: true, clock: 4 });
				checkBounds(rig, flat, 'reverse exit ' + time);
			}
			frame();
			assert.equal(fingerprint(root), settled);
			model.phase.enabled = false;
			frame();
			assert.equal(model.phase.sweep.value, 1);
			assert.equal(fingerprint(root), settled);
			checkBounds(rig, flat, 'effects off');
		});
	}
}

function labelledReadings({ root, model }, view, items) {
	const labels = nodes(root, isLabel);
	assert.equal(labels.length, items.length * 2);
	for (const [i, item] of items.entries()) {
		const [name, value] = labels.slice(2 * i, 2 * i + 2);
		assert.equal(name.userData.text, item.label);
		assert.equal(value.userData.text, (item.cached ? 'Cached ' : '') + item.text);
		assertPick(model, view, center(name), item);
		assertPick(model, view, center(value), item);
	}
}

function gauges(root, exhibit, selected) {
	const towers = exhibit.kind === 'skyline';
	const meters = nodes(root, node => node.name === 'Galvanized bin' || node.material?.uniforms?.levelY);
	assert.equal(meters.length, exhibit.items.length);
	for (const [i, node] of meters.entries()) {
		const item = exhibit.items[i];
		const u = node.material.uniforms;
		near(new THREE.Box3().setFromObject(node).min.y, 0);
		if (towers) {
			const range = u.roofY.value - u.baseY.value;
			near(u.limitY.value, u.baseY.value + 100 * range / exhibit.max);
			near(u.levelY.value, item.value === null ? -1 : u.baseY.value + item.value * range / exhibit.max);
			assert.equal(u.over.value, +(item.value > 100));
			assert.equal(u.chosen.value, +(i === selected));
		} else {
			assert.equal(u.known.value, +(item.value !== null));
			assert.equal(u.cached.value, +!!item.cached);
			near(u.limit.value, 100 * 20.8 / exhibit.max);
			near(u.level.value, (item.value ?? 0) * 20.8 / exhibit.max);
			assert.equal(u.focused.value, +(i === selected));
		}
	}
}

function berths(root, exhibit, scale) {
	const rows = nodes(root, 'Mooring berth');
	assert.equal(rows.length, exhibit.items.length);
	for (const [i, row] of rows.entries()) {
		const item = exhibit.items[i];
		const cost = nodes(row.parent, isLabel)[1];
		near(center(cost).x / scale, -15 + 40 * (item.value ?? 0) / exhibit.max + 1.32 + cost.geometry.parameters.width / 2);
		const box = new THREE.Box3().setFromObject(row);
		assert.ok(box.min.y < 0 && box.max.y > 0);
	}
	assert.notEqual(rows[1].count, rows[2].count);
}

function canyon({ root, model }, view, exhibit) {
	const markers = root.getObjectByName('Survey markers');
	const absent = exhibit.items.filter(item => !item.value);
	assert.equal(markers.count, absent.length);
	for (const [i, item] of absent.entries()) {
		assert.equal(markers.geometry.attributes.status.getX(i), +(item.value === null));
		assertPick(model, view, center(markers, i), item);
	}
	const mesas = nodes(root, 'Navajo sandstone');
	assert.equal(mesas.length, 9);
	assert.equal(nodes(root, 'Survey label').length, mesas.length);
	for (const [col, mesa] of mesas.entries()) {
		const layers = exhibit.items.filter(item => item.col === col && item.value);
		const { position, stone } = mesa.geometry.attributes;
		const tops = layers.map(() => -Infinity);
		for (let i = 0; i < position.count; i++) {
			const layer = stone.getX(i);
			tops[layer] = Math.max(tops[layer], position.getY(i));
		}
		near(new THREE.Box3().setFromObject(mesa).min.y, 0);
		let total = 0;
		for (const [i, item] of layers.entries()) {
			total += item.value;
			near(tops[i], 35 * total / exhibit.max);
		}
		assertPick(model, view, new THREE.Vector3(0, tops.at(-1), 0).applyMatrix4(mesa.matrixWorld), layers.at(-1));
	}
}

function checkReading(reading, i, item, exhibit) {
	const ratio = item.value === null ? -1 : item.value / exhibit.max;
	near(reading.getX(i), ratio);
	assert.equal(reading.getY(i), +(item === exhibit.items.at(-1)));
	assert.equal(reading.getZ(i), item.state === 'partial' ? 2 : 0);
	assert.equal(reading.getW(i), +(item.state === 'cached'));
	return ratio;
}

const heatLayouts = {
	day: { name: 'Hourly totals', width: 1.84, depth: 1.94, rise: 10 },
	dial: { name: 'Day clock', width: 2.18, depth: 2.18, rise: 5.4 },
	map: { name: 'Weekly totals', width: 2.49, depth: 2.17, rise: .26 },
	city: { name: 'City blocks', width: 2.24, depth: 1.91, rise: 12.5 },
};

function heatLocation(mode, col, row) {
	if (mode === 'day') return [-31.97 + 2.78 * col, 15.6];
	if (mode === 'dial') {
		const angle = THREE.MathUtils.degToRad(15 * col);
		return [26 * Math.sin(angle), 12.8 - 10.4 * Math.cos(angle)];
	}
	return [-29.245 + 2.71 * col, 4.14 + 2.52 * row];
}

function heatLabels(root, view, mode) {
	const dials = nodes(root,node=>node.name==='Selected local hour');
	assert.equal(dials.length,mode==='dial'?1:0);
	if (dials.length) assert.equal(dials[0].userData.text,'Sun 11 PM  ·  '+heat.items.at(-1).text);
	const labels = nodes(root, node=>isLabel(node) && node.name!=='Selected local hour');
	const days = mode === 'map' || mode === 'city' ? ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'] : [];
	assert.deepEqual(labels.map(node => node.userData.text), [...days, '12 AM', '6 AM', '12 PM', '6 PM']);
	for (const [index, label] of labels.entries()) {
		const position = center(label);
		const eye = view.passes[0].camera.position.clone().sub(position).normalize();
		near(label.getWorldDirection(new THREE.Vector3()).dot(eye), 1);
		assert.ok(new THREE.Vector3(0, 1, 0).transformDirection(label.matrixWorld).y > 0);
		const { x, z } = root.worldToLocal(position);
		if (index < days.length) {
			assert.ok(x < -30.5);
			near(z, heatLocation(mode, 0, index)[1]);
		} else {
			const [hourX, hourZ] = heatLocation(mode, (index - days.length) * 6, 0);
			if (mode === 'dial') assert.ok(Math.hypot(x - hourX, z - hourZ) < 6);
			else {
				assert.ok(Math.abs(x - hourX) < 1.5);
				assert.ok(z > heatLocation(mode, 0, 6)[1]);
			}
		}
	}
}

function heatPrisms(root, exhibit, time) {
	const mode = exhibit.heatView;
	const { name, width, depth, rise } = heatLayouts[mode];
	const field = root.getObjectByName(name);
	const single = mode === 'day' || mode === 'dial';
	const items = single ? exhibit.items.slice(-24) : exhibit.items;
	const base = single ? 1.32 : .66;
	if (!time) {
		assert.equal(field.count, 0);
		assert.equal(nodes(root, isLabel).length, 0);
		return;
	}
	assert.equal(field.visible, true);
	if (time === 1) assert.equal(field.count, items.length);
	else assert.ok(field.count > 0 && field.count < items.length);
	const { position, reading } = field.geometry.attributes;
	const shape = new THREE.Box3().setFromBufferAttribute(position);
	const expected = items.map(item => {
		const [x, z] = heatLocation(mode, item.col, item.row);
		return { item, x, z };
	});
	const matrix = new THREE.Matrix4();
	const cells = new Map();
	let growing = 0;
	for (let i = 0; i < field.count; i++) {
		field.getMatrixAt(i, matrix);
		const box = shape.clone().applyMatrix4(matrix.premultiply(field.matrix));
		const top = box.getCenter(new THREE.Vector3());
		top.y = box.max.y;
		const item = expected.find(({ x, z }) =>
			Math.abs(top.x - x) < .000003 && Math.abs(top.z - z) < .000003)?.item;
		assert.ok(item && !cells.has(item), mode + ' unexpected or duplicate hour at ' + top.toArray());
		const ratio = checkReading(reading, i, item, exhibit);
		near(box.max.x - box.min.x, width);
		near(box.max.z - box.min.z, depth);
		near(box.min.y, base);
		const height = box.max.y - box.min.y;
		const full = .215 + Math.max(0, ratio) * rise;
		if (time === 1 || ratio <= 0) near(height, full);
		else {
			assert.ok(height >= .215 && height <= full);
			if (height > .215 + 1e-6 && height < full - 1e-6) growing++;
		}
		cells.set(item, { box, top });
	}
	if (time < 1) assert.ok(growing > 0);
	return cells;
}

function dialTarget(cells, eye, cell) {
	for (const dx of [0, -.85, .85]) {
		for (const dz of [0, -.85, .85]) {
			const point = cell.top.clone().add(new THREE.Vector3(dx, 0, dz));
			const ray = new THREE.Ray(eye, point.clone().sub(eye).normalize());
			const blocked = cells.some(other => other !== cell &&
				ray.intersectBox(other.box, new THREE.Vector3())?.distanceTo(eye) < eye.distanceTo(point));
			if (!blocked) return point;
		}
	}
}

function lighthouse({ model, root }, view, exhibit) {
	const mode = exhibit.heatView;
	const cells = heatPrisms(root, exhibit, 1);
	const prisms = [...cells.values()];
	const eye = root.worldToLocal(view.passes[0].camera.position.clone());
	let picked = 0;
	for (const [item, cell] of cells) {
		if (mode === 'city' && item.row !== 6) continue;
		const point = mode === 'dial' ? dialTarget(prisms, eye, cell) : cell.top;
		if (!point) continue;
		assertPick(model, view, root.localToWorld(point), item);
		picked++;
	}
	if (mode === 'dial' && view !== views[0]) assert.ok(picked >= 22);
	else assert.equal(picked, mode === 'map' ? 168 : 24);
}

for (const exhibit of families.filter(chart => chart.kind === 'heat')) {
	test(displayName(exhibit) + ' keeps an unavailable hour distinct from a measured zero when opened', t => {
		for (const [index, interval, text] of [
			[156, 'Sundays, 12–1 PM', 'Unavailable'],
			[147, 'Sundays, 3–4 AM', '$0'],
		]) {
			const rig = scene(t, exhibit, index);
			const view = views[0];
			rig.frame(view);
			const item = exhibit.items[index];
			const [x, z] = heatLocation(exhibit.heatView, item.col, item.row);
			const base = ['day', 'dial'].includes(exhibit.heatView) ? 1.32 : .66;
			const point = rig.root.localToWorld(new THREE.Vector3(x, base + .215, z));
			const picked = rig.model.pick(view.projection, ...pixel(view, point));
			assert.equal(picked, item);
			assert.equal(readingTitle(exhibit, picked), interval);
			unfold(rig, view);
			const core = rig.model.expanded.getObjectByName('Reading core');
			const amount = core.getObjectByName('Measurement');
			assert.equal(amount.userData.text, text);
			assertPick(rig.model, view, center(amount), item);
		}
	});
}

function selectedLabel({ model, root }, view, item, text = item.text) {
	const labels = nodes(root, isLabel);
	assert.equal(labels.length, 1);
	assert.equal(labels[0].userData.text, text);
	assertPick(model, view, center(labels[0]), item);
}

function summits(rig, view, exhibit) {
	const last = exhibit.items.at(-1);
	selectedLabel(rig, view, last, last.series + ' · ' + last.text);
	const traces = nodes(rig.root, 'Summit trace');
	assert.equal(traces.length, 2);
	for (const ridge of nodes(rig.root, 'Alpine ridge')) near(new THREE.Box3().setFromObject(ridge).min.y, 0);
	for (const [lane, trace] of traces.entries()) {
		const { position, mark } = trace.geometry.attributes;
		const measured = exhibit.items.filter(item => item.series === 'lane-' + lane && item.value !== null);
		let count = 0;
		for (let k = 0; k < mark.count; k += 4) {
			if (!mark.getX(k)) continue;
			const item = measured[count++];
			const point = new THREE.Vector3().fromBufferAttribute(position, k)
				.lerp(new THREE.Vector3().fromBufferAttribute(position, k + 3), .5);
			near(point.y, .6 + 31.4 * item.value / exhibit.max, .000004);
			assert.equal(mark.getY(k), +(item.state === 'projected'));
			assertPick(rig.model, view, point.applyMatrix4(trace.matrixWorld), item);
		}
		assert.equal(count, measured.length);
	}
}

function rim(rig, view, exhibit, selected = exhibit.items.at(-1)) {
	selectedLabel(rig, view, selected);
	const island = rig.root.getObjectByName('Caldera');
	const { position, surface, edges } = island.geometry.attributes;
	const turn = 2 * Math.PI;
	const box = new THREE.Box3().setFromObject(island);
	assert.ok(box.min.y < 0 && box.max.y > 0);
	let start = 0;
	for (const item of exhibit.items.filter(item => item.value > 0)) {
		const width = turn * item.value / exhibit.max;
		let low = Infinity, high = -Infinity;
		const rail = [];
		for (let i = 0; i < position.count; i++) {
			if (Math.abs(edges.getX(i) + edges.getY(i) - width) > 1e-6) continue;
			assert.equal(surface.getW(i), +(item === selected));
			const point = new THREE.Vector3().fromBufferAttribute(position, i);
			const angle = Math.atan2(point.x, -point.z) - (start + width / 2);
			const offset = Math.atan2(Math.sin(angle), Math.cos(angle));
			low = Math.min(low, offset);
			high = Math.max(high, offset);
			if (surface.getZ(i)) rail.push({ offset, point });
		}
		near(low, -width / 2);
		near(high, width / 2);
		const a = rail.findLast(p => p.offset <= 0);
		const b = rail.find(p => p.offset > 0);
		const middle = a.point.lerp(b.point, .5).applyMatrix4(island.matrixWorld);
		assertPick(rig.model, view, middle, item);
		start += width;
	}
	near(start, turn);
}

for (const exhibit of families) {
	test(displayName(exhibit) + ' maps measured values and captions to the original readings with calibrated rays', t => {
		const selected = exhibit.items.length - 1;
		const rig = scene(t, exhibit, selected);
		for (const view of [rig.flat, ...views]) {
			rig.frame(view, { clock: 11.7 });
			switch (rig.model.kind) {
				case 'ring': rim(rig, view, exhibit); break;
				case 'ribbon': summits(rig, view, exhibit); break;
				case 'stack': canyon(rig, view, exhibit); break;
				case 'heat': lighthouse(rig, view, exhibit); break;
				default:
					labelledReadings(rig, view, exhibit.items);
					if (rig.model.kind === 'beams') berths(rig.root, exhibit, view.scale);
					if (['columns', 'skyline'].includes(rig.model.kind)) gauges(rig.root, exhibit, selected);
			}
		}
	});
}
function disposalCounts(model) {
	const resources = new Map();
	function track(resource) {
		if (!resource || resources.has(resource)) return;
		resources.set(resource, 0);
		resource.addEventListener('dispose', () => resources.set(resource, resources.get(resource) + 1));
	}
	for (const root of [model.root, model.expanded]) {
		root.traverse(node => {
			if (node.isInstancedMesh) track(node);
			track(node.geometry);
			track(node.material);
			track(node.material?.map);
			for (const uniform of Object.values(node.material?.uniforms ?? {})) {
				if (uniform.value?.isTexture) track(uniform.value);
			}
		});
	}
	return resources;
}

function unfold(rig, view, flight, progress = 1) {
	rig.frame(view, { spread: 1, flight, progress });
}

for (const exhibit of families) {
	test(displayName(exhibit) + ' retains its data through weather and refresh, then releases both scenes once', t => {
		const copy = structuredClone(exhibit);
		const rig = scene(t, exhibit);
		const { model, root, flat } = rig;
		const still = fingerprint(root);
		const data = fingerprint(root, true);
		for (const seconds of [1.7, 15.25, 124.5]) {
			model.phase.time.value = seconds;
			model.tick();
			root.updateMatrixWorld(true);
			model.prepareView(flat.passes[0].camera.position);
			root.updateMatrixWorld(true);
			assert.equal(fingerprint(root, true), data);
			if (model.kind === 'deck') {
				assert.notEqual(fingerprint(root), still);
				labelledReadings(rig, flat, exhibit.items);
			}
		}
		assert.deepEqual(exhibit, copy);
		const refreshed = scene(t, copy);
		assert.equal(fingerprint(refreshed.root), still);
		assert.deepEqual(refreshed.model.points, model.points);
		const view = views[0];
		unfold(rig, view);
		const core = model.expanded.getObjectByName('Reading core');
		const amount = core.getObjectByName('Measurement');
		assert.equal(amount.userData.text, exhibit.items[0].text);
		const point = center(amount);
		assertPick(model, view, point, exhibit.items[0]);
		const counts = disposalCounts(model);
		assert.ok(counts.size);
		model.dispose();
		model.dispose();
		for (const node of [root, model.expanded]) {
			assert.equal(node.parent, null);
			assert.equal(node.children.length, 0);
		}
		for (const [resource, count] of counts) assert.equal(count, 1, resource.type);
		assert.equal(model.pick(view.projection, ...pixel(view, point)), null);
		unfold(refreshed, view);
		assertPick(refreshed.model, view, point, copy.items[0]);
	});
}

const missing = chart('ribbon', [null], 'focus-empty');
Object.assign(missing.items[0], { at: 123, series: 'history' });
for (const exhibit of [missing, daily([[0, null, 0]])]) {
	test(displayName(exhibit) + ' keeps solitary unavailable labels inside the flat viewport', t => {
		const rig = scene(t, exhibit);
		for (const time of [0, 0.18, 0.42, 0.82, 1]) {
			for (const departing of [false, true]) {
				rig.frame(rig.flat, { time, departing });
				checkBounds(rig, rig.flat, displayName(exhibit) + ' ' + time);
			}
		}
		if (exhibit === missing) selectedLabel(rig, rig.flat, exhibit.items[0]);
		else assert.equal(nodes(rig.root, 'Survey markers')[0].count, 3);
	});
}

test('a selected foreground caption wins over a rear summit at the same screen location', t => {
	const exhibit = structuredClone(ribbon);
	Object.assign(exhibit.items[3], { value: 100, text: '100%' });
	Object.assign(exhibit.items[7], { value: 96, text: '96%', state: 'measured' });
	const { root, model, flat } = scene(t, exhibit, 7);
	const rear = nodes(root, 'Summit trace')[0];
	const { position } = rear.geometry.attributes;
	const point = new THREE.Vector3().fromBufferAttribute(position, position.count - 4)
		.lerp(new THREE.Vector3().fromBufferAttribute(position, position.count - 1), .5).applyMatrix4(rear.matrixWorld);
	const xy = pixel(flat, point);
	assert.equal(flat.projection.pick(...xy, [rear])?.object, rear);
	assert.ok(flat.projection.pick(...xy, [root])?.object === rear);
	assertPick(model, flat, point, exhibit.items[3]);
	const caption = nodes(root, isLabel)[0];
	const eye = flat.passes[0].camera.position;
	const overlap = point.clone().lerp(eye, .05);
	caption.position.copy(caption.parent.worldToLocal(overlap));
	root.updateMatrixWorld(true);
	assert.equal(flat.projection.pick(...xy, [root])?.object.userData.text, exhibit.items[7].series + ' · ' + exhibit.items[7].text);
	assertPick(model, flat, point, exhibit.items[7]);
});

test('a higher selected Alpine label leaves the lower rear summit exposed', t => {
	const exhibit = structuredClone(ribbon);
	Object.assign(exhibit.items[3], { value: 100, text: '100%' });
	const { root, model, flat } = scene(t, exhibit, 7);
	const rear = nodes(root, 'Summit trace')[0];
	const { position } = rear.geometry.attributes;
	const point = new THREE.Vector3().fromBufferAttribute(position, position.count - 4)
		.lerp(new THREE.Vector3().fromBufferAttribute(position, position.count - 1), .5).applyMatrix4(rear.matrixWorld);
	const xy = pixel(flat, point);
	assert.equal(flat.projection.pick(...xy, [rear])?.object, rear);
	assertPick(model, flat, point, exhibit.items[3]);
});

test('stable IDs follow a reading across page boundaries and refresh uses the new value on the original scale', t => {
	for (const [kind, count] of [['columns', 5], ['skyline', 3], ['deck', 5], ['stack', 9]]) {
		const exhibit = chart(kind, [250, ...Array(count).fill(10)], kind === 'stack' ? 'models' : kind, kind === 'stack' ? 'USD' : '%');
		const first = scene(t, exhibit, count);
		const item = exhibit.items.at(-1);
		labelledReadings(first, first.flat, [item]);
		const refreshed = structuredClone(exhibit);
		const changed = refreshed.items.pop();
		Object.assign(changed, { value: 125, state: kind === 'stack' ? 'measured' : 'over', text: kind === 'stack' ? '$125' : '125%' });
		refreshed.items.unshift(changed);
		const retained = chooseItem(refreshed, item.id);
		assert.equal(retained, changed);
		const next = scene(t, refreshed, refreshed.items.indexOf(retained));
		labelledReadings(next, next.flat, refreshed.items.slice(0, count));
		if (kind === 'columns' || kind === 'skyline') {
			gauges(first.root, { ...exhibit, items: [item] }, 0);
			gauges(next.root, { ...refreshed, items: refreshed.items.slice(0, count) }, 0);
		}
		if (kind === 'stack') {
			const endpoint = root => center(nodes(root, isLabel)[1]).x;
			near(endpoint(first.root), -15 + 40 * 10 / 250 + 6.03);
			near(endpoint(next.root), -15 + 40 * 125 / 250 + 6.03);
		}
	}
});

test('crossing a daily page keeps all three series together and clears retired pick targets', t => {
	const exhibit = daily(Array.from({ length: 10 }, () => [25, 0, null]));
	const first = scene(t, exhibit, 26);
	const next = scene(t, exhibit, 28);
	assert.equal(nodes(first.root, 'Survey label').length, 9);
	assert.deepEqual(nodes(next.root, 'Survey label').map(n => n.userData.text), ['Day 9']);
	assert.equal(nodes(next.root, 'Navajo sandstone').length, 1);
	const markers = next.root.getObjectByName('Survey markers');
	assert.equal(markers.count, 2);
	for (let i = 0; i < 2; i++) assertPick(next.model, next.flat, center(markers, i), exhibit.items[28 + i]);
	const xy = pixel(next.flat, center(markers, 0));
	next.frame(next.flat, { time: .12, departing: true });
	assert.equal(next.model.pick(next.flat.projection, ...xy), null);
	next.frame();
	assert.equal(next.model.pick(next.flat.projection, ...xy), exhibit.items[28]);
});
function slots(root) {
	return nodes(root, 'Silk lantern').flatMap(sign => [sign.parent.position.x, sign.parent.scale.x]);
}

function suspension(root) {
	const ropes = root.getObjectByName('Braided hemp');
	const link = new THREE.Matrix4();
	for (const [i, sign] of nodes(root, 'Silk lantern').entries()) {
		ropes.getMatrixAt(i, link);
		const hook = new THREE.Vector3(0, 12, 0).applyMatrix4(sign.matrixWorld);
		const suspended = new THREE.Vector3(0, .5, 0).applyMatrix4(link).applyMatrix4(ropes.matrixWorld);
		near(suspended.distanceTo(hook), 0, .000005);
	}
}

for (const style of styles) {
	test(style + ' interrupted lantern selections inherit the live pose and stay attached and pickable', t => {
		const exhibit = chart('deck', [0, 12, 44, null, 125]);
		let previous = scene(t, exhibit, 0, style);
		for (const selected of [4, 1, 3]) {
			const next = scene(t, exhibit, selected, style);
			const goal = slots(next.root);
			assert.ok(goal[2 * selected + 1] > goal[2 * ((selected + 1) % 5) + 1]);
			const start = slots(previous.root);
			const advance = focusTransition(previous.model, next.model);
			assert.equal(typeof advance, 'function');
			assert.deepEqual(slots(next.root), start);
			previous.model.dispose();
			for (const delta of [0, 54, 92, selected === 3 ? 300 : 19]) {
				const running = advance(delta);
				next.root.updateMatrixWorld(true);
				suspension(next.root);
				for (const view of [next.flat, ...views]) {
					next.frame(view, { clock: 4.6 });
					checkBounds(next, view, 'selection +' + delta);
					labelledReadings(next, view, exhibit.items);
				}
				assert.equal(running, delta !== 300);
				if (delta && running) {
					assert.notDeepEqual(slots(next.root), start);
					assert.notDeepEqual(slots(next.root), goal);
				}
			}
			if (selected === 3) slots(next.root).forEach((v, i) => near(v, goal[i]));
			previous = next;
		}
	});
}

for (const count of [2, 3]) {
	test(count + ' expanded readings swap, reverse mid-flight and settle with the correct calibrated picks', t => {
		const exhibit = chart('deck', [0, null, 1210].slice(0, count));
		const view = views[1];
		let previous = scene(t, exhibit);
		unfold(previous, view);
		for (const index of [1, 0]) {
			const flight = constellationFlight(previous.model.expanded);
			assert.equal(flight.size, count);
			const next = scene(t, exhibit, index);
			previous.model.dispose();
			for (const progress of index ? [0, .18, .42] : [0, .3, .5, .8, 1]) {
				unfold(next, view, flight, progress);
				const expanded = next.model.expanded;
				const current = constellationFlight(expanded);
				assert.equal(current.size, count);
				assert.equal(expanded.getObjectByName('Reading core').userData.readingId, exhibit.items[index].id);
				for (const item of exhibit.items) {
					const reading = current.get(item.id);
					if (!progress) {
						near(reading.position.distanceTo(flight.get(item.id).position), 0);
						near(reading.scale, flight.get(item.id).scale);
					}
					if (progress === 1) assert.equal(reading.focus, +(item === exhibit.items[index]));
				}
				for (const word of nodes(expanded, 'Measurement')) {
					const item = exhibit.items.find(i => i.id === word.parent.userData.readingId);
					assert.equal(word.userData.text, item.text);
					assertPick(next.model, view, center(word), item);
				}
			}
			previous = next;
		}
	});
}

test('zero and unavailable caldera selections have distinct labels without a fabricated sector', t => {
	const exhibit = chart('ring', [0, null], 'donut', 'USD');
	exhibit.max = 1;
	for (const index of [0, 1]) {
		const rig = scene(t, exhibit, index);
		assert.equal(nodes(rig.root, 'Caldera').length, 0);
		for (const view of [rig.flat, ...views]) {
			rig.frame(view);
			selectedLabel(rig, view, exhibit.items[index]);
		}
	}
});

test('selection follows each caldera sector without moving the tiny reading or its boundaries', t => {
	const exhibit = families.find(f => f.kind === 'ring');
	for (const [index, item] of exhibit.items.entries()) {
		const rig = scene(t, exhibit, index);
		rim(rig, rig.flat, exhibit, item);
	}
});

test('quota refresh distinguishes a live overage from an identically valued cached one', t => {
	for (const kind of ['columns', 'skyline']) {
		const exhibit = chart(kind, [100, 400, 1210]);
		exhibit.items[2].cached = true;
		const cached = scene(t, exhibit, 2);
		const refreshed = structuredClone(exhibit);
		delete refreshed.items[2].cached;
		const live = scene(t, refreshed, 1);
		for (const [rig, chart, selected] of [[cached, exhibit, 2], [live, refreshed, 1]]) {
			gauges(rig.root, chart, selected);
			const labels = nodes(rig.root, isLabel);
			const amount = labels.at(-1);
			const prefix = chart.items[2].cached ? 'Cached ' : '';
			assert.equal(amount.userData.text, prefix + '1210%');
			assertPick(rig.model, rig.flat, center(amount), chart.items[2]);
		}
	}
});

test('caldera labels keep the accepted model shares, exact picks and separate units through reveal', t => {
	const source = chart('ring', [50, 30, 20], 'donut', 'USD');
	const segs = source.items.map(item => ({ name: item.label, value: item.text, share: item.value.toFixed(1) }));
	const exhibit = acceptedShares(source, { donut: { segs } });
	const rig = scene(t, exhibit, 1);
	for (const view of [rig.flat, ...views]) {
		for (const time of [.3, .72, 1]) {
			rig.frame(view, { time });
			checkBounds(rig, view, 'share labels ' + time);
			const labels = nodes(rig.root, isLabel);
			if (time === .3) {
				assert.equal(labels.length, 0);
				continue;
			}
			const active = nodes(rig.root, 'Lagoon readout')[0];
			const words = nodes(active, isLabel);
			assert.deepEqual(words.map(n => n.userData.text), ['30.0%', 'Reading 1', '$30']);
			for (const word of words) assertPick(rig.model, view, center(word), exhibit.items[1]);
			const cards = nodes(rig.root, 'Model share');
			if (!view.config) {
        assert.equal(cards.length+1,3);
        assert.deepEqual(new Set([words[1].userData.text,...cards.map(n=>nodes(n,isLabel)[0].userData.text)]),
          new Set(exhibit.items.map(item=>item.label)));
      }
			for (const card of cards) {
				const [name, amount] = nodes(card, isLabel);
				const item = exhibit.items.find(i => i.label === name.userData.text);
				assert.equal(amount.userData.text, item.share);
				assertPick(rig.model, view, center(name), item);
				assertPick(rig.model, view, center(amount), item);
			}
		}
	}
});
