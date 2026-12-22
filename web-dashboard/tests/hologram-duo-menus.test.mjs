import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const app = read('KitSource/AccountCenterApp.swift');
const uiTests = read('KitSource/Tests/LandscapeTests.swift');
const mac = read('macos-landscapes/MacTour.swift');
const looks = read('KitSource/LandscapeLooks.swift');

test('lens, format and scene measurements share the opt-in console transfer without losing UI completion', () => {
  const survey = sliceBetween(app, 'await measureFormats()', 'titleView.accessibilityIdentifier = "Camera optics"');
  assert.ok(survey.includes('finishMetrics()'));
  const lens = sliceBetween(app, 'if config["LANDSCAPE_INNER"]', 'titleView.text = "Lens measurements complete"');
  assert.ok(lens.includes('finishMetrics()'));
  const complete = app.slice(app.indexOf('log(["complete": name, "presentations":'));
  assert.ok(complete.includes('finishMetrics()'));
  const transfer = sliceBetween(app, 'func finishMetrics()', 'func relay(_ url: URL)');
  assert.match(transfer, /logFile\?\.synchronize\(\)\s+if config\["LANDSCAPE_CONSOLE"\] == "1" \{\s+relay\(URL\.documentsDirectory\.appendingPathComponent\("metrics\.jsonl"\)\)/);
});

test('folded Mac benchmarks and phone menus render the same selected glass and depth layers', () => {
  for (const source of [mac, app]) {
    assert.match(source, /LandscapeLooks\.keys\(config\)/);
    assert.match(source, /looks\.apply\(to: &config, share:/);
  }
  for (const file of ['KitSource/stage.mjs', 'macos-landscapes/build.zsh', 'macos-landscapes/checks/metal.zsh']) {
    assert.ok(read(file).includes('LandscapeLooks.swift'), file);
  }
});

function sliceBetween(source, startNeedle, endNeedle) {
  const start = source.indexOf(startNeedle);
  const end = source.indexOf(endNeedle, start);
  assert.ok(start >= 0 && end > start, `Missing range: ${startNeedle} .. ${endNeedle}`);
  return source.slice(start, end);
}

test('single menu owner replaces legacy flat UIAlertController and context-menu hour list', () => {
  assert.equal(/UIAlertController/.test(app), false);
  assert.equal(/\bStudioHourButton\b/.test(app), false);
  assert.equal(/\bfunc choose\(/.test(app), false);
  assert.equal(/\bshowsMenuAsPrimaryAction\b/.test(app), false);
  assert.ok(app.includes('final class StudioMenuHostController: UINavigationController'));
  assert.ok(app.includes('final class StudioMenuPageController: UIViewController'));
  assert.ok(app.includes('final class StudioHourPickerController: UIViewController'));
});

test('everyday View menu excludes failed experiments and diagnostics while preserving defaults and preferences', () => {
  assert.ok(app.includes('static let usual = HeadTravel.middle'));
  assert.ok(app.includes('var travelSetting = HeadTravel.usual'));
  assert.ok(app.includes('var looks = LandscapeLooks.folded()'));
  assert.ok(app.includes('looks = LandscapeLooks.folded(keys)'));
  assert.ok(looks.includes('static let foldedGlass = "margin"'));
  assert.ok(looks.includes('var glassLook = ""'));
  assert.ok(looks.includes('var depthLooksOn = Set<String>()'));
  assert.ok(app.includes('var displayMode = "auto"'));
  assert.ok(app.includes('var policy = 0'));
  assert.ok(app.includes('var chosenEye = 3'));
  assert.ok(app.includes('var reversed = false'));

  const everydayGlass = sliceBetween(looks, 'static let everydayGlassLooks:', 'static let legacyGlassLooks:');
  assert.ok(app.includes('LandscapeLooks.everydayGlassLooks.map'));
  assert.ok(everydayGlass.indexOf('"margin"') < everydayGlass.indexOf('"rim"'));
  assert.equal(/lattice|dots/i.test(everydayGlass), false);

  const workingDepth = sliceBetween(looks, 'static let workingDepthLooks:', 'static let legacyDepthLooks:');
  assert.ok(app.includes('LandscapeLooks.workingDepthLooks.map'));
  assert.ok(workingDepth.includes('"paneShadows"'));
  assert.ok(workingDepth.includes('"contactShading"'));
  assert.ok(workingDepth.includes('"closeupBase"'));
  assert.equal(/midGlass|deepSpace/.test(workingDepth), false);

  assert.ok(app.includes('static let menuOrder: [HeadTravel] = [.gentle, .middle, .balanced, .measured]'));

  const viewBody = sliceBetween(app, 'func viewMenuSections() -> [StudioMenuSection] {', 'func shadingMenuSections() -> [StudioMenuSection] {');
  assert.equal(/lattice|midGlass|deepSpace|freshPose|unpacedFrames|evenTravel/.test(viewBody), false);
  assert.ok(viewBody.includes('View.Shading'));
  assert.ok(viewBody.includes('View.Quality'));
  assert.ok(viewBody.includes('View.Advanced'));

  const legacyBody = sliceBetween(app, 'func legacyExperimentsSections() -> [StudioMenuSection] {', 'func trackingMenuSections() -> [StudioMenuSection] {');
  assert.ok(legacyBody.includes('legacyGlassLooks'));
  assert.ok(legacyBody.includes('legacyDepthLooks'));
  assert.ok(legacyBody.includes('Legacy.Reset'));
  assert.ok(legacyBody.includes('setTravel(travelSetting == .steady ? .usual : .steady)'));
});

test('Atlantic Light hours use 4 compact 6-hour period tabs and quick stepping without overlapping title', () => {
  const periodBlock = sliceBetween(app, 'enum HourPeriod:', 'enum StudioMenuAccessory');
  assert.ok(periodBlock.includes('case night, morning, afternoon, evening'));
  assert.ok(periodBlock.includes('0...5') && periodBlock.includes('6...11') && periodBlock.includes('12...17') && periodBlock.includes('18...23'));

  const displayClockBody = sliceBetween(app, 'func displayClock(_ selected: String?) {', 'func chooseHour(_ col: Int) {');
  assert.equal(displayClockBody.includes('Tap a crystal to set the hour'), false);
  assert.ok(app.includes('func chooseHour(_ col: Int)'));
  assert.ok(app.includes('func stepHour(_ delta: Int)'));
});

test('calibration and menu re-selection avoid accidental restarts and setting loss', () => {
  const useStudioBody = sliceBetween(app, 'func useStudio(_ on: Bool) {', 'func arrangeLab(compact: Bool) {');
  assert.ok(useStudioBody.includes('guard setup && version > 0 else'));
  assert.ok(useStudioBody.includes('displayClock(selectedReading[drawing])'));
  assert.ok(useStudioBody.includes('resumeSoundAfterCalibrate'));

  assert.ok(app.includes('func selectScene(_ newIndex: Int) {\n        guard (0..<sequence.count).contains(newIndex), newIndex != index else { return }'));
  assert.ok(app.includes('func setTravel(_ setting: HeadTravel) {\n        guard travelSetting != setting else { return }'));
  assert.ok(app.includes('func setGlassLook(_ key: String) {\n        guard looks.glassLook != key else { return }'));
  assert.ok(app.includes('func setDisplayMode(_ mode: String) {\n        guard displayMode != mode else { return }'));
  assert.ok(app.includes('func setPolicy(_ nextPolicy: Int) {\n        guard (0..<policies.count).contains(nextPolicy), policy != nextPolicy else { return }'));
  assert.ok(app.includes('func setReversed(_ value: Bool) {\n        guard reversed != value else { return }'));
  assert.ok(app.includes('func selectViewingEye(_ choice: Int) {\n        guard chosenEye != choice else { return }'));
});

test('layout respects horizontal and vertical safe areas and adapts bars on narrow phones', () => {
  const layoutBody = sliceBetween(app, 'override func viewDidLayoutSubviews() {', 'func measureFormats() async {');
  assert.ok(layoutBody.includes('view.safeAreaInsets.left') && layoutBody.includes('view.safeAreaInsets.right'));
  assert.ok(layoutBody.includes('view.safeAreaInsets.top') && layoutBody.includes('view.safeAreaInsets.bottom'));
  assert.ok(layoutBody.includes('arrangeDepthBar(compact: compactDepth)'));
  assert.ok(layoutBody.includes('arrangeLab(compact: compactLab)'));

  const sightBody = sliceBetween(app, 'func layoutSight() {', 'func chooseSight(_ choice: Int) {');
  assert.ok(sightBody.includes('view.safeAreaInsets.left') && sightBody.includes('view.safeAreaInsets.right'));
});

test('install-audio.mjs integration anchors and LandscapeTests compatibility remain intact', () => {
  for (const anchor of [
    '    var soundKit: WKWebView?',
    '        configuration.setURLSchemeHandler(RecordShelf(), forURLScheme: "studioaudio")',
    '        kit.scrollView.isScrollEnabled = false',
    '        if let motion = fields["motion"] as? Message { return applyMotion(motion, fields) }',
    '        soundKit?.callAsyncJavaScript("window.landscapeSound(packet)"',
    '            if soundOn { info["audioFrames"] = soundFrames }',
  ]) {
    assert.equal(app.split(anchor).length, 2, `Expected exactly one install-audio anchor: ${anchor}`);
  }
  assert.ok(uiTests.includes('LANDSCAPE_MENUS'));
  assert.ok(uiTests.includes('verifyMenus'));
  for (const preserved of ['LANDSCAPE_OPTICS', 'LANDSCAPE_RIM', 'LANDSCAPE_LAB', 'LANDSCAPE_TOUCH']) {
    assert.ok(uiTests.includes(preserved));
  }
});
