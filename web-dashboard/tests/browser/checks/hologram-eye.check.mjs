import { fixture, enter, settled, select, click, canvas, onPage, pick, openChart, field } from './hologram.check.mjs';

const width = 1080, height = 1536;
const calibration = { widthMm: 110.9, heightMm: 157.7, angle: 95, hinge: 50, stripMm: 0, eyeX: -70, eyeY: 180, eyeZ: 490 };

async function compare(source, { widthMm, heightMm, angle, eyeX, eyeY, eyeZ }) {
  const dialog = source.closest('dialog');
  const fx = dialog.querySelector('[data-ui=fx]');
  for (let frame = 0; frame < 2; frame++) {
    fx.dispatchEvent(new Event('change'));
    await new Promise(requestAnimationFrame);
  }
  const { width, height } = source;
  const output = document.createElement('canvas');
  output.width = width * 2;
  output.height = height;
  const ctx = output.getContext('2d', { willReadFrequently: true });
  ctx.drawImage(source, 0, 0);
  const before = ctx.getImageData(0, 0, width, height).data;
  dialog.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }));
  await new Promise(requestAnimationFrame);
  if (source.width !== width || source.height !== height) throw new Error('Resolution changed during tower selection');
  ctx.clearRect(0, 0, width, height);
  ctx.drawImage(source, 0, 0);
  const selected = ctx.getImageData(0, 0, width, height).data;
  const distance = Math.hypot(eyeY, eyeZ);
  const sin = Math.sin(angle * Math.PI / 180), cos = Math.cos(angle * Math.PI / 180);
  const upperDistance = eyeZ * sin - eyeY * cos;
  const px = width / widthMm;
  const axis = width / 2 + eyeX * px;
  const seam = height / 2;
  const background = getComputedStyle(dialog).backgroundColor;
  ctx.globalCompositeOperation = 'destination-over';
  ctx.fillStyle = background;
  ctx.fillRect(0, 0, output.width, height);
  ctx.globalCompositeOperation = 'source-over';
  const colors = ctx.getImageData(0, 0, width, height).data;
  const eye = ctx.getImageData(width, 0, width, height);
  const light = [0, 0];
  for (let row = 0; row < height; row++) {
    const v = (seam - row - 0.5) / px;
    const y = v * eyeZ / distance, z = -v * eyeY / distance;
    const t = v > 0 ? upperDistance / (upperDistance - (z * sin - y * cos)) : eyeY / (eyeY - y);
    const mm = v > 0 ? (eyeY + t * (y - eyeY)) / sin : -(eyeZ + t * (z - eyeZ));
    const sy = seam - mm * height / heightMm - 0.5;
    if (sy < 0 || sy >= height - 1) continue;
    const iy = Math.floor(sy), fy = sy - iy;
    for (let col = 0; col < width; col++) {
      const sx = (col + 0.5 - axis) * t + axis - 0.5;
      if (sx < 0 || sx >= width - 1) continue;
      const ix = Math.floor(sx), fx = sx - ix;
      const dest = 4 * (row * width + col);
      const a = 4 * (iy * width + ix), b = a + 4 * width;
      for (let c = 0; c < 3; c++) {
        const top = colors[a + c] * (1 - fx) + colors[a + c + 4] * fx;
        const bottom = colors[b + c] * (1 - fx) + colors[b + c + 4] * fx;
        eye.data[dest + c] = top * (1 - fy) + bottom * fy;
      }
      if (eye.data[dest + 2] > 115 && eye.data[dest + 1] > 70) light[+(row >= seam)]++;
    }
  }
  ctx.putImageData(eye, width, 0);

  function line(points) {
    const mean = fn => points.reduce((sum, [x, y]) => sum + fn(x, y), 0) / points.length;
    const cx = mean(x => x), cy = mean((x, y) => y);
    const slope = mean((x, y) => (x - cx) * (y - cy)) / mean((x, y) => (y - cy) ** 2);
    return { rms: Math.sqrt(mean((x, y) => (x - cx - slope * (y - cy)) ** 2)), intercept: cx - slope * cy };
  }

  const usableHalfWidth = widthMm * .96 / 2;
  const depthRatio = (42 + 32 * Math.sqrt(3)) / (180 + 240 * Math.sqrt(3));
  const modelScale = usableHalfWidth / (37.2 + (70 + usableHalfWidth) * depthRatio);

  function frontPier(direction, upperShift = 0, lowerShift = 0) {
    const x = direction * modelScale * 11.72 / 2 * .36;
    const z = modelScale * (26 - 5.35 + 9.94 / 2 * .92);
    const expected = axis + px * (x - eyeX) * eyeZ / (eyeZ - z);
    const raw = [], upper = [], lower = [], centeredEye = [];
    for (let row = seam - 41; row < seam + 110; row++) {
      const mm = (seam - row - 0.5) * heightMm / height;
      const y = mm > 0 ? mm * sin : 0, panelZ = mm > 0 ? mm * cos : -mm;
      const center = Math.floor(axis + (expected - axis) * (eyeZ - panelZ) / eyeZ);
      const pixels = [];
      for (let col = center - 6; col <= center + 6; col++) {
        const blue = 4 * (row * width + col - (mm > 0 ? upperShift : lowerShift)) + 2;
        if (selected[blue] - before[blue] > 11) pixels.push(col);
      }
      if (!pixels.length || pixels.length > 5 || pixels.at(-1) - pixels[0] + 1 !== pixels.length) {
        throw new Error('Expected one front pier at ' + center + ' on row ' + row + ', found ' + pixels);
      }
      const offset = (pixels[0] + pixels.at(-1) + 1) / 2 - axis;
      const scale = distance / (distance - (eyeY * y + eyeZ * panelZ) / distance);
      raw.push([offset, row]);
      const vertical = px * scale * (eyeZ * y - eyeY * panelZ) / distance;
      (mm > 0 ? upper : lower).push([offset * scale, vertical]);
      centeredEye.push([(offset + axis - width / 2) * scale, vertical]);
    }
    const top = axis + line(upper).intercept, bottom = axis + line(lower).intercept;
    const eyeLine = line([...upper, ...lower]);
    return {
      raw: line(raw).rms, eye: eyeLine.rms, centered: line(centeredEye).rms,
      gap: Math.abs(top - bottom), expected, top, bottom, hingeX: axis + eyeLine.intercept,
    };
  }
  const edges = [-1, 1].map(side => frontPier(side));
  const split = [-1, 1].map(side => frontPier(side, 0, 2));
  const shifted = [-1, 1].map(side => frontPier(side, 2, 2));

  ctx.textAlign = 'center';
  for (const [panel, title] of ['Flat screenshot', 'From the calibrated eye'].entries()) {
    const center = width * (panel + 0.5);
    ctx.font = '600 38px system-ui';
    ctx.fillStyle = '#edf4ff';
    ctx.fillText(title, center, seam - 370);
    ctx.font = '24px system-ui';
    ctx.fillStyle = '#acc0d5';
    ctx.fillText(panel ? angle + '° fold · ' + eyeX + ' mm lateral · ' + eyeY + ' mm high · ' + eyeZ + ' mm away'
      : 'Both displays laid flat', center, seam - 320);
    for (const side of [-1, 1]) ctx.fillRect(center + side * (width / 2 - 20), seam - 1, -side * 45, 2);
  }
  ctx.fillStyle = '#314056';
  ctx.fillRect(width - 1, 0, 2, height);
  window.eyeComparison = output;
  return { width, height, light, edges, split, shifted, background };
}

