import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Raycaster, Vector3, RedFormat, RGFormat, LinearFilter, RepeatWrapping } from 'three';
import { twister } from '../hologram/worlds/twister.js';

function scene(count = 5) {
  const kit = { root: new Group(), phase: { enabled: true }, exhibit: { items: Array(count) } };
  twister({
    ...kit,
    prepareView: fn => kit.prepareView = fn,
    tick: fn => kit.tick = fn,
    animate: fn => kit.animate = fn,
    release: fn => kit.release = fn,
  });
  return kit;
}

test('storm sits outside picking and framing, within the geometry and draw budgets', () => {
  const { root } = scene();
  let triangles = 0;
  for (const mesh of root.children) {
    assert.equal(mesh.userData.light,true);
    assert.ok(mesh.geometry.index.array.every(i => i < mesh.geometry.attributes.position.count));
    assert.ok(mesh.geometry.attributes.position.array.every(Number.isFinite));
    assert.ok(!mesh.material.transparent || !mesh.material.depthWrite);
    triangles += mesh.geometry.index.count/3;
  }
  assert.deepEqual(new Raycaster().intersectObject(root),[]);
  assert.equal(root.children.length,2);
  assert.ok(triangles < 28000);
  const storm = root.getObjectByName('Supercell');
  assert.ok(storm.geometry.index.count/3 <= 100);
  assert.ok(storm.renderOrder < 0 && storm.material.depthTest && !storm.material.depthWrite);
  storm.geometry.computeBoundingBox();
  const { min, max } = storm.geometry.boundingBox;
  assert.equal(min.y,0);
  assert.equal(max.y,82);
  assert.ok(max.x-min.x <= 114 && max.z-min.z <= 114);
});

test('the reveal and reduced motion control the dust, column and debris and release every storm texture once', () => {
  const kit = scene();
  const clouds = kit.root.children.filter(m => m.material.transparent);
  const farm = kit.root.getObjectByName('Wind damage');
  const texture = clouds[0].material.uniforms.field.value;
  const profile = clouds[0].material.uniforms.profile.value;
  const shadeMap = clouds[0].material.uniforms.shadeMap.value;
  const resting = profile.image.data.slice();
  assert.ok(texture.isData3DTexture);
  let disposals = 0, profileDisposals = 0, shadowDisposals = 0;
  shadeMap.addEventListener('dispose',() => shadowDisposals++);
  texture.addEventListener('dispose',() => disposals++);
  profile.addEventListener('dispose',() => profileDisposals++);
  for (const t of [0,.25,1]) {
    kit.animate(t);
    assert.equal(farm.visible,t > 0);
    for (const mesh of clouds) {
      const { reveal, field } = mesh.material.uniforms;
      assert.equal(field.value,texture);
      if (t === .25) assert.ok(reveal.value > 0 && reveal.value < 1);
      else assert.equal(reveal.value,t);
    }
  }
  for (const [enabled,time] of [[true,0],[true,45.75],[false,51],[true,0]]) {
    kit.phase.enabled = enabled;
    kit.tick(time);
    const version = profile.version;
    kit.tick(time);
    assert.equal(profile.version,version);
    if (enabled && time) assert.notDeepEqual(profile.image.data,resting);
    else assert.deepEqual(profile.image.data,resting);
    for (const mesh of kit.root.children) {
      assert.equal(mesh.material.uniforms.seconds.value,enabled ? time : 0);
    }
  }
  kit.release();
  assert.equal(disposals,1);
  assert.equal(profileDisposals,1);
  assert.equal(shadowDisposals,1);
});

test('the cloud tracks the local viewer through a full orbit and protects the displayed page of silos', () => {
  const viewer = new Vector3();
  for (const count of [1,3,5]) {
    const kit = scene(count);
    const { eye, span } = kit.root.getObjectByName('Supercell').material.uniforms;
    assert.equal(span.value,5.2*(count-1));
    for (let i = 0; i <= 12; i++) {
      const angle = i*Math.PI/6;
      viewer.set(140*Math.sin(angle),55,140*Math.cos(angle));
      kit.prepareView(viewer);
      assert.ok(eye.value.equals(viewer));
      assert.notEqual(eye.value,viewer);
    }
    kit.release();
  }
});

