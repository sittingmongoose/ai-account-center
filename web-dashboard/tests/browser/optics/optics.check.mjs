export const tests = {
  async 'Production Hologram optics with simulated dynamic-range media and live headroom'(t) {
    await t.goto('/');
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
        && samples[2].every((value, i) => Math.abs(value - (i === 3 ? 1 : 0.17)) < 0.01)
        && Math.abs(samples[1][3] - 0.5) < 0.005
        && [0.15, 0.07, 0.03].every((value, i) => Math.abs(value - samples[1][i]) < 0.01), evidence);
    }
    const cinema=result.cinematic.samples;
    await t.check('Cinematic dual-resolution output preserves the live limit and glow',
      cinema[0].every(v=>v===0) && cinema[8][0]>2.14 && cinema.every(pixel=>pixel.every(v=>v>=0 && v<=2.202))
      && cinema[2][0]>.118 && cinema[2][0]<.202 && cinema[9][3]>.82 && cinema[9][3]<.84, JSON.stringify(cinema));
    const [, , , diffuse, low, medium, color, high, peak, translucent] = full.samples;
    await t.check('Increasing neutral inputs roll off above white', [diffuse, low, medium, high, peak].every(
      (pixel, i) => pixel[3] === 1 && pixel.slice(0, 3).every(value =>
        Math.abs(value - [0.86, 1.11, 1.52, 1.99, 2.19][i]) < 0.045)));
    await t.check('Translucent highlights keep color and alpha through expansion',
      [1.84, 1.40, 1.20].every((value, i) => Math.abs(color[i] - value) < 0.05)
      && [color, translucent].every(pixel => Math.abs(pixel[3] - 0.83) < 0.005));
    await t.check('Dark-theme glare raises diffuse light and fills bright alpha',
      bloom.samples[3][0] > diffuse[0] + 0.03 && bloom.samples[6][3] === 1);
  },
};
