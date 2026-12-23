import assert from 'node:assert/strict';
import test from 'node:test';
import { BoxGeometry, Group, Mesh, Vector3 } from 'three';
import { coastInset, createProjection, defaultEye, defaults, fitScale, landscapeScale, projectedPan } from '../hologram/projection.js';

const viewport = { width: 626.5, height: 889.25, bufferWidth: 1097, bufferHeight: 1557 };
const duo = { ...defaults, mode: 'duo' };
const eye = { x: 24, y: 240, z: 330 };

test('Curved panel taps and audio pan agree without iterating the same curve at every bisection',()=>{
	let iterations=0;
	class Curve extends Float64Array {
		[Symbol.iterator]() {
			iterations++;
			return super[Symbol.iterator]();
		}
	}
	const projection=createProjection();
	for(const angle of [107,128]) for(const x of [-90,85]) {
		const config={...duo,auto:true,bendRadius:7.1,stripMm:0,hinge:.477,angle};
		const passes=projection.update({...viewport,config,eye:{...eye,x}});
		assert.equal(passes.length,2);
		for(const [index,pane] of passes.entries()) {
			assert.ok(pane.arc?.[1]>0);
			pane.arc=new Curve(pane.arc);
			for(const part of [.02,.6,1,3]) for(const pan of [-.82,.17,.87]) {
				const fraction=part*pane.arc[1]/pane.arc[2];
				const y=viewport.bufferHeight-pane.y-pane.height*(index?1-fraction:fraction);
				const anchor=new Vector3(0,0,-1).unproject(pane.camera);
				const source=projection.cursor((1+pan)*viewport.width/2,y*viewport.height/viewport.bufferHeight,anchor);
				assert.ok(source);
				const pixel=new Vector3();
				assert.ok(Math.abs(projectedPan([pane],source,pixel)-pan)<1e-7);
				assert.ok(Math.abs(pixel.y-(index?-1:1)*(2*fraction-1))<1e-7);
			}
		}
	}
	assert.equal(iterations,0,'Curved audio and tap projection created '+iterations+' array iterators');
});

test('the folded overview respects the dock while movement, inspection and spreading keep a consistent world scale', () => {
	const chart = { kind: 'heat', heatView: 'dial' };
	const size = { ...viewport, bottom: viewport.height * .86 };
	for (const angle of [90, 105, 120]) for (const hinge of [.45, .5]) {
		const config = { ...duo, angle, hinge };
		const inset = coastInset(config, chart);
		const scale = landscapeScale(config, chart, size, 0, 0, inset);
		assert.ok(scale > fitScale(config));
		assert.ok((60 - inset) * scale <= config.heightMm * (.86 - hinge - .018) + 1e-7);
		for (const eyeX of [-70, 0, 70]) {
			close(landscapeScale({ ...config, eyeX }, chart, size, 0, 0, inset), scale);
		}
		for (const [spread, detail] of [[1,0], [0,1]]) {
			close(coastInset(config, chart, 0, spread, detail), 0);
			close(landscapeScale(config, chart, size, spread, detail), fitScale(config));
		}
		close(coastInset(config, chart, Math.PI), 0);
		close(coastInset(config, chart, Math.PI*2), inset);
		close(coastInset(config, { kind: 'stack' }), 0);
	}
	close(landscapeScale(defaults, chart, size), 1);
	close(coastInset(defaults, chart), 0);
});

function close(actual, expected) {
	assert.ok(Math.abs(actual - expected) < 1e-8, `${actual} != ${expected}`);
}

function screen(point, pass, size = viewport) {
	const { x, y } = point.clone().project(pass.camera);
	return [
		(pass.x + (1 + x) / 2 * pass.width) * size.width / size.bufferWidth,
		(size.bufferHeight - pass.y - (1 + y) / 2 * pass.height) * size.height / size.bufferHeight,
	];
}

function box(x, y, z) {
	const mesh = new Mesh(new BoxGeometry(2, 2, 2));
	mesh.position.set(x, y, z);
	return mesh;
}

test('one displaced eye joins both frusta at the hinge with complementary odd pixel heights', () => {
	const projection = createProjection();
	for (const angle of [90, 105, 150, 180]) {
		const config = { ...duo, angle, hinge: 0.431 };
		const [top, floor] = projection.update({ ...viewport, config, eye });
		assert.equal(top.height, Math.round(viewport.bufferHeight * config.hinge));
		assert.equal(top.y, floor.height);
		assert.equal(floor.y, 0);
		assert.equal(top.height + floor.height, viewport.bufferHeight);
		for (const pass of [top, floor]) {
			assert.deepEqual(pass.camera.position.toArray(), [eye.x, eye.y, eye.z]);
			assert.equal(pass.x, 0);
			assert.equal(pass.width, viewport.bufferWidth);
		}
		for (const u of [-1, -0.53, 0, 1]) {
			const point = new Vector3(config.widthMm * u / 2, 0, 0);
			const a = point.clone().project(top.camera);
			const b = point.clone().project(floor.camera);
			close(a.x, u);
			close(b.x, u);
			close(a.y, -1);
			close(b.y, 1);
			close(screen(point, top)[1], screen(point, floor)[1]);
			close(a.unproject(top.camera).distanceTo(point), 0);
			close(b.unproject(floor.camera).distanceTo(point), 0);
		}
	}
});