test('the compact flow profile follows the original curved axis and spins without disturbing the noise field', () => {
  const kit = scene();
  const { field, profile, drift } = kit.root.getObjectByName('Supercell').material.uniforms;
  const { data, width, height, depth } = field.value.image;
  assert.deepEqual([width,height,depth],[64,64,64]);
  assert.equal(field.value.format,RGFormat);
  assert.equal(data.byteLength,524288);
  assert.equal(field.value.minFilter,LinearFilter);
  assert.equal(field.value.magFilter,LinearFilter);
  for (const wrap of ['wrapS','wrapT','wrapR']) assert.equal(field.value[wrap],RepeatWrapping);
  let billow = 0, grit = 0;
  for (let i = 2; i < data.length; i+=2) {
    billow += Math.abs(data[i]-data[i-2]);
    grit += Math.abs(data[i+1]-data[i-1]);
  }
  assert.ok(billow>data.length && grit>billow*5);
  const version = field.value.version;
  const flow = profile.value.image.data;
  assert.equal(flow.byteLength,512);
  for (const time of [0,2.6,10,39.48,180]) {
    kit.tick(time);
    assert.equal(field.value.version,version);
    assert.ok(Math.abs(drift.value.x-Math.cos(.32*time))<1e-6);
    for (let i = 0; i < 128; i++) {
      const h = i/127;
      const bend = .24*time-4*h;
      const x = 24+6*Math.sin(h*5)-10*h+2.2*Math.sin(bend);
      const z = -32+3*Math.sin(.7*bend+6*h);
      assert.ok(Math.abs(4+28*flow[4*i]/255-x)<.056);
      assert.ok(Math.abs(-36+8*flow[4*i+1]/255-z)<.016);
      const spin = Math.hypot(flow[4*i+2]/127.5-1,flow[4*i+3]/127.5-1);
      assert.ok(Math.abs(spin-1)<.006);
    }
  }
  kit.release();
});

test('the same roof sheds distinct courses across sustained gusts and keeps some cover', () => {
  const farm = () => scene().root.getObjectByName('Wind damage').geometry.attributes.motion;
  const motion = farm();
  assert.deepEqual(motion.array,farm().array);
  const releases = new Map();
  let retained = 0;
  for (let i = 0; i < motion.count; i++) {
    if (motion.getY(i) < 4 || motion.getW(i) < 0) continue;
    if (!motion.getW(i)) retained++;
    else releases.set(motion.getW(i),motion.getY(i));
  }
  assert.ok(retained > 0);
  assert.ok(releases.size > 40);
  const times = [...releases.keys()].sort((a,b) => a-b);
  assert.ok(times[0] > 2 && times.at(-1)-times[0] > 30);
  assert.ok(releases.get(times[0]) < releases.get(times.at(-1)));
});

test('compact light samples match every full turbulence texel within one byte including wrapped edges', t => {
  const kit = scene();
  t.after(kit.release);
  const { field, shadeMap } = kit.root.getObjectByName('Supercell').material.uniforms;
  const map = shadeMap.value;
  const { width:n, height, depth, data } = map.image;
  assert.equal(map.format,RedFormat);
  assert.equal(map.minFilter,LinearFilter);
  assert.equal(map.magFilter,LinearFilter);
  assert.deepEqual([n,height,depth,data.length],[32,32,32,32768]);
  for (const wrap of ['wrapS','wrapT','wrapR']) assert.equal(map[wrap],RepeatWrapping);
  const original = field.value.image.data;
  let worst = 0;
  for (let z=0; z<2*n; z++) {
    for (let y=0; y<2*n; y++) {
      for (let x=0; x<2*n; x++) {
        let sum=0;
        for (let i=0; i<8; i++) {
          const u=((x+(i&1))>>1)%n;
          const v=((y+((i>>1)&1))>>1)%n;
          const w=((z+(i>>2))>>1)%n;
          sum+=data[(w*n+v)*n+u];
        }
        const light=original[2*((z*2*n+y)*2*n+x)];
        worst=Math.max(worst,Math.abs(light-sum/8));
      }
    }
  }
  t.diagnostic('Maximum light difference in R8 units '+worst);
  assert.ok(worst<=1);
});
