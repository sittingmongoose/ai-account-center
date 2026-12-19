import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const stamp = bytes => sha256(bytes).slice(0, 12);

function shellDigest(dir, manifest, workerTemplate) {
  const hash = createHash('sha256');
  const paths = manifest.files.map(file => file.path).filter(path => !path.startsWith(`pkg/${manifest.buildId}/`));
  for (const path of paths.sort()) {
    const bytes = path === 'sw.js' ? workerTemplate : readFileSync(join(dir, path));
    hash.update(path).update('\0').update(bytes).update('\0');
  }
  return hash.digest('hex');
}

export function stampPriorRenderer(dir) {
  const read = path => readFileSync(join(dir, path), 'utf8');
  const manifest = JSON.parse(read('ui-build-manifest.json'));
  const worker = read('sw.js');
  const precache = /var PRECACHE = (\[[^\]]*\]);/.exec(worker)?.[1];
  const template = worker.replace(manifest.shellBuildId, '__AAC_BUILD_ID__').replace(precache, '[/*__AAC_PRECACHE__*/]');
  if (!precache || shellDigest(dir, manifest, template) !== manifest.shell.sha256) {
    throw new Error('Cannot reproduce the packaged dashboard shell fingerprint');
  }
  const renderer = manifest.files.find(file => /^pkg\/[a-f0-9]{12}\/hologram\.mjs$/.test(file.path));
  const original = renderer.path;
  const source = read(original) + '\nexport const aacPriorRenderer = true;\n';
  const prior = `pkg/${stamp(source)}/hologram.mjs`;
  const html = read('app/index.html');
  const pageId = /data-aac-page="([a-f0-9]{12})"/.exec(html)?.[1];
  const page = html.replace(`data-aac-page="${pageId}"`, 'data-aac-page="{{PAGE_ID}}"');
  if (stamp(page) !== pageId || !page.includes(original) || !precache.includes(original)) {
    throw new Error('Expected a content-stamped page and precached Hologram renderer');
  }
  const recordings = /<meta name="aac-landscape-recordings"[^>]+>/.exec(page)?.[0];
  if (!recordings?.includes('/score-skyline.mp3')) throw new Error('Missing scene recordings');
  const changed = page.replace(original, prior).replace(recordings, '')
    .replace('<link rel="modulepreload"', recordings +
      '\n    <meta name="test-map" content="/pkg/0123456789ab/aac_web.js.map" />\n    <link rel="modulepreload"');
  mkdirSync(dirname(join(dir, prior)), { recursive: true });
  writeFileSync(join(dir, prior), source);
  unlinkSync(join(dir, original));
  renderer.path = prior;
  writeFileSync(join(dir, 'app/index.html'), changed.replace('{{PAGE_ID}}', stamp(changed)));
  manifest.shell.sha256 = shellDigest(dir, manifest, template);
  manifest.shellBuildId = manifest.shell.sha256.slice(0, 12);
  const paths = JSON.parse(precache.replace(original, prior));
  const packages = paths.filter(path => path.startsWith('/pkg/')).sort();
  const sorted = paths.map(path => path.startsWith('/pkg/') ? packages.shift() : path);
  writeFileSync(join(dir, 'sw.js'), template
    .replace('__AAC_BUILD_ID__', manifest.shellBuildId)
    .replace('[/*__AAC_PRECACHE__*/]', JSON.stringify(sorted)));
  for (const file of manifest.files) {
    if (![prior, 'app/index.html', 'sw.js'].includes(file.path)) continue;
    const bytes = readFileSync(join(dir, file.path));
    file.bytes = bytes.length;
    file.sha256 = sha256(bytes);
  }
  manifest.files.sort((a, b) => a.path < b.path ? -1 : a.path > b.path ? 1 : 0);
  manifest.precompressed = [];
  writeFileSync(join(dir, 'ui-build-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}
