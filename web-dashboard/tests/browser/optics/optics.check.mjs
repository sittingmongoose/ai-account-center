import { notPossible } from '../asked.mjs';

async function hardwareWebGPU() {
  const adapter = await navigator.gpu?.requestAdapter();
  return !!adapter && !adapter.info.isFallbackAdapter;
}

export const tests = {
  async 'Production Hologram optics with simulated dynamic-range media and live headroom'(t) {
    await t.goto('/');
    if (!await t.page.evaluate(hardwareWebGPU)) {
      return notPossible(t, 'This browser offers no hardware WebGPU adapter. Chrome on Windows does.');
    }
    const result = await t.page.evaluate(() => window.measure());
    const { half, full, bloom, reduced, white } = result;
    await t.check('Hardware WebGPU extended premultiplied output', result.isFallbackAdapter === false
      && result.visible && result.format === 'rgba16float' && result.mode === 'extended'
      && result.alphaMode === 'premultiplied' && result.colorSpace === 'srgb');
    for (const [name, frame, expected] of [
      ['300 ms', half, 1.6], ['600 ms', full, 2.2], ['dark bloom', bloom, 2.2],
      ['first frame after drop', reduced, 1.4], ['zero brilliance', white, 1],
    ]) {
      const { limit, samples } = frame;
      const evidence = JSON.stringify(samples, (_, value) => typeof value === 'number' ? Number(value.toFixed(4)) : value);
      console.log('Simulated HDR and headroom', name, limit, 'linear straight RGBA', evidence);
      await t.check(name + ' tracks the live ceiling', Math.abs(limit - expected) < 0.0001
        && samples.every(pixel => pixel.every(value => Number.isFinite(value) && value >= 0 && value <= expected + 0.003))
        && samples[8][0] > expected - 0.06 && samples[9][0] > expected - 0.07, evidence);
      await t.check(name + ' preserves translucent ceilings after 8-bit alpha quantization',
        samples.slice(10).length === 4 && samples.slice(10).every(([red,green,blue,alpha]) =>
          [red,green,blue].every(channel => channel <= expected + .002 && channel > expected - .096)
          && alpha >= .86 && alpha <= 1), evidence);
      await t.check(name + ' preserves transparency and midtones', samples[0].every(value => value === 0)
        && samples[2].every((value, i) => Math.abs(value - (i === 3 ? 1 : 0.14)) < 0.01)
        && Math.abs(samples[1][3] - 0.5) < 0.005
        && [0.119, 0.047, 0.018].every((value, i) => Math.abs(value - samples[1][i]) < 0.01), evidence);
    }
    for (const [i, requested] of [3.495, 1600 / 203].entries()) {
      const { limit, samples } = result.limits[i];
      await t.check('Both opaque and partial coverage reach the extended ceiling at ' + requested,
        Math.abs(limit - requested) < .00001 && samples.slice(8, 10).every(([r,g,b,a], j) =>
          Math.abs(a - (j ? .83 : 1)) < .005 && [r,g,b].every(v => v <= requested + .002 && v > requested - .025)),
        JSON.stringify(samples.slice(8, 10)));
      await t.check('The black and midtone patches remain stable at ' + requested, samples.slice(0, 4).every(
        (rgba, n) => rgba.every((channel, m) => Math.abs(channel - white.samples[n][m]) < .00001)));
    }
    await t.check('Losing extended range takes effect on the very next frame',
      result.drop.limit === 1 && result.drop.samples.every((rgba, i) =>
        rgba.every((v, j) => v <= 1.002 && Math.abs(v - white.samples[i][j]) < .00001)));
    const enlarged=result.enlarged.samples;
    await t.check('A picture enlarged from half its size preserves the live limit and glow',
      enlarged[0].every(v=>v===0) && enlarged[8][0]>2.14 && enlarged.every(pixel=>pixel.every(v=>v>=0 && v<=2.202))
      && enlarged[2][0]>.118 && enlarged[2][0]<.202 && enlarged[9][3]>.82 && enlarged[9][3]<.84, JSON.stringify(enlarged));
    const [, , , diffuse, low, medium, color, high, peak, translucent] = full.samples;
    await t.check('Increasing neutral inputs roll off above white', [diffuse, low, medium, high, peak].every(
      (pixel, i) => pixel[3] === 1 && pixel.slice(0, 3).every(value =>
        Math.abs(value - [0.86, 1.11, 1.52, 1.99, 2.19][i]) < 0.045)));
    await t.check('Translucent highlights keep color and alpha through expansion',
      [1.82, 1.12, 0.80].every((value, i) => Math.abs(color[i] - value) < 0.05)
      && [color, translucent].every(pixel => Math.abs(pixel[3] - 0.83) < 0.005));
    await t.check('Dark-theme glare raises diffuse light and fills bright alpha',
      bloom.samples[3][0] > diffuse[0] + 0.03 && bloom.samples[6][3] === 1);
  },
};