test('physical corners and hidden strip remain fixed through viewport resizes', () => {
	const projection = createProjection();
	const config = { ...duo, widthMm: 140, heightMm: 200, hinge: 0.45, angle: 120, stripMm: 4 };
	for (const size of [viewport, { width: 320, height: 700, bufferWidth: 961, bufferHeight: 2100 }]) {
		const [top, floor] = projection.update({ ...size, config, eye });
		assert.equal(top.y - floor.height, Math.round(size.bufferHeight * 0.46) - Math.round(size.bufferHeight * 0.44));
		for (const [pass, y, z, edge] of [
			[top, 45 * Math.sqrt(3), -45, 1],
			[top, Math.sqrt(3), -1, -1],
			[floor, 0, 2, 1],
			[floor, 0, 110, -1],
		]) {
			const ndc = new Vector3(70, y, z).project(pass.camera);
			close(ndc.x, 1);
			close(ndc.y, edge);
		}
		assert.equal(projection.pick(size.width / 2, size.height * config.hinge, [box(0, 0, 0)]), null);
	}
});

test('manual eye motion displaces foreground and keeps the screen plane stationary', () => {
	const projection = createProjection();
	const left = { ...duo, eyeX: -30 };
	const right = { ...duo, eyeX: 30 };
	assert.deepEqual(defaultEye(left), { x: -30, y: duo.eyeY, z: duo.eyeZ });
	const projectedX = config => {
		const [top] = projection.update({ ...viewport, config });
		close(new Vector3(0, 0, 0).project(top.camera).x, 0);
		return new Vector3(0, 42, 15).project(top.camera).x;
	};
	assert.ok(projectedX(left) > 0);
	close(projectedX(left), -projectedX(right));
});

test('picking skips clipped objects and selects the closest visible hit on an oblique ray', () => {
	const projection = createProjection();
	const [, floor] = projection.update({ ...viewport, config: duo, eye });
	const target = box(18, 9, 38);
	const [x, y] = screen(target.position, floor);
	const atDepth = depth => {
		const point = new Vector3().copy(eye).lerp(target.position, depth / (eye.y - target.position.y));
		return box(point.x, point.y, point.z);
	};
	const clipped = atDepth(3);
	const hidden = atDepth(30);
	hidden.material.visible = false;
	const beyond = atDepth(floor.camera.far + 10);
	assert.equal(projection.pick(x, y, [clipped, hidden, beyond]), null);
	const closer = atDepth(170);
	assert.equal(projection.pick(x, y, [target, closer, clipped, hidden])?.object, closer);
});

test('both physical panels pick visible 3D children in CSS coordinates, including in front of the surface', () => {
	const projection = createProjection();
	const [top, floor] = projection.update({ ...viewport, config: { ...duo, hinge: 0.47 }, eye });
	for (const [pass, target] of [[top, box(-17, 38, 12)], [floor, box(14, 5, 36)]]) {
		const group = new Group();
		group.add(target);
		const [x, y] = screen(target.position, pass);
		const hit = projection.pick(x, y, [group]);
		assert.equal(hit?.object, target);
		close(screen(hit.point, pass)[0], x);
		close(screen(hit.point, pass)[1], y);
		group.visible = false;
		assert.equal(projection.pick(x, y, [group]), null);
	}
});

test('one scale fits the full sequence from the floor origin across all calibrated poses', () => {
	const projection = createProjection();
	assert.ok(fitScale(duo) > 0.75);
	assert.equal(fitScale({ widthMm: 0 }), 0);
	assert.equal(fitScale({ widthMm: 300, heightMm: 300 }), 1);
	for (const screen of [duo, { ...duo, widthMm: 75 }, { ...duo, widthMm: 160, heightMm: 95 }]) {
		const scale = fitScale(screen);
		for (const angle of [90, 105, 120, 150]) for (const hinge of [0.4, 0.5, 0.6]) {
			const config = { ...screen, angle, hinge };
			assert.equal(fitScale(config), scale);
			for (const x of [-70, 70]) for (const y of [180, 380]) for (const z of [240, 490]) {
				const passes = projection.update({ ...viewport, config, eye: { x, y, z } });
				for (const side of [-40, 40]) for (const height of [0, 45]) for (const depth of [4, 48]) {
					const pass = passes[height * z >= depth * y ? 0 : 1];
					const point = new Vector3(side, height, depth).multiplyScalar(scale).project(pass.camera);
					assert.ok(Math.max(Math.abs(point.x), Math.abs(point.y), Math.abs(point.z)) <= 1 + 1e-8);
				}
			}
		}
	}
});

