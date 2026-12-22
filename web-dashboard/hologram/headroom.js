import { decodeHighlights } from './highlight-codes.js';

const format = 'rgba16float';
const shader = `
  @group(0) @binding(0) var film: texture_2d<f32>;

  @vertex fn triangle(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let points = array<vec2f, 3>(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(points[index], 0, 1);
  }

  fn expand(channel: f32) -> f32 {
    let compressed = select(pow((channel + 0.055) / 1.055, 2.4), channel / 12.92, channel <= 0.04045);
    let raw = compressed / max(1.0 - compressed, 0.0001);
    let light = min(raw, 8.0);
    return select(1.055 * pow(light, 1.0 / 2.4) - 0.055, 12.92 * light, light <= 0.0031308);
  }

  ${decodeHighlights}
  @fragment fn display(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = textureLoad(film, vec2i(position.xy), 0);
    if (pixel.a == 0.0) { return vec4f(0.0); }
    return presentLight(pixel);
  }
`;

function checkSurface({ context, device }) {
  const actual = context.getConfiguration();
  if (actual?.device !== device || actual.format !== format || actual.colorSpace !== 'srgb' ||
      actual.alphaMode !== 'premultiplied' || actual.toneMapping?.mode !== 'extended') {
    throw new Error('Extended output unavailable');
  }
}

function resize(session, width, height) {
  const { output, device, pipeline } = session;
  if (output.width !== width) output.width = width;
  if (output.height !== height) output.height = height;
  checkSurface(session);
  session.texture?.destroy();
  session.texture = device.createTexture({
    size: [width, height],
    format: 'rgba8unorm',
    usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.RENDER_ATTACHMENT,
  });
  session.group = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{ binding: 0, resource: session.texture.createView() },
      { binding: 1, resource: { buffer: session.buffer } }],
  });
}

function draw(session, canvas) {
  const { device, context, pipeline, texture, group } = session;
  device.queue.copyExternalImageToTexture(
    { source: canvas },
    { texture, colorSpace: 'srgb', premultipliedAlpha: true },
    [canvas.width, canvas.height],
  );
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginRenderPass({
    colorAttachments: [{ view: context.getCurrentTexture().createView(), loadOp: 'clear', storeOp: 'store' }],
  });
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, group);
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
}

export function headroom(canvas, report) {
  let current;
  let disposed = false;

  function release() {
    const session = current;
    if (!session) return;
    current = null;
    const { media, fail, device, output, context, texture, opacity } = session;
    if (opacity !== undefined) canvas.style.opacity = opacity;
    output?.remove();
    media?.removeEventListener('change', fail);
    device?.removeEventListener('uncapturederror', fail);
    context?.unconfigure();
    texture?.destroy();
    session.buffer?.destroy();
    device?.destroy();
  }

  async function enable() {
    if (disposed || current) return;
    const session = {};
    current = session;
    function fail() {
      if (current !== session) return;
      release();
      report('HDR requested · SDR fallback');
    }
    session.fail = fail;
    try {
      const view = canvas.ownerDocument.defaultView;
      const media = session.media = view.matchMedia('(dynamic-range: high)');
      if (!media.matches || !view.navigator.gpu) return fail();
      media.addEventListener('change', fail);
      const adapter = await view.navigator.gpu.requestAdapter();
      if (current !== session) return;
      if (!adapter) return fail();
      const device = await adapter.requestDevice();
      if (current !== session) return device.destroy();
      session.device = device;
      device.lost.then(fail, fail);
      device.addEventListener('uncapturederror', fail);
      const output = session.output = canvas.ownerDocument.createElement('canvas');
      output.className = 'hx-output';
      output.setAttribute('aria-hidden', 'true');
      output.style.pointerEvents = 'none';
      output.style.opacity = '0';
      output.width = canvas.width || 1;
      output.height = canvas.height || 1;
      const context = session.context = output.getContext('webgpu');
      device.pushErrorScope('validation');
      context.configure({
        device, format, colorSpace: 'srgb', alphaMode: 'premultiplied', toneMapping: { mode: 'extended' },
      });
      checkSurface(session);
      session.range = new Float32Array(1);
      session.buffer = device.createBuffer({ size: session.range.byteLength, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
      const module = device.createShaderModule({ code: shader });
      const pipeline = await device.createRenderPipelineAsync({
        layout: 'auto',
        vertex: { module, entryPoint: 'triangle' },
        fragment: { module, entryPoint: 'display', targets: [{ format }] },
      });
      if (current !== session) return;
      if (await device.popErrorScope()) return fail();
      if (current !== session) return;
      canvas.after(output);
      session.pipeline = pipeline;
      report('HDR requested · extended output');
    } catch {
      fail();
    }
  }

  function present(limit = 1) {
    const session = current;
    if (!session?.pipeline) return;
    const { width, height } = canvas;
    const { device, texture, output, fail } = session;
    try {
      if (!width || !height) return fail();
      const changed = texture?.width !== width || texture?.height !== height;
      if (changed) {
        device.pushErrorScope('validation');
        resize(session, width, height);
      }
      if (session.limit !== limit) {
        session.range[0] = 1.055 * limit ** (1 / 2.4) - .055;
        device.queue.writeBuffer(session.buffer, 0, session.range);
        session.limit = limit;
      }
      draw(session, canvas);
      if (changed) {
        const submitted = session.texture;
        Promise.all([device.popErrorScope(), device.queue.onSubmittedWorkDone()]).then(([error]) => {
          if (error) return fail();
          if (current !== session || session.texture !== submitted || session.opacity !== undefined) return;
          session.opacity = canvas.style.opacity;
          canvas.style.opacity = '0';
          output.style.opacity = '1';
        }, fail);
      }
    } catch {
      fail();
    }
  }

  return {
    enable,
    get active() { return !!current?.pipeline; },
    get visible() { return current?.opacity !== undefined; },
    present,
    disable() {
      if (!current) return;
      release();
      report('SDR');
    },
    dispose() {
      disposed = true;
      release();
    },
  };
}
