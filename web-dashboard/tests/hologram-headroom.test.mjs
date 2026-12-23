import test from 'node:test';
import assert from 'node:assert/strict';
import { displayHighlights } from '../hologram/highlights.js';
import { headroom } from '../hologram/headroom.js';

const tick = () => new Promise(resolve => setImmediate(resolve));

function fixture(t) {
  const buffers = globalThis.GPUBufferUsage;
  globalThis.GPUBufferUsage = { COPY_DST: 8, UNIFORM: 64 };
  const usage = globalThis.GPUTextureUsage;
  globalThis.GPUTextureUsage = { COPY_DST: 2, TEXTURE_BINDING: 4, RENDER_ATTACHMENT: 16 };
  t.after(() => {
    if (buffers) globalThis.GPUBufferUsage = buffers;
    else delete globalThis.GPUBufferUsage;
    if (usage) globalThis.GPUTextureUsage = usage;
    else delete globalThis.GPUTextureUsage;
  });
  const media = Object.assign(new EventTarget(), { matches: true });
  const loss = Promise.withResolvers();
  const reports = [], textures = [], copies = [], draws = [], children = [];
  const context = {
    configure(options) { this.options = options; },
    getConfiguration() { return this.options; },
    getCurrentTexture() { return { createView: () => 'frame' }; },
    unconfigure() { this.options = null; },
  };
  const pass = {
    setPipeline(value) { this.pipeline = value; },
    setBindGroup(index, group) { this.group = group; },
    draw(count) { draws.push(count); },
    end() {},
  };
  const device = Object.assign(new EventTarget(), {
    lost: loss.promise,
    destroy() { this.destroyed = true; loss.resolve(); },
    pushErrorScope() {},
    async popErrorScope() { return null; },
    createShaderModule({ code }) { this.shader = code; return code; },
    async createRenderPipelineAsync(options) {
      return { options, getBindGroupLayout: () => 'layout' };
    },
    createTexture({ size: [width, height], format, usage }) {
      const texture = {
        width, height, format, usage,
        createView() { return this; },
        destroy() { this.destroyed = true; },
      };
      textures.push(texture);
      return texture;
    },
    createBuffer(options) {
      this.range = { ...options, destroy() { this.destroyed = true; } };
      return this.range;
    },
    createBindGroup({ entries }) {
      this.rangeBinding = entries.find(item => item.binding === 1)?.resource.buffer;
      return entries[0].resource;
    },
    createCommandEncoder: () => ({
      beginRenderPass: () => pass,
      finish: () => 'command',
    }),
    queue: {
      writeBuffer() {},
      copyExternalImageToTexture(...args) { copies.push(args); },
      submit() {},
      async onSubmittedWorkDone() {},
    },
  });
  const adapter = { requestDevice: async () => device };
  const gpu = { requestAdapter: async () => adapter };
  const canvas = {
    width: 640, height: 360, style: { opacity: '0.85' },
    after(node) { children.push(node); },
    ownerDocument: {
      defaultView: { matchMedia: () => media, navigator: { gpu } },
      createElement: () => ({
        style: {},
        setAttribute(name, value) { this[name] = value; },
        getContext: kind => kind === 'webgpu' ? context : null,
        remove() { if (children.includes(this)) children.splice(children.indexOf(this), 1); },
      }),
    },
  };
  const hdr = headroom(canvas, text => reports.push(text));
  t.after(() => hdr.dispose());
  return { hdr, canvas, children, context, device, gpu, adapter, media, loss, reports, textures, copies, draws, pass };
}

test('opt-in checks display range before GPU access and rejects silent downgrades', async t => {
  const { hdr, media, gpu, context, children, reports, device } = fixture(t);
  const request = gpu.requestAdapter;
  let requests = 0;
  gpu.requestAdapter = () => { requests++; return request(); };
  hdr.present();
  media.matches = false;
  await hdr.enable();
  assert.equal(requests, 0);
  media.matches = true;
  context.getConfiguration = () => ({ ...context.options, toneMapping: { mode: 'standard' } });
  await hdr.enable();
  assert.equal(hdr.active, false);
  assert.equal(children.length, 0);
  assert.equal(device.destroyed, true);
  assert.deepEqual(reports, Array(2).fill('HDR requested · SDR fallback'));
});

