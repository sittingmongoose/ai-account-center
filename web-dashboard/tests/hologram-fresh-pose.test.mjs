import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

const read = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const lines = source => source.split('\n').map(line => line.trim());
const swiftFiles = dir => readdirSync(new URL(`../../${dir}`, import.meta.url), { recursive: true })
  .filter(name => name.endsWith('.swift')).map(name => `${dir}/${name}`);

for (const app of ['PhoneKit', 'ios-app']) {
  test(`${app} FaceTracker gives ARKit the view layer in start unless unpaced frames are asked for`, () => {
    const source = read(`${app}/AAC/FaceTracker.swift`);
    assert.deepEqual(lines(source).filter(line => /\bunpacedFrames\b/.test(line)),
      ['var unpacedFrames = false', 'session.viewLayer = unpacedFrames ? nil : view.layer']);
    assert.deepEqual(lines(source).filter(line => /viewLayer/.test(line)),
      ['session.viewLayer = unpacedFrames ? nil : view.layer']);
    const start = source.indexOf('    func start(in view: UIView, gestures: Bool');
    const end = source.indexOf('\n    }\n', start);
    const body = source.slice(start, end);
    const delegate = body.indexOf('        session.delegate = self\n');
    const layer = body.indexOf('        session.viewLayer = unpacedFrames ? nil : view.layer\n');
    const configuration = body.indexOf('        let configuration = ARFaceTrackingConfiguration()\n');
    assert.ok(start >= 0 && delegate >= 0 && delegate < layer && layer < configuration);
  });
}

function productionSource(source) {
  const scopes = [];
  const active = [];
  for (const line of lines(source)) {
    if (/^#if\b/.test(line)) scopes.push(line === '#if LANDSCAPE_LAB');
    if (/^#else(?:if)?\b/.test(line)) scopes[scopes.length - 1] = false;
    if (line === '#endif') scopes.pop();
    if (!scopes.includes(true)) active.push(line);
  }
  assert.equal(scopes.length, 0);
  return active.join('\n');
}

test('the ship app never sets unpaced frames or holds a frame for a pose', () => {
  assert.doesNotMatch(read('ios-app/AAC.xcconfig') + read('ios-app/AAC.xcodeproj/project.pbxproj'), /\bLANDSCAPE_LAB\b/);
  assert.match(read('PhoneKit/AAC.xcconfig'), /^SWIFT_ACTIVE_COMPILATION_CONDITIONS\s*=.*\bLANDSCAPE_LAB\b/m);
  for (const file of swiftFiles('ios-app/AAC')) {
    const source = read(file);
    assert.equal(/unpacedFrames\s*=(?!=)/.test(source.replace('var unpacedFrames = false', '')), false, file);
    assert.doesNotMatch(productionSource(source), /freshPose|PoseCadence|DrawCosts|holdTimer|releaseHeld|drawSpare|costProbe|testPhases|DemoController/, file);
  }
});

test('the options app switches both experiments off by default and only from looks or the advanced menu', () => {
  const source = read('PhoneKit/AAC/AccountCenterApp.swift');
  const all = lines(source);
  assert.deepEqual(all.filter(line => /\bfreshPose\b\s*=(?!=)|\bfreshPose\.toggle\(\)/.test(line)), [
    'var freshPose = false { didSet { surface.freshPose = freshPose } }',
    'freshPose.toggle()',
    'if key == "freshPose" { freshPose = true }'
  ]);
  assert.deepEqual(all.filter(line => /\bunpacedFrames\b\s*=(?!=)|\bunpacedFrames\.toggle\(\)/.test(line)), [
    'var unpacedFrames = false { didSet { tracker.unpacedFrames = unpacedFrames } }',
    'unpacedFrames.toggle()',
    'if key == "unpacedFrames" { unpacedFrames = true }'
  ]);
  assert.ok(all.includes('if freshPose { row["freshPose"] = true }'));
  assert.ok(all.includes('if unpacedFrames { row["unpacedFrames"] = true }'));
  const viewStart = source.indexOf('    func viewMenuSections() -> [StudioMenuSection] {');
  const viewEnd = source.indexOf('    func shadingMenuSections() -> [StudioMenuSection] {', viewStart);
  assert.ok(viewStart >= 0 && viewEnd > viewStart);
  assert.equal(/freshPose|unpacedFrames/.test(source.slice(viewStart, viewEnd)), false);
  const advStart = source.indexOf('    func advancedMenuSections() -> [StudioMenuSection] {');
  const advEnd = source.indexOf('    func legacyExperimentsSections() -> [StudioMenuSection] {', advStart);
  assert.ok(advStart >= 0 && advEnd > advStart);
  const advBody = source.slice(advStart, advEnd);
  assert.ok(advBody.includes('freshPose.toggle()'));
  const toggle = advBody.indexOf('unpacedFrames.toggle()');
  const restart = advBody.indexOf('stopTracker()\n                        toggleTracking()', toggle);
  assert.ok(toggle >= 0 && restart > toggle && restart - toggle < 120);
});

test('the display holds a frame only on the fresh pose path and releases it on the pose or the deadline', () => {
  const source = read('PhoneKit/AAC/DisplayView.swift');
  assert.deepEqual(lines(source).filter(line => /\bfreshPose\b/.test(line)),
    ['var freshPose = false', 'if freshPose, !updates.poses.waiting, let bound = drawCosts.bound {']);
  assert.equal(source.split('hold(update, requested: requested, until: latest)').length, 2);
  assert.equal(source.split('releaseHeld()').length, 4);
  const callback = source.slice(source.indexOf('    func metalDisplayLink('), source.indexOf('    private func drawable('));
  assert.ok(callback.includes('let latest = update.targetTimestamp - bound / 1000'));
  assert.ok(callback.includes('render(update, link: link, requested: requested, dispatched: requested, state: state)'));
  assert.equal(/sleep|asyncAfter|Timer\(/.test(callback), false);
  const pose = source.slice(source.indexOf('    func pose('), source.indexOf('    func recenter()'));
  assert.ok(pose.includes('if held != nil { releaseHeld() } else { refresh() }'));
  const suspend = source.slice(source.indexOf('    private func suspend()'), source.indexOf('        preparing?.cancel()', source.indexOf('    private func suspend()')));
  assert.ok(suspend.includes('holdTimer?.cancel()') && suspend.includes('held = nil') && suspend.includes('drawing = false'));
});
