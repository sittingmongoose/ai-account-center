import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { Script } from 'node:vm';
import { sampleTour } from '../../ios-app/Checks/Metal/Samples.mjs';

const source = fileURLToPath(new URL('../../', import.meta.url));
const read = file => readFileSync(file, 'utf8');
const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const files = dir => readdirSync(dir, { recursive: true, withFileTypes: true })
  .filter(entry => entry.isFile()).map(entry => join(entry.parentPath, entry.name).slice(dir.length + 1)).sort();
const snapshot = dir => files(dir).map(name => [name, sha(readFileSync(join(dir, name)))]);

function checkout(t) {
  const root = mkdtempSync(join(tmpdir(), 'AAC Landscapes '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const name of ['KitSource', 'ios-app/AAC', 'ios-app/AAC.xcconfig', 'ios-app/Info.plist',
    'ios-app/DebugLoopback.plist', 'ios-app/Renderer', 'ios-app/Checks/Metal/Samples.mjs',
    'web-dashboard/tests/browser/optics/samples.js', 'web-dashboard/hologram']) {
    cpSync(join(source, name), join(root, name), { recursive: true });
  }
  const phone = join(root, 'PhoneKit');
  function stage(args = [], cwd = root, error) {
    const result = spawnSync('bun', [join(root, 'KitSource/stage.mjs'), ...args], { cwd, encoding: 'utf8' });
    assert.ifError(result.error);
    if (error) {
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, error);
    } else {
      assert.equal(result.status, 0, result.stderr);
    }
    assert.deepEqual(readdirSync(root).filter(name => name.startsWith('.phonekit-')), []);
  }
  return { root, phone, stage };
}

test('PhoneKit stages the shared app, tests and installed tour identically from any working directory', t => {
  const { root, phone, stage } = checkout(t);
  const ios = join(root, 'ios-app');
  const kit = join(root, 'KitSource');
  const original = snapshot(ios);
  stage();
  const first = snapshot(phone);
  const app = join(phone, 'AAC');
  for (const file of files(join(ios, 'AAC'))) {
    const owner = file === 'AccountCenterApp.swift' ? kit : join(ios, 'AAC');
    assert.ok(readFileSync(join(owner, file)).equals(readFileSync(join(app, file))), file);
  }
  for (const file of readdirSync(kit).filter(name => name.endsWith('.swift'))) {
    assert.ok(readFileSync(join(kit, file)).equals(readFileSync(join(app, file))), file);
  }
  assert.deepEqual(snapshot(join(phone, 'Tests')), snapshot(join(kit, 'Tests')));
  const swift = files(app).filter(name => name.endsWith('.swift')).map(name => read(join(app, name))).join('\n');
  assert.equal(swift.match(/^@main\b/gm)?.length, 1);
  for (const hook of ['var handSample:', 'var findingSight =', 'var halfSpan:', 'var diagnostics =', 'var studioAudio =']) {
    assert.equal(swift.split(hook).length, 2, hook);
  }
  const tour = JSON.parse(read(join(app, 'tour.json')));
  const samples = JSON.parse(read(join(phone, 'samples.json')));
  assert.equal(tour.seconds, 8);
  assert.equal(tour.updates.length, 3);
  assert.equal(read(join(app, 'tour.json')), JSON.stringify(sampleTour(JSON.parse(read(join(kit, 'reel.json'))))));
  assert.deepEqual(tour.scenes, JSON.parse(read(join(kit, 'reel.json'))).scenes);
  for (const group of [samples, tour.samples, ...tour.updates]) {
    assert.deepEqual(Object.keys(group).sort(), tour.scenes.map(scene => scene.kind).sort());
  }
  writeFileSync(join(app, 'obsolete.swift'), 'struct Obsolete {}');
  stage(['--variant', 'options'], kit);
  assert.deepEqual(snapshot(phone), first);
  const config = () => read(join(phone, 'AAC.xcconfig'));
  assert.match(config(), /^SWIFT_ACTIVE_COMPILATION_CONDITIONS\s*=.*\bLANDSCAPE_LAB\b/m);
  assert.match(config(), /^PRODUCT_BUNDLE_IDENTIFIER = com\.sittingmongoose\.AACLandscapeTest\.options$/m);
  assert.match(config(), /^INFOPLIST_KEY_CFBundleDisplayName = AAC 3D options$/m);
  stage(['--variant', 'standard', '--name', 'AAC Landscapes']);
  assert.match(config(), /^PRODUCT_BUNDLE_IDENTIFIER = com\.sittingmongoose\.AACLandscapeTest$/m);
  assert.match(config(), /^INFOPLIST_KEY_CFBundleDisplayName = AAC Landscapes$/m);
  assert.match(config(), /^SWIFT_ACTIVE_COMPILATION_CONDITIONS\s*=.*\bLANDSCAPE_LAB\b/m);
  assert.deepEqual(snapshot(ios), original);
});