test('one copy and triangle per frame, exact backing sizes and delayed handoff', async t => {
  const { hdr, device, canvas, children, context, textures, copies, draws, pass, reports } = fixture(t);
  const first = Promise.withResolvers();
  device.queue.onSubmittedWorkDone = () => first.promise;
  await hdr.enable();
  await hdr.enable();
  assert.equal(hdr.active, true);
  assert.deepEqual(context.options, {
    device, format: 'rgba16float', colorSpace: 'srgb', alphaMode: 'premultiplied', toneMapping: { mode: 'extended' },
  });
  const [output] = children;
  assert.equal(output.className, 'hx-output');
  assert.equal(output.style.pointerEvents, 'none');
  assert.equal(output['aria-hidden'], 'true');
  hdr.present();
  hdr.present();
  assert.equal(textures.length, 1);
  assert.equal(textures[0].format, 'rgba8unorm');
  assert.equal(textures[0].usage, 22);
  assert.deepEqual(copies[0], [
    { source: canvas }, { texture: textures[0], colorSpace: 'srgb', premultipliedAlpha: true }, [640, 360],
  ]);
  assert.equal(canvas.style.opacity, '0.85');
  assert.equal(output.style.opacity, '0');
  const resized = Promise.withResolvers();
  device.queue.onSubmittedWorkDone = () => resized.promise;
  canvas.width = 901;
  canvas.height = 371;
  hdr.present();
  first.resolve();
  await tick();
  assert.equal(canvas.style.opacity, '0.85');
  resized.resolve();
  await tick();
  assert.equal(canvas.style.opacity, '0');
  assert.equal(output.style.opacity, '1');
  assert.deepEqual([output.width, output.height], [901, 371]);
  assert.deepEqual(copies[2][2], [901, 371]);
  assert.equal(copies.length, 3);
  assert.equal(textures[0].destroyed, true);
  assert.equal(pass.group, textures[1]);
  assert.deepEqual(draws, [3, 3, 3]);
  hdr.disable();
  await tick();
  assert.equal(canvas.style.opacity, '0.85');
  assert.equal(children.length, 0);
  assert.equal(textures[1].destroyed, true);
  assert.equal(context.options, null);
  assert.deepEqual(reports, ['HDR requested · extended output', 'SDR']);
});

test('a rejected first submission leaves WebGL visible and requests a fresh SDR frame', async t => {
  const { hdr, canvas, children, device, reports } = fixture(t);
  device.queue.onSubmittedWorkDone = async () => { throw new Error('lost'); };
  await hdr.enable();
  hdr.present();
  assert.equal(canvas.style.opacity, '0.85');
  await tick();
  assert.equal(canvas.style.opacity, '0.85');
  assert.equal(hdr.active, false);
  assert.equal(children.length, 0);
  assert.deepEqual(reports, ['HDR requested · extended output', 'HDR requested · SDR fallback']);
});

test('a stale device cannot replace a newer session or revive a disposed presenter', async t => {
  const { hdr, adapter, children, reports } = fixture(t);
  const pending = Promise.withResolvers();
  const request = adapter.requestDevice;
  adapter.requestDevice = () => pending.promise;
  const enabling = hdr.enable();
  await tick();
  hdr.disable();
  adapter.requestDevice = request;
  await hdr.enable();
  let destroyed = false;
  pending.resolve({ destroy() { destroyed = true; } });
  await enabling;
  assert.equal(destroyed, true);
  assert.equal(hdr.active, true);
  assert.equal(children.length, 1);
  hdr.present();
  hdr.dispose();
  await tick();
  await hdr.enable();
  assert.equal(children.length, 0);
  assert.equal(hdr.active, false);
  assert.deepEqual(reports, ['SDR', 'HDR requested · extended output']);
});

for (const [name, interrupt] of Object.entries({
  'device loss': ({ loss }) => loss.resolve({ reason: 'unknown' }),
  'uncaptured error': ({ device }) => device.dispatchEvent(new Event('uncapturederror')),
  'display change': ({ media }) => { media.matches = false; media.dispatchEvent(new Event('change')); },
  'copy failure': ({ device, hdr }) => {
    device.queue.copyExternalImageToTexture = () => { throw new Error('copy'); };
    hdr.present();
  },
  'validation failure on resize': ({ device, canvas, hdr }) => {
    device.popErrorScope = async () => new Error('invalid');
    canvas.width++;
    hdr.present();
  },
})) {
  test(name + ' restores SDR exactly once', async t => {
    const state = fixture(t);
    const { hdr, canvas, children, reports, device } = state;
    await hdr.enable();
    hdr.present();
    await tick();
    assert.equal(canvas.style.opacity, '0');
    interrupt(state);
    await tick();
    assert.equal(hdr.active, false);
    assert.equal(device.destroyed, true);
    assert.equal(canvas.style.opacity, '0.85');
    assert.equal(children.length, 0);
    assert.deepEqual(reports, ['HDR requested · extended output', 'HDR requested · SDR fallback']);
  });
}

