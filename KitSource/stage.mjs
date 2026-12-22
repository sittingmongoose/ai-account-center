import { createHash } from 'node:crypto';
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { sampleCharts, sampleTour } from '../ios-app/Checks/Metal/Samples.mjs';
import { reels } from '../web-dashboard/hologram/recordings.js';

const root = fileURLToPath(new URL('../', import.meta.url));
const kit = join(root, 'KitSource');
const ios = join(root, 'ios-app');
const output = join(root, 'PhoneKit');
const marker = '.aac-staged';
const read = path => readFileSync(path, 'utf8');
const variants = new Map([
  ['options', ['com.sittingmongoose.AACLandscapeTest.options', 'AAC 3D options']],
  ['standard', ['com.sittingmongoose.AACLandscapeTest', 'AAC 3D']],
]);

function settings() {
  const { values } = parseArgs({
    args: process.argv.slice(2),
    options: { variant: { type: 'string', default: 'options' }, name: { type: 'string' } },
  });
  if (!variants.has(values.variant)) throw Error('Choose --variant options or --variant standard');
  const [id, title] = variants.get(values.variant);
  const name = values.name ?? title;
  if (!/^[\p{L}\p{M}\p{N} ._()+-]+$/u.test(name) || !name.trim()) throw Error('Invalid sample display name');
  return [
    '#include "../ios-app/AAC.xcconfig"',
    'PRODUCT_BUNDLE_IDENTIFIER = ' + id,
    'INFOPLIST_KEY_CFBundleDisplayName = ' + name,
    'SWIFT_ACTIVE_COMPILATION_CONDITIONS = $(inherited) LANDSCAPE_LAB DUO_AUDIO_TRIAL',
    '',
  ].join('\n');
}

async function bundle(entry) {
  const result = await Bun.build({
    entrypoints: [entry], target: 'browser', format: 'iife', minify: true,
    sourcemap: 'none', splitting: false, write: false,
  });
  if (!result.success || result.outputs.length !== 1) throw new AggregateError(result.logs, 'Cannot bundle ' + entry);
  return result.outputs[0].text();
}

async function audio(app) {
  const studio = await bundle(join(kit, 'Studio.js'));
  const native = await bundle(join(ios, 'Renderer/native-sound.js'));
  const parts = read(join(kit, 'Studio.html')).split('<script></script>');
  if (parts.length !== 2 || /<\/script/i.test(studio)) throw Error('Invalid script boundary');
  if (/\b(?:window|document|AudioContext|fetch|setTimeout)\b/.test(native)) throw Error('Web API in native audio plan');
  writeFileSync(join(app, 'Studio.html'), parts[0] + '<script>' + studio + '</script>' + parts[1]);
  writeFileSync(join(app, 'DuoSound.jsbundle'), native);
  for (const { url, bytes } of [reels.sounds, ...Object.values(reels.ambience), ...Object.values(reels.music)]) {
    const file = basename(url);
    const data = readFileSync(join(root, 'web-dashboard/hologram/recordings', file));
    const digest = createHash('sha256').update(data).digest('hex').slice(0, 12);
    if (bytes !== data.length || url !== '/pkg/' + digest + '/' + file) throw Error('Invalid recording ' + file);
    writeFileSync(join(app, file), data);
  }
}

async function prepare(stage, config) {
  const app = join(stage, 'AAC');
  const shared = join(ios, 'AAC');
  cpSync(shared, app, { recursive: true, filter: path => path !== join(shared, 'AccountCenterApp.swift') });
  for (const file of ['AccountCenterApp.swift', 'FoldSurveyGrid.swift', 'ReferenceLeanClock.swift', 'StudioAudio.swift', 'LandscapeLooks.swift', 'LabProcessCounters.swift']) copyFileSync(join(kit, file), join(app, file));
  for (const file of ['Info.plist', 'DebugLoopback.plist']) copyFileSync(join(ios, file), join(stage, file));
  for (const file of ['Tests', 'AAC.xcodeproj/project.pbxproj', 'AAC.xcodeproj/xcshareddata/xcschemes']) {
    cpSync(join(kit, file), join(stage, file), { recursive: true });
  }
  writeFileSync(join(stage, 'AAC.xcconfig'), config);
  writeFileSync(join(stage, 'samples.json'), JSON.stringify(sampleCharts()));
  const tour = sampleTour(JSON.parse(read(join(kit, 'reel.json'))));
  writeFileSync(join(app, 'tour.json'), JSON.stringify(tour));
  await audio(app);
  writeFileSync(join(stage, '.gitignore'), '*\n');
  writeFileSync(join(stage, marker), 'KitSource/stage.mjs\n');
}

const config = settings();
const work = mkdtempSync(join(root, '.phonekit-'));
const stage = join(work, 'next');
const previous = join(work, 'previous');
try {
  mkdirSync(stage);
  await prepare(stage, config);
  if (existsSync(output)) {
    if (!lstatSync(output).isDirectory() || !existsSync(join(output, marker))) throw Error('PhoneKit is not a staged build');
    renameSync(output, previous);
  }
  try {
    renameSync(stage, output);
  } catch (error) {
    if (existsSync(previous)) renameSync(previous, output);
    throw error;
  }
  rmSync(previous, { recursive: true, force: true });
  console.log('Staged PhoneKit/AAC.xcodeproj (Landscapes)');
} finally {
  if (!existsSync(previous)) rmSync(work, { recursive: true, force: true });
}