test('PhoneKit bundles both sound engines and the complete recording library offline', t => {
  const { phone, stage } = checkout(t);
  stage();
  const app = join(phone, 'AAC');
  const html = read(join(app, 'Studio.html'));
  const scripts = [...html.matchAll(/<script>([\s\S]+?)<\/script>/gi)];
  assert.equal(scripts.length, 1);
  assert.match(scripts[0][1], /landscapeSound/);
  assert.doesNotThrow(() => new Script(scripts[0][1]));
  const context = {};
  new Script(read(join(app, 'DuoSound.jsbundle'))).runInNewContext(context);
  const { send, manifest } = context.duoSound;
  const reels = JSON.parse(manifest);
  assert.equal(reels.length, 17);
  const swift = read(join(app, 'AccountCenterApp.swift'));
  for (const { url, bytes } of reels) {
    const recording = readFileSync(join(app, basename(url)));
    assert.equal(recording.length, bytes);
    const digest = sha(recording).slice(0, 12);
    assert.equal(url, '/pkg/' + digest + '/' + basename(url));
    assert.ok(swift.includes('"studioaudio://local' + url + '": "' + digest + '"'), url);
  }
  assert.deepEqual([...send({}, 0, 0)], [0]);
  const packet = send({ place: 'skyline', mix: { music: true, ambience: true, sounds: true } }, 1, 0);
  assert.ok(packet[0] > 0);
});

test('a bad variant, unsafe name or damaged recording leaves the last working build intact', t => {
  const { root, phone, stage } = checkout(t);
  mkdirSync(phone);
  writeFileSync(join(phone, 'manual.swift'), 'struct Manual {}');
  stage([], root, /PhoneKit is not a staged build/);
  assert.equal(read(join(phone, 'manual.swift')), 'struct Manual {}');
  rmSync(phone, { recursive: true });
  stage();
  const before = snapshot(phone);
  stage(['--variant', 'other'], root, /Choose --variant/);
  stage(['--name', 'Invalid\nPRODUCT_BUNDLE_IDENTIFIER = other'], root, /Invalid sample display name/);
  const file = join(root, 'web-dashboard/hologram/recordings/touch.mp3');
  const recording = readFileSync(file);
  recording[0] ^= 1;
  writeFileSync(file, recording);
  stage([], root, /Invalid recording touch.mp3/);
  assert.deepEqual(snapshot(phone), before);
});

test('both iOS projects build the same native resources without embedding signing choices', () => {
  const project = root => read(join(source, root, 'AAC.xcodeproj/project.pbxproj'));
  const production = project('ios-app');
  const sample = project('KitSource');
  const common = read(join(source, 'ios-app/AAC.xcconfig'));
  const buildPhase = text => text.slice(text.indexOf('isa = PBXShellScriptBuildPhase;'), text.indexOf('};', text.indexOf('isa = PBXShellScriptBuildPhase;')));
  assert.match(buildPhase(production), /scripts\/hologram\/metal\/pack\.mjs/);
  assert.deepEqual(buildPhase(sample), buildPhase(production));
  assert.match(sample, /productType\s*=\s*"com\.apple\.product-type\.bundle\.ui-testing"/);
  assert.doesNotMatch(sample + common, /\/Users\/|\/Volumes\/|DEVELOPMENT_TEAM|CODE_SIGN|PROVISIONING_PROFILE/);
  assert.match(common, /^PRODUCT_BUNDLE_IDENTIFIER = com\.sittingmongoose\.AIAccountCenter$/m);
  assert.match(common, /^INFOPLIST_KEY_CFBundleDisplayName = AI Account Center$/m);
  assert.match(common, /^SWIFT_OBJC_BRIDGING_HEADER = AAC\/DuoMixer\.h$/m);
  assert.match(read(join(source, 'ios-app/AAC/DuoMixer.h')), /#include "Metal\/aac_kernel\.h"/);
  assert.match(common, /^CLANG_CXX_LANGUAGE_STANDARD = c\+\+17$/m);
  assert.match(common, /^OTHER_CPLUSPLUSFLAGS = .* -O3 -ffp-contract=off -fno-fast-math$/m);
});