test('shader preserves the calibrated linear signal through extended sRGB output', async t => {
  const { hdr, device } = fixture(t);
  await hdr.enable();
  const body = device.shader.match(/fn expand\(channel: f32\) -> f32 \{([^}]+)\}/)[1];
  const expand = Function('channel', 'select', 'pow', 'max', 'min', body);
  const encode = x => x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055;
  const decode = x => x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  const sample = x => decode(expand(x, (a, b, test) => test ? b : a, Math.pow, Math.max, Math.min));
  for (const raw of [0, 0.001, 0.18, 0.5, 1, 1.5, 2.6, 4, 7.99]) {
    assert.ok(Math.abs(sample(encode(raw / (1 + raw))) - raw) < 1e-6);
  }
  const ramp = Array.from({ length: 256 }, (_, i) => sample(i / 255));
  assert.ok(ramp.every((value, i) => i === 0 || value >= ramp[i - 1]));
  assert.ok(Math.abs(ramp[255] - 8) < 1e-6);
  assert.match(device.shader, /pixel\.rgb \/ pixel\.a/);
  assert.match(device.shader, /expand\(rgb\.b\)\) \* pixel\.a, pixel\.a/);
});

test('each extended frame uses the active display limit and retires its range buffer', async t => {
  const { hdr, canvas, device, textures, pass } = fixture(t);
  const writes = [], copies = [];
  const copy = device.queue.copyExternalImageToTexture;
  device.queue.copyExternalImageToTexture = (...args) => {
    copies.push(writes.at(-1));
    copy(...args);
  };
  device.queue.writeBuffer = (buffer, offset, data) => {
    assert.equal(buffer, device.range);
    assert.equal(offset, 0);
    assert.equal(data.byteLength, buffer.size);
    writes.push(data[0]);
  };
  await hdr.enable();
  const limits = [1, 1.4, 1.4, 2.2, 1600 / 203, 1600 / 203, 1, 1.6];
  for (const limit of limits) hdr.present(limit);
  const expected = limits.map(n => Math.fround(1.055 * n ** (1 / 2.4) - .055));
  assert.deepEqual(copies, expected, 'the ceiling must reach the output pass before each image');
  assert.deepEqual(writes, expected.filter((v, i) => v !== expected[i - 1]));
  const range = device.range;
  assert.equal(range.usage, GPUBufferUsage.COPY_DST | GPUBufferUsage.UNIFORM);
  assert.equal(device.rangeBinding, range);
  canvas.width++;
  hdr.present(limits.at(-1));
  assert.equal(device.rangeBinding, range);
  assert.equal(pass.group, textures.at(-1));
  assert.equal(textures.length, 2);
  assert.equal(writes.length, 6);
  hdr.dispose();
  assert.equal(range.destroyed, true);
});

test('a failed ceiling upload keeps the original canvas and releases the extended resources', async t => {
  const { hdr, canvas, device, reports, copies, textures } = fixture(t);
  await hdr.enable();
  hdr.present(1.6);
  await tick();
  assert.equal(hdr.visible, true);
  device.queue.writeBuffer = () => { throw new Error('lost range buffer'); };
  hdr.present(1);
  assert.equal(hdr.active, false);
  assert.equal(canvas.style.opacity, '0.85');
  assert.equal(copies.length, 1);
  assert.equal(textures[0].destroyed, true);
  assert.equal(device.range.destroyed, true);
  assert.equal(reports.at(-1), 'HDR requested · SDR fallback');
});

test('the decoder sees the same 600 ms rise and immediate drop as the film', async t => {
  const { device, canvas } = fixture(t);
  const ui = { canvas, hdr: { checked: true }, hdrStatus: {}, hdrOptions: {}, brilliance: { value: '100', nextElementSibling: {} } };
  const active = Promise.withResolvers(), values = [];
  device.queue.writeBuffer = (buffer, offset, levels) => values.push(levels[0]);
  const display = displayHighlights(ui, active.resolve);
  t.after(() => display.dispose());
  display.resume(true);
  await active.promise;
  assert.equal(display.active, true);
  const steps = [2.2, 2.2, 2.2, 2.2, 2.2, 2.2, 1, 1, 3.4];
  const expected = [1.2, 1.4, 1.6, 1.8, 2, 2.2, 1, 1, 1.4];
  for (const [i, range] of steps.entries()) {
    display.adapt(range, 100);
    assert.ok(Math.abs(display.limit - expected[i]) < .00001);
    display.present();
    assert.equal(values.at(-1), Math.fround(1.055 * expected[i] ** (1 / 2.4) - .055));
  }
  assert.equal(values.length, steps.length - 1);
});