test('flat preview is centered, perspective, tracked and pickable from portrait to wide', () => {
	const projection = createProjection();
	for (const width of [280, 800, 2300]) {
		const size = { width, height: 720, bufferWidth: width * 2, bufferHeight: 1440 };
		const target = box(0, 21, 26);
		const offsets = [];
		for (const x of [-150, 0, 150]) {
			const passes = projection.update({ ...size, eye: { x, y: 145, z: 190 } });
			assert.equal(passes.length, 1);
			const [{ camera }] = passes;
			assert.ok(camera.isPerspectiveCamera);
			assert.ok(camera.position.y > target.position.y);
			const center = target.position.clone().project(camera);
			close(center.x, 0);
			close(center.y, 0);
			assert.equal(projection.pick(width / 2, 360, [target])?.object, target);
			for (const i of [-40, 40]) for (const j of [0, 45]) for (const k of [4, 48]) {
				const point = new Vector3(i, j, k).project(camera);
				assert.ok(Math.max(Math.abs(point.x), Math.abs(point.y), Math.abs(point.z)) < 1);
			}
			offsets.push(new Vector3(0, 21, 46).project(camera).x);
		}
		assert.ok(offsets[0] > offsets[1] && offsets[1] > offsets[2]);
	}
});

test('invalid geometry clears previous picks and out-of-canvas taps never cast rays', () => {
	const projection = createProjection();
	const target = box(0, 21, 26);
	const tap = () => projection.pick(viewport.width / 2, viewport.height / 2, [target]);
	assert.equal(tap(), null);
	for (const invalid of [
		{ width: 0 }, { height: NaN }, { config: null }, { bufferWidth: 0.5 }, { bufferHeight: 1, config: duo },
		{ eye: { ...eye, x: Infinity } }, { eye: { ...eye, y: 0 } }, { eye: { ...eye, z: -10 } },
		...[{ mode: 'other' }, { hinge: 1 }, { angle: 20 }, { angle: 181 }, { widthMm: 0 },
			{ heightMm: NaN }, { stripMm: -1 }, { stripMm: 160 }].map(fields => ({ config: { ...duo, ...fields } })),
	]) {
		projection.update(viewport);
		assert.equal(tap()?.object, target);
		assert.deepEqual(projection.update({ ...viewport, ...invalid }), []);
		assert.equal(tap(), null);
	}
	projection.update(viewport);
	target.raycast = () => assert.fail('unexpected raycast');
	for (const [x, y] of [[-0.1, 0], [0, -1], [0, viewport.height], [viewport.width, 0], [NaN, 1]]) {
		assert.equal(projection.pick(x, y, [target]), null);
	}
});

test('wide fold fit covers all four corners at the far and low viewing limit', () => {
	const projection = createProjection();
	for (const angle of [151, 165, 170, 179, 180]) {
		const config = { ...duo, angle, hinge: 0.4 };
		const [upper] = projection.update({ ...viewport, config, eye: { x: 70, y: 180, z: 490 } });
		for (const x of [-40, 40]) for (const z of [4, 48]) {
			const point = new Vector3(x, 45, z).multiplyScalar(fitScale(config)).project(upper.camera);
			assert.ok(Math.max(Math.abs(point.x), Math.abs(point.y)) <= 1);
		}
	}
});

test('a tap on bent glass follows the physical panel normal through the fold, including seated viewpoints',()=>{
	const projection=createProjection();
	const radius=7.1;
	for(const [eyeY,eyeZ] of [[177,123],[224,199],[234,199],[244,199],[314,223],[414,246]]) {
		for(const angle of [90,108,121.71,150]) for(const stripMm of [0,1.5,6]) {
			const half=(180-angle)*Math.PI/360;
			const tangent=radius*Math.tan(half);
			const config={...duo,eyeY,eyeZ,angle,stripMm,auto:true,bendRadius:radius,hinge:.477};
			for(const eyeX of [-95,0,14.4,95]) {
				const eye={x:eyeX,y:eyeY,z:eyeZ};
				const passes=projection.update({...viewport,config,eye});
				assert.equal(passes.length,2);
				for(const [index,pass] of passes.entries()) {
					const length=config.heightMm*(index?1-config.hinge:config.hinge);
					const gap=stripMm/2;
					for(const x of [-config.widthMm/2+.001,-34,0,34,config.widthMm/2-.001]) for(const d of [gap+.001,gap+.5,gap+1,gap+3.4,gap+6.1,length-.5]) {
						const arc=Math.max(0,half-d/radius);
						const outward=tangent-radius*Math.sin(arc)+Math.max(0,d-radius*half);
						const height=radius*(1-Math.cos(arc));
						const point=new Vector3(x,height,outward);
						if(!index) point.set(x,outward,height).applyAxisAngle(new Vector3(1,0,0),(90-angle)*Math.PI/180);
						const fraction=(d-gap)/(length-gap);
						const px=(.5+x/config.widthMm)*viewport.width;
						const row=viewport.bufferHeight-pass.y-pass.height*(index?1-fraction:fraction);
						const hit=projection.cursor(px,row*viewport.height/viewport.bufferHeight,point);
						assert.ok(hit.distanceTo(point)<1e-7);
						const pixel=point.clone().project(pass.camera);
						assert.ok(Math.abs(pixel.x)<=1 && Math.abs(pixel.y)<=1);
					}
				}
			}
		}
	}
});
