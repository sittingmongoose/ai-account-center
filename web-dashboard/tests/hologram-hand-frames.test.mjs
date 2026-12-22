import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

for (const app of ['PhoneKit', 'ios-app']) {
  test(`${app} FaceTracker releases a kept camera frame at one point, as soon as hand tracking invalidates it`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/FaceTracker.swift`, import.meta.url), 'utf8');
    const writes = source.split('\n').map(line => line.trim()).filter(line => /\bkept = /.test(line));
    assert.deepEqual(writes, [
      'didSet { if !hands.keptValid { kept = nil } }',
      'kept = (timestamp, CIImage(cvPixelBuffer: buffer), image)',
      'kept = nil'
    ]);
    const owner = source.indexOf('private var hands = HandTracking() {\n        didSet { if !hands.keptValid { kept = nil } }\n    }');
    const handOff = source.indexOf('let earlier = kept\n        kept = nil\n        handTask = Task');
    assert.ok(owner >= 0 && handOff > owner);
  });

  test(`${app} FaceTracker replays a kept frame only with time left to deliver the search, and counts lateness when it delivers`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/FaceTracker.swift`, import.meta.url), 'utf8');
    const decided = source.indexOf('self?.hands.looksBack(before: observation, at: timestamp, finishing: observed + (observed - began)) == true');
    const replayed = source.indexOf('detector.inspect(earlier.captured, image: earlier.image)');
    assert.ok(decided >= 0 && decided < replayed);
    assert.equal(source.split('looksBack(').length, 2);
    const finished = source.indexOf('let finished = CACurrentMediaTime()');
    const counted = source.indexOf('HandTracking.fresh(timestamp, at: finished) ? "handFresh":"handLate"');
    assert.ok(finished >= 0 && counted > finished);
    assert.equal(/0\.18\b/.test(source), false);
  });

  test(`${app} FaceTracker counts every sighting after absence and how each replay ends: completed, failed or cancelled`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/FaceTracker.swift`, import.meta.url), 'utf8');
    const start = source.indexOf('            var preceding: (observation: HandObservation, at: TimeInterval)?\n');
    const end = source.indexOf('            guard !Task.isCancelled else {', start);
    assert.ok(start >= 0 && end > start);
    assert.equal(source.slice(start, end), [
      '            var preceding: (observation: HandObservation, at: TimeInterval)?',
      '            if let observation,',
      '               self?.hands.looksBack(before: observation, at: timestamp, finishing: observed + (observed - began)) == true {',
      '                if collect { self?.diagnostics["handEntry", default: 0] += 1 }',
      '                if let earlier {',
      '                    var look: HandObservation?',
      '                    if !Task.isCancelled { look = try? await detector.inspect(earlier.captured, image: earlier.image) }',
      '                    if let look { preceding = (look, earlier.timestamp) }',
      '                    if collect {',
      '                        let replay = look != nil ? "handLookback" : Task.isCancelled ? "handLookbackCancelled" : "handLookbackFailed"',
      '                        self?.diagnostics[replay, default: 0] += 1',
      '                    }',
      '                }',
      '            }',
      ''
    ].join('\n'));
    for (const key of ['handEntry', 'handLookback', 'handLookbackFailed', 'handLookbackCancelled', 'handCancelled']) {
      assert.equal(source.split(`"${key}"`).length, 2, key);
    }
  });

  test(`${app} FaceTracker reports a hand sample, the phone's Vision inference count, only for searches that ran Vision`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/FaceTracker.swift`, import.meta.url), 'utf8');
    assert.equal(source.split('self?.handSample').length, 2);
    assert.ok(source.includes('if observation?.acquisition != .gated, let sample = self?.handSample {'));
    assert.equal(source.split('sample((observed - began) * 1000, identified)').length, 2);
  });

  test(`${app} HandVision resets the live search only when the live search fails, never when a replay fails`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/HandVision.swift`, import.meta.url), 'utf8');
    const observe = source.slice(source.indexOf('    func observe('), source.indexOf('    func inspect('));
    const inspect = source.slice(source.indexOf('    func inspect('), source.indexOf('    private func resetState('));
    assert.ok(observe.length > 0 && inspect.length > 0);
    assert.equal(observe.split('try track(').length, 4);
    assert.equal(observe.split('perform(').length, 1);
    assert.equal(inspect.split('try perform(').length, 2);
    assert.equal(inspect.split('track(').length, 1);
    const tracking = source.slice(source.indexOf('    private func track('), source.indexOf('    private func perform('));
    assert.ok(tracking.includes('return try perform(input, orientation: orientation)') && tracking.includes('resetState()'));
  });

  test(`${app} HandVision makes one Core Image context per capture session and hands it to Vision only while the lab switch is on`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/HandVision.swift`, import.meta.url), 'utf8');
    const init = source.slice(source.indexOf('    private let request: VNDetectHumanHandPoseRequest'), source.indexOf('    func observe('));
    assert.ok(init.length > 0);
    for (const tap of [
      '        let routeChoice = ProcessInfo.processInfo.environment["LANDSCAPE_ROUTE"] ?? "default"',
      '        let sharedContext = LandscapeK5.launch.enabled("VISIONCTX")',
      '        request = detect',
      '        context = sharedContext ? CIContext() : nil',
      '        route = selected + (context == nil ? "" : ".ctx")'
    ]) assert.equal(init.split(tap).length, 2, tap);
    assert.equal(source.split('LandscapeK5.launch.enabled("VISIONCTX")').length, 2);
    assert.equal(source.split('CIContext').length, 3);
    assert.ok(source.includes('        detect.maximumHandCount = 2\n'));
    const perform = source.slice(source.indexOf('    private func perform('), source.indexOf('    private func extract('));
    assert.equal(perform, [
      '    private func perform(_ input: CIImage, orientation: CGImagePropertyOrientation) throws -> [VNHumanHandPoseObservation] {',
      '        if let context {',
      '            try VNImageRequestHandler(ciImage: input, orientation: orientation, options: [.ciContext: context]).perform([request])',
      '        } else {',
      '            try VNImageRequestHandler(ciImage: input, orientation: orientation).perform([request])',
      '        }',
      '        let observations = request.results ?? []',
      '        try audit?(observations)',
      '        return observations',
      '    }',
      '',
      ''
    ].join('\n'));
  });

  test(`${app} HandVision's switch-off path is the shipped handler call, reached by searches and replays alike`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/HandVision.swift`, import.meta.url), 'utf8');
    assert.equal(source.split('VNImageRequestHandler(ciImage: input, orientation: orientation)').length, 2);
    assert.equal(source.split('VNImageRequestHandler(').length, 3);
    assert.equal(source.split('context').length, 6);
    const tracking = source.slice(source.indexOf('    private func track('), source.indexOf('    private func perform('));
    assert.ok(tracking.includes('return try perform(input, orientation: orientation)'));
    const inspect = source.slice(source.indexOf('    func inspect('), source.indexOf('    private func resetState('));
    assert.equal(inspect.split('try perform(').length, 2);
  });
}