export const tests = {
  async 'Hologram eye reconstructs the folded Home skyline across the hinge'(t) {
    await fixture(t, 'home', { width: width / 1.5, height: height / 1.5, theme: 'dark' });
    await enter(t);
    await select(t, 'fx', 'off');
    await openChart(t, 'home-claude-skyline');
    await onPage(t, ['readings'], () => t.page.locator(field('list') + ' .hx-row').first().click());
    await onPage(t, ['settings', 'tuning'], async () => {
      await pick(t, 'mode', 'duo');
      await t.page.evaluate(values => {
        for (const [name, value] of Object.entries(values)) {
          const slider = document.querySelector('.hx[open] [data-ui="' + name + '"]');
          slider.value = String(value);
          slider.dispatchEvent(new Event('input'));
          if (slider.valueAsNumber !== value) throw new Error('Calibration mismatch for ' + name);
        }
      }, calibration);
    });
    await settled(t, 'skyline');
    const result = await t.page.locator(canvas).evaluate(compare, calibration);
    const detail = JSON.stringify(result);
    t.mark('Center tower pier RMS and hinge gap in pixels ' + detail);
    await t.check('Both panels contribute luminous pixels at native size',
      result.width === width && result.height === height && result.light.every(count => count > 1000), detail);
    await t.check('Both front piers straighten from the calibrated eye',
      result.edges.every(edge => edge.eye < 0.65 && edge.raw > 0.9 && edge.eye < edge.raw / 2), detail);
    await t.check('A centered eye fails to straighten either pier',
      result.edges.every(edge => edge.centered >= 0.65 && edge.centered > 2 * edge.eye), detail);
    const aligned = edge => [edge.top, edge.bottom, edge.hingeX].every(x => Math.abs(x - edge.expected) < 1);
    await t.check('Both piers meet across the hinge within one pixel at their projected positions',
      result.edges.every(edge => edge.gap < 1 && aligned(edge)), detail);
    await t.check('A two-pixel lower panel shift breaks both joins', result.split.every(edge => edge.gap >= 1), detail);
    await t.check('A two-pixel shift of both panels preserves joins but misses both projected positions',
      result.shifted.every(edge => edge.gap < 1 && !aligned(edge)), detail);
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    if (t.args.shots) {
      await t.viewport(width * 2, height);
      await t.page.evaluate(() => {
        const proof = window.eyeComparison;
        proof.style.cssText = 'position:fixed;top:0;left:0;z-index:2147483647;max-width:none';
        document.body.append(proof);
        if (innerWidth !== proof.width || innerHeight !== proof.height || devicePixelRatio !== 1) {
          throw new Error('Comparison requires one display pixel per canvas pixel');
        }
      });
      await t.shot('hologram-eye', 'Follow the two front piers of the center tower across the crease marks. The same native WebGL frame appears flat on the left and from the calibrated eye on the right.');
    }
  },
};
