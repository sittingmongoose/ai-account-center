import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import test from 'node:test';

const root = new URL('../../', import.meta.url);
const read = path => readFileSync(new URL(path, root), 'utf8');
const mac = readdirSync(new URL('macos-landscapes/', root), { recursive: true })
  .filter(file => file.endsWith('.swift') && !/^checks[\\/]/.test(file))
  .map(file => read('macos-landscapes/' + file)).join('\n');

test('Mac interactive and benchmark capture share one typed built-in device input', () => {
  assert.equal(mac.match(/\.external\w*|\.continuityCamera|\.deskViewCamera|DiscoverySession|systemPreferredCamera|userPreferredCamera|LANDSCAPE_CAMERA_SOURCE/g), null);
  assert.equal(mac.match(/AVCaptureDeviceInput\s*\(/g)?.length, 1);
  assert.equal(mac.match(/AVCaptureDevice\.default\s*\(/g)?.length, 1);
  assert.match(mac, /let type = AVCaptureDevice\.DeviceType\.builtInWideAngleCamera/);
  assert.match(mac, /guard let camera = AVCaptureDevice\.default\(type, for: \.video, position: \.unspecified\),\s+accepts\(camera\.deviceType, connected: camera\.isConnected, suspended: camera\.isSuspended,\s+continuity: camera\.isContinuityCamera\) else \{ return nil \}/);
  assert.match(mac, /guard let camera = MacWebcam\.device\(\) else \{ throw LandscapeFailure\.unavailable \}/);
  assert.match(mac, /AVCaptureDeviceInput\(device: camera\)/);
});

test('Mac and Duo benchmarks use the same staged lean clock for fixed input and keep webcam timing separate', () => {
  const app = read('KitSource/AccountCenterApp.swift');
  const build = read('macos-landscapes/build.zsh');
  assert.match(build, /ReferenceLeanClock/);
  assert.match(read('macos-landscapes/checks/verify.zsh'), /LeanClockChecks/);
  for (const host of [mac, app]) {
    assert.match(host, /ReferenceLeanClock\(start:/);
    assert.match(host, /LeanPath\(/);
    assert.match(host, /referenceClock\?\.capture\(at:/);
    assert.match(host, /referenceClock\?\.record\(into: &row\)/);
    assert.match(host, /cameraSeat\(capture\), capture: capture, arrival: arrival/);
  }
});

test('the Mac build runs every kit check, and the release instructions name every check that runs by hand', () => {
  const build = read('macos-landscapes/build.zsh') + read('macos-landscapes/checks/verify.zsh');
  const guide = read('docs/user-guide.md');
  const list = folder => readdirSync(new URL(folder, root), { recursive: true }).map(file => folder + file.replaceAll('\\', '/'));
  const kit = list('KitSource/Checks/').filter(file => !build.includes(file));
  const scripts = [...list('macos-landscapes/checks/'), ...list('ios-app/Checks/')].filter(file => /\.z?sh$/.test(file)
    && !build.includes(file.replace('macos-landscapes', '$mac')) && !guide.includes(file));
  assert.deepEqual([...kit, ...scripts], []);
});

test('the scripts of the iPhone app run every one of its checks', () => {
  const folder = new URL('ios-app/Checks/', root);
  const files = readdirSync(folder, { recursive: true }).map(file => file.replaceAll('\\', '/'));
  const programs = files.filter(file => /(^|\/)main\.swift$/.test(file) || file.endsWith('.swift') && /^@main$/m.test(readFileSync(new URL(file, folder), 'utf8')));
  const scripts = files.filter(file => file.endsWith('.zsh')).map(file => readFileSync(new URL(file, folder), 'utf8'));
  const runs = file => scripts.some(script => {
    const checks = script.match(/^checks=\$PWD\/ios-app\/Checks\/?(.*)$/m)?.[1];
    return checks != null && [...script.matchAll(/"\$checks"?\/([\w*/]+\.swift)/g)]
      .some(([, name]) => new RegExp('^' + [checks, name].filter(Boolean).join('/').replaceAll('.', '\\.').replaceAll('*', '\\w*') + '$').test(file));
  });
  assert.ok(programs.length > 2);
  assert.deepEqual(programs.filter(file => !runs(file)), []);
});

test('a folded tour records the actual reserved scene area alongside each device geometry', () => {
  for (const host of [read('KitSource/AccountCenterApp.swift'), read('macos-landscapes/MacTour.swift')]) {
    assert.ok(host.includes('"sceneBounds": size'), 'log the same scene size used for layout');
    assert.ok(host.includes('"size": size, "config": config'));
  }
});

test('uncapped Mac runs carry the selected glass and real output size through to the renderer', () => {
  const host = read('macos-landscapes/MacTour.swift').split('func capacity(')[1].split('func json(')[0];
  const trial = read('KitSource/AccountCenterApp.swift').split('struct CapacityTrial {')[1].split('\n}\n')[0];
  assert.match(host, /surface\.panel\.nativePixels/);
  assert.match(host, /usesPanel \? CapacityTrial\.Panel\(width: Int\(pixels\.width\), height: Int\(pixels\.height\), layout: makeLayout\(\)\) : nil/);
  assert.match(host, /CapacityTrial\.run\(.*panel: panel\)/);
  assert.match(trial, /panel\?\.width \?\? 1878, height = panel\?\.height \?\? 2670/);
  assert.match(trial, /hinge: panel == nil \? 0\.5 : nil/);
  assert.match(trial, /if let layout = panel\?\.layout \{\s+try renderer\.scene\.configure\(layout\)/);
  assert.match(trial, /"regions":frame\.regions\.count/);
  assert.match(trial, /"outputWidth":frame\.outputWidth,"outputHeight":frame\.outputHeight/);
  assert.match(trial, /"poseHz":poseHz/);
});

test('The Mac bundle requires a distinct device type for Continuity Camera', () => {
  assert.match(read('macos-landscapes/Info.plist'), /<key>NSCameraUseContinuityCameraDeviceType<\/key>\s*<true\/>/);
});

test('Mac Follow cannot redirect through a picker, shortcut, phone launch or benchmark override', () => {
  assert.equal(mac.match(/AAC_MAC_PHONE_ID|MacPhone|MacMotionSource|FaceLink|devicectl|\.phone\b|iPhone|chooseCamera|pickCamera|selectedCamera/g), null);
  assert.match(mac, /guard AVCaptureDevice\.authorizationStatus\(for: \.video\) == \.authorized else/);
  assert.match(mac, /tracker\.start\(in: surface, gestures: allowHands/);
  assert.match(mac, /tracker\.configureHands\(handsOn\)/);
  assert.match(mac, /tracker\.configureHands\(allowHands\)/);
  assert.match(mac, /info\["trackingSource"\] = "mac"/);
});

test('Mac Follow runs only while somebody can see the display', () => {
  assert.match(mac, /if audience\.canWatch && !waitingForPanel && NSApp\.isActive && window\.isVisible && window\.isKeyWindow \{\s+controller\.resume\(\)\s+\} else \{\s+controller\.suspend\(\)/);
  assert.equal(mac.match(/controller\??\.resume\(\)/g).length, 1);
});

test('the Mac app calls itself everywhere by the name that System Settings lists', () => {
  const name = read('macos-landscapes/Info.plist').match(/<key>CFBundleName<\/key>\s*<string>([^<]+)</)[1];
  assert.deepEqual(mac.match(/"[^"\n]*\bLandscapes\b[^"\n]*"/g).filter(text => !text.includes(name)), []);
});

test('standalone Duo and iPhone launches retain local tracking and camera diagnostics without the Mac bridge', () => {
  const app = read('KitSource/AccountCenterApp.swift');
  assert.equal(app.match(/FaceLink|PhoneTracking|LANDSCAPE_FACE_LINK/g), null);
  assert.match(app, /WindowGroup \{\s+if GradeTrial\.requested/);
  assert.match(app, /LandscapeHost\(\)\.ignoresSafeArea\(\)\.statusBarHidden\(\)/);
  assert.match(app, /tracker\.start\(in: surface, gestures: allowHands/);
  assert.match(app, /Camera & Pose Diagnostics/);
  for (const path of ['KitSource/stage.mjs', 'macos-landscapes/build.zsh', 'macos-landscapes/checks/metal.zsh', 'macos-landscapes/checks/verify.zsh']) {
    assert.doesNotMatch(read(path), /FaceLink|PhoneTracking|MacPhone/, path);
  }
});
