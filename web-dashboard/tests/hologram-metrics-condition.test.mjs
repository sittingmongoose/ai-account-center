import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const copies = ['PhoneKit/AAC/AccountCenterApp.swift', 'KitSource/AccountCenterApp.swift'];
const read = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const body = (source, signature) => {
  const start = source.indexOf(signature);
  assert.ok(start >= 0, `missing ${signature}`);
  return source.slice(start, source.indexOf('\n    }\n', start) + 6);
};
const lines = text => text.split('\n').map(line => line.trim()).filter(Boolean);
const count = (text, needle) => text.split(needle).length - 1;
const ordered = (text, needles) => {
  const at = needles.map(needle => text.indexOf(needle));
  assert.ok(at.every(index => index >= 0), `missing ${needles.filter((_, i) => at[i] < 0).join(', ')}`);
  assert.deepEqual([...at].sort((a, b) => a - b), at);
};

for (const copy of copies) {
  test(`${copy} writes battery level, battery state and output volume into every metrics row beside thermal and lowPower`, () => {
    const log = body(read(copy), '    func log(_ fields: Message) {');
    ordered(log, [
      'row["thermal"] = ProcessInfo.processInfo.thermalState.rawValue',
      'row["lowPower"] = ProcessInfo.processInfo.isLowPowerModeEnabled',
      'row.merge(deviceCondition) { _, reading in reading }',
      'guard JSONSerialization.isValidJSONObject(row) else { return }',
      'try? logFile?.write(contentsOf: Data((json(row) + "\\n").utf8))'
    ]);
    assert.equal(count(log, 'deviceCondition'), 1);
  });

  test(`${copy} enables battery monitoring once where the metrics writer starts and refreshes the readings from change events, not per row`, () => {
    const source = read(copy);
    const watch = body(source, '    func watchDeviceCondition() {');
    assert.equal(count(source, 'isBatteryMonitoringEnabled'), 1);
    assert.deepEqual(lines(watch), [
      'func watchDeviceCondition() {',
      'UIDevice.current.isBatteryMonitoringEnabled = true',
      'for event in [UIDevice.batteryLevelDidChangeNotification, UIDevice.batteryStateDidChangeNotification] {',
      'NotificationCenter.default.addObserver(self, selector: #selector(readDeviceCondition), name: event, object: nil)',
      '}',
      'volumeWatch = AVAudioSession.sharedInstance().observe(\\.outputVolume, options: [.new]) { @Sendable [weak self] _, _ in',
      'Task { @MainActor [weak self] in self?.readDeviceCondition() }',
      '}',
      'readDeviceCondition()',
      '}'
    ]);
    assert.equal(count(source, 'watchDeviceCondition()'), 2);
    assert.equal(count(source, '        logFile = try? FileHandle(forWritingTo: output)\n        watchDeviceCondition()\n'), 1);
    const log = body(source, '    func log(_ fields: Message) {');
    for (const reading of ['UIDevice', 'AVAudioSession', 'batteryLevel', 'batteryState', 'outputVolume', 'isBatteryMonitoringEnabled']) {
      assert.equal(count(log, reading), 0, `log reads ${reading} per row`);
    }
  });

  test(`${copy} writes the unknown battery level as null, names every battery state and reads the system output volume`, () => {
    const reader = body(read(copy), '    @objc func readDeviceCondition() {');
    assert.deepEqual(lines(reader), [
      '@objc func readDeviceCondition() {',
      'let device = UIDevice.current',
      'if device.batteryLevel >= 0 {',
      'deviceCondition["batteryLevel"] = device.batteryLevel',
      '} else {',
      'deviceCondition["batteryLevel"] = NSNull()',
      '}',
      'switch device.batteryState {',
      'case .unknown: deviceCondition["batteryState"] = "unknown"',
      'case .unplugged: deviceCondition["batteryState"] = "unplugged"',
      'case .charging: deviceCondition["batteryState"] = "charging"',
      'case .full: deviceCondition["batteryState"] = "full"',
      '@unknown default: deviceCondition["batteryState"] = "raw" + String(device.batteryState.rawValue)',
      '}',
      'deviceCondition["outputVolume"] = AVAudioSession.sharedInstance().outputVolume',
      '}'
    ]);
  });

  test(`${copy} keeps writing the existing metrics keys unchanged`, () => {
    const log = body(read(copy), '    func log(_ fields: Message) {');
    ordered(log, [
      'row["name"] = drawing',
      'row["run"] = activation',
      'row["now"] = CACurrentMediaTime()',
      'row["thermal"] = ProcessInfo.processInfo.thermalState.rawValue',
      'row["lowPower"] = ProcessInfo.processInfo.isLowPowerModeEnabled',
      'row["peak"] = screen.maximumFramesPerSecond',
      'row["headroom"] = screen.displayHeadroom.current',
      'row["potential"] = screen.potentialEDRHeadroom',
      'row["brightness"] = screen.brightness',
      'guard JSONSerialization.isValidJSONObject(row) else { return }'
    ]);
  });
}

test('the PhoneKit and KitSource copies read the device condition with the same code', () => {
  const [phone, kit] = copies.map(read);
  for (const signature of ['    func watchDeviceCondition() {', '    @objc func readDeviceCondition() {']) {
    assert.equal(body(phone, signature), body(kit, signature));
  }
});
