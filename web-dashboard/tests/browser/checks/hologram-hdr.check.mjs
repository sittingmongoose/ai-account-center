import { notRun } from '../asked.mjs';
import { fixture, enter, settled, select, click, field, canvas, openPage } from './hologram.check.mjs';

function displayFixture() {
  const query = matchMedia.bind(window);
  const dynamic = window.testRange = Object.assign(new EventTarget(), { matches: false });
  window.matchMedia = type => type === '(dynamic-range: high)' ? dynamic : query(type);
  if (!window.GPUCanvasContext) return;
  const configure = GPUCanvasContext.prototype.configure;
  GPUCanvasContext.prototype.configure = function (options) {
    if (this.canvas.classList.contains('hx-output')) {
      options = { ...options, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC };
    }
    return configure.call(this, options);
  };
}

async function sampleFrame(source) {
  const context = source.getContext('webgpu');
  const { device, format, toneMapping } = context.getConfiguration();
  const { width, height } = source;
  const bytesPerRow = Math.ceil(width * 8 / 256) * 256;
  const buffer = device.createBuffer({ size: bytesPerRow * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
  document.querySelector('.hx [data-ui=fx]').dispatchEvent(new Event('change'));
  await new Promise(requestAnimationFrame);
  const commands = device.createCommandEncoder();
  commands.copyTextureToBuffer({ texture: context.getCurrentTexture() }, { buffer, bytesPerRow }, [width, height]);
  device.queue.submit([commands.finish()]);
  await buffer.mapAsync(GPUMapMode.READ);
  const image = new Float16Array(buffer.getMappedRange());
  let peak = 0, lit = 0, bright = 0, invalid = 0;
  for (let y = 0; y < height; y++) {
    for (let i = y * bytesPerRow / 2, end = i + width * 4; i < end; i += 4) {
      const signal = Math.max(image[i], image[i + 1], image[i + 2]);
      if (!Number.isFinite(signal)) invalid++;
      if (image[i + 3] < 0.99) continue;
      const linear = signal <= 0.04045 ? signal / 12.92 : ((signal + 0.055) / 1.055) ** 2.4;
      if (linear > 0.1) lit++;
      if (linear > 1.01) bright++;
      peak = Math.max(linear, peak);
    }
  }
  buffer.unmap();
  buffer.destroy();
  return { width, height, format, mode: toneMapping.mode, peak, bright, lit, invalid };
}

export const tests = {
  async 'Hologram HDR checks the physical display before GPU startup and returns to SDR'(t) {
    await fixture(t, 'home', { width: 525, height: 757, theme: 'dark' });
    await t.page.evaluate(displayFixture);
    await enter(t);
    await select(t, 'fx', 'intro');
    await settled(t, 'skyline');
    await openPage(t, 'settings', 'picture');
    const control = t.page.locator(field('hdr'));
    const state = t.page.locator(field('hdrStatus'));
    await t.equal('HDR is opt-in', await control.isChecked(), false);
    await control.click();
    await t.equal('No display headroom is an honest fallback', await state.textContent(), 'HDR requested · SDR fallback');
    await t.equal('A failed request can be retried', await control.isChecked(), false);
    await t.equal('Only the original canvas remains', await t.page.locator('.hx canvas').count(), 1);
    if (t.args.edr) {
      const ready = await t.page.evaluate(async () => {
        window.testRange.matches = true;
        const adapter = await navigator.gpu?.requestAdapter();
        return !!adapter && !adapter.info?.isFallbackAdapter;
      });
      await t.check('Hardware WebGPU adapter is available for the optical test', ready, '', { hard: true });
      await control.click();
      await t.until('The HDR test uses an extended output or reports fallback', () => {
        const canvas = document.querySelector('.hx-output');
        return canvas?.style.opacity === '1' || !document.querySelector('[data-ui=hdr]').checked;
      }, null, { hard: true, timeout: 12000 });
      await t.check('The extended surface was configured', await control.isChecked(), await state.textContent(), { hard: true });
      const display = t.page.locator('.hx-output');
      await t.page.waitForTimeout(1100);
      const extended = await display.evaluate(sampleFrame);
      await t.mark('Extended surface ' + JSON.stringify(extended));
      await t.check('App sends valid above-white highlights within its browser limit', extended.format === 'rgba16float'
        && extended.mode === 'extended' && !extended.invalid && extended.lit > 500 && extended.bright > 0
        && extended.peak <= 2.21, JSON.stringify(extended));
      await t.page.locator(field('brilliance')).evaluate(input => {
        input.value = '0';
        input.dispatchEvent(new Event('input'));
      });
      const limited = await display.evaluate(sampleFrame);
      await t.mark('Reference-white limit ' + JSON.stringify(limited));
      await t.check('Intensity zero keeps the image but removes extended light', limited.lit > 500 && !limited.invalid
        && !limited.bright && limited.peak <= 1.01, JSON.stringify(limited));
      await t.page.evaluate(() => {
        window.testRange.matches = false;
        window.testRange.dispatchEvent(new Event('change'));
      });
      await t.equal('Removing the extended display drops its surface', await display.count(), 0);
      await t.equal('WebGL opacity is restored', await t.page.locator(canvas).evaluate(el => el.style.opacity), '');
    } else await notRun(t, 'edr=1');
    await click(t, 'done');
    await t.painted(canvas);
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.equal('No orphan WebGPU surface after exit', await t.page.locator('.hx-output').count(), 0);
  },
};
