import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { brotliDecompressSync } from 'node:zlib';
import { createMemoryReader } from './renderer-memory.mjs';

const viewport = { width: 1440, height: 900 };
const ui = fileURLToPath(new URL('../../../../dist/ui/', import.meta.url));
const minEdgeFraction = .01;
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

async function serve(root) {
  const html = readFileSync(join(root, 'app/index.html'), 'utf8');
  const start = html.indexOf('const installControllers =');
  const end = html.indexOf('const cachedModules =', start);
  assert.ok(start >= 0 && end > start);
  const loader = html.slice(start, end);
  const modules = {};
  const files = new Map();
  for (const [, path, digest, name] of loader.matchAll(/'(\/pkg\/([a-f0-9]{12})\/(\w+)\.mjs)'/g)) {
    const original = readFileSync(join(root, path));
    const body = readFileSync(join(root, path + '.br'));
    assert.equal(sha(original).slice(0, 12), digest);
    assert.ok(brotliDecompressSync(body).equals(original), path);
    modules[name] = { path, sha256: sha(original), encoded: body.length, decoded: original.length };
    files.set(path, { body, type: 'text/javascript', encoding: 'br' });
  }
  for (const [path, type] of [['/app/app.css', 'text/css'], ['/assets/InstrumentSans.ttf', 'font/ttf'], ['/app/MartianMono.ttf', 'font/ttf']]) {
    files.set(path, { body: readFileSync(join(root, path)), type });
  }
  const shell = `<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,">
    <link rel="stylesheet" href="/app/app.css">
    <script type="module">${loader}await installControllers();</script>`;
  files.set('/', { body: Buffer.from(shell), type: 'text/html' });
  const server = createServer((req, res) => {
    const file = files.get(req.url);
    if (!file) return res.writeHead(404).end();
    res.setHeader('Content-Type', file.type);
    res.setHeader('Content-Length', file.body.length);
    res.setHeader('Cache-Control', 'public, max-age=31536000, immutable');
    if (file.encoding) res.setHeader('Content-Encoding', file.encoding);
    res.end(file.body);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return { server, modules, url: 'http://127.0.0.1:' + server.address().port };
}

async function rendererPid(page, session) {
  const ids = new Set();
  const collect = ({ value }) => {
    for (const event of value) if (event.name === 'landscape-startup') ids.add(event.pid);
  };
  session.on('Tracing.dataCollected', collect);
  await session.send('Tracing.start', { categories: 'blink.user_timing' });
  await page.evaluate(() => { performance.mark('landscape-startup'); });
  const complete = once(session, 'Tracing.tracingComplete');
  await session.send('Tracing.end');
  await complete;
  session.off('Tracing.dataCollected', collect);
  assert.equal(ids.size, 1);
  return [...ids][0];
}

async function snapshot(session, browser, pid, memory) {
  const [{ metrics }, heap, { processInfo }, resident] = await Promise.all([
    session.send('Performance.getMetrics'), session.send('Runtime.getHeapUsage'), browser.send('SystemInfo.getProcessInfo'), memory.read(pid),
  ]);
  const renderer = processInfo.find(p => p.type === 'renderer' && p.id === pid);
  assert.ok(renderer);
  const m = Object.fromEntries(metrics.map(({ name, value }) => [name, value]));
  return {
    ...resident,
    cpuMs: renderer.cpuTime * 1000, threadMs: m.ThreadTime * 1000,
    heapBytes: heap.usedSize, backingBytes: heap.backingStorageSize,
  };
}

async function pixels(encoded) {
  const image = await createImageBitmap(await (await fetch('data:image/png;base64,' + encoded)).blob());
  const { width, height } = image;
  const canvas = new OffscreenCanvas(width, height);
  const ctx = canvas.getContext('2d');
  ctx.drawImage(image, 0, 0);
  image.close();
  const { data } = ctx.getImageData(width / 4, height / 4, width / 2, height / 2);
  let edges = 0;
  for (let i = 4; i < data.length; i += 4) {
    if (i % (width * 2) && Math.abs(data[i] - data[i-4]) + Math.abs(data[i+1] - data[i-3]) + Math.abs(data[i+2] - data[i-2]) > 60) edges++;
  }
  return { width, height, edges, fraction: edges * 4 / data.length };
}

async function withDeadline(event, label) {
  const failure = Promise.withResolvers();
  const deadline = setTimeout(() => failure.reject(Error('No ' + label)), 15000);
  try {
    return await Promise.race([event, failure.promise]);
  } finally {
    clearTimeout(deadline);
  }
}

async function measure(page, observer, browser, url, modules, cache, memory) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('requestfailed', request => errors.push(request.url()));
  page.on('response', response => {
    if (response.status() >= 400) errors.push(response.url());
  });
  await page.goto(url);
  await page.evaluate(async () => {
    await Promise.all([document.fonts.load('400 16px "Instrument Sans"'), document.fonts.load('400 16px "Martian Mono"')]);
    await document.fonts.ready;
    performance.clearResourceTimings();
  });
  const session = await page.context().newCDPSession(page);
  try {
    const pid = await rendererPid(page, session);
    await session.send('Performance.enable');
    const sample = () => snapshot(session, browser, pid, memory);
    const initial = Promise.withResolvers();
    const painted = Promise.withResolvers();
    let queue = Promise.resolve(), done = false;
    const frames = [];
    session.on('Page.screencastFrame', ({ metadata, data, sessionId }) => {
      queue = queue.then(async () => {
        await session.send('Page.screencastFrameAck', { sessionId });
        if (done) return;
        const stats = await observer.evaluate(pixels, data);
        frames.push({ swap: metadata.timestamp * 1000, ...stats });
        if (frames.length === 1) initial.resolve(stats);
        if (stats.fraction > minEdgeFraction) {
          done = true;
          painted.resolve(sha(Buffer.from(data, 'base64')));
        }
      }).catch(error => {
        if (frames.length) painted.reject(error);
        else initial.reject(error);
      });
    });
    await session.send('Page.startScreencast', { format: 'png' });
    const first = await withDeadline(initial.promise, 'initial frame');
    assert.ok(first.fraction < minEdgeFraction);
    const before = await sample();
    const load = await page.evaluate(async () => {
      const begin = performance.now();
      window.viewer = await window.aacLoadHologram();
      const ready = performance.now();
      const network = performance.getEntriesByType('resource').map(e => ({
        path: new URL(e.name).pathname, start: e.startTime - begin, end: e.responseEnd - begin,
        transfer: e.transferSize, encoded: e.encodedBodySize, decoded: e.decodedBodySize,
      }));
      return { start: performance.timeOrigin + begin, importMs: ready - begin, network };
    });
    const ready = await sample();
    const activation = await page.evaluate(() => {
      const begin = performance.now();
      const view = window.viewer.open('home', action => {
        if (action === 'failed') throw Error('Landscape failed to open');
      });
      const rows = [55, 82, 31].map((value, i) => ({
        id: String(i), profile: 'Reading ' + (i+1), cells: [{ key: 'week', hasValue: true, value }],
      }));
      view.update(JSON.stringify({ version: 3, sections: [{ id: 'meters', label: 'Usage', rows }] }));
      view.health('{}', '');
      view.show();
      return { start: performance.timeOrigin + begin, showMs: performance.now() - begin };
    });
    const hash = await withDeadline(painted.promise, 'painted landscape');
    const visible = await sample();
    await session.send('Page.stopScreencast');
    await queue;
    const controls = await page.evaluate(() => {
      const dialog = document.querySelector('.hx[open]');
      const canvas = dialog.querySelector('canvas');
      const value = key => dialog.querySelector('[data-ui="' + key + '"]').value;
      return { scene: dialog.dataset.kind, style: value('style'), fx: value('fx'), width: canvas.width, height: canvas.height,
        reading: dialog.querySelector('[data-ui="value"]').textContent };
    });
    assert.deepEqual(errors, []);
    assert.equal(controls.scene, 'skyline');
    assert.equal(controls.fx, 'intro');
    assert.equal(controls.style, 'cinematic');
    assert.equal(controls.reading, '55%');
    assert.deepEqual(load.network.map(n => n.path).sort(), ['hologram','acoustics','landscapes','scenery'].map(key => modules[key].path).sort());
    for (const n of load.network) {
      const module = Object.values(modules).find(m => m.path === n.path);
      assert.equal(n.encoded, module.encoded);
      assert.equal(n.decoded, module.decoded);
      assert.ok(cache === 'cold' ? n.transfer >= n.encoded : n.transfer === 0, JSON.stringify(n));
    }
    const frame = frames.at(-1);
    assert.ok(frame.swap >= activation.start && frame.width === viewport.width && frame.height === viewport.height);
    await page.addStyleTag({ content: '.hx canvas { visibility:hidden !important }' });
    const blank = await observer.evaluate(pixels, (await page.screenshot()).toString('base64'));
    assert.ok(blank.fraction < minEdgeFraction, JSON.stringify(blank));
    return { cache, pid, controls, before, ready, visible, network: load.network, importMs: load.importMs,
      showMs: activation.showMs, probeMs: activation.start - load.start - load.importMs,
      firstPaintMs: frame.swap - load.start, activationToPaintMs: frame.swap - activation.start, hash, frames: frames.map(f => ({ ...f, swap: f.swap - load.start })), blank };
  } finally {
    await session.detach();
  }
}

export const tests = {
  async 'Desktop Landscapes cold and cache-warm startup to first painted Skyline'(t) {
    const { server, modules, url } = await serve(resolve(t.args.ui || ui));
    const browser = await t.context.browser().newBrowserCDPSession();
    let memory;
    try {
      memory = createMemoryReader();
      await memory.read(process.pid);
      const rows = [];
      await t.newContext({ viewport, deviceScaleFactor: 1, reducedMotion: 'reduce', colorScheme: 'dark' });
      for (const cache of ['cold', 'warm']) {
        const page = await t.context.newPage();
        try {
          const row = await measure(page, t.page, browser, url, modules, cache, memory);
          rows.push(row);
          await t.check(cache + ' import, activation and painted scene', row.importMs > 0 && row.showMs > 0
            && row.ready.cpuMs > row.before.cpuMs && row.ready.threadMs > row.before.threadMs
            && row.ready.highWaterKiB > row.before.rssKiB && row.visible.highWaterKiB >= row.ready.highWaterKiB
            && row.visible.heapBytes > 0 && row.ready.backingBytes > 0, JSON.stringify(row));
          console.log('Startup', JSON.stringify(row));
        } finally {
          await page.close();
        }
      }
      assert.notEqual(rows[0].pid, rows[1].pid);
      assert.deepEqual(rows[0].controls, rows[1].controls);
      assert.equal(rows[0].hash, rows[1].hash);
      writeFileSync(join(t.run.dir, 'startup.json'), JSON.stringify({ platform: process.platform, modules, viewport, rows }));
    } finally {
      server.close();
      await Promise.all([memory?.close(), browser.detach()]);
    }
  },
};
