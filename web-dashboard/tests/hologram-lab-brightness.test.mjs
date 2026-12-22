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

for (const copy of copies) {
  test(`${copy} sets the screen brightness from LANDSCAPE_BRIGHTNESS once the window has a screen, only from 0.5 to 1.0, with one error row otherwise`, () => {
    const apply = body(read(copy), '    func applyLabBrightness() {');
    assert.deepEqual(lines(apply), [
      'func applyLabBrightness() {',
      'guard !brightnessChecked, let text = config["LANDSCAPE_BRIGHTNESS"], let screen = view.window?.windowScene?.screen else { return }',
      'brightnessChecked = true',
      'guard let level = Double(text), (0.5...1.0).contains(level) else {',
      'log(["error": "LANDSCAPE_BRIGHTNESS " + text + " is not a level from 0.5 to 1.0"])',
      'return',
      '}',
      'foundBrightness = (screen, screen.brightness)',
      'screen.brightness = CGFloat(level)',
      'for event in [UIApplication.didEnterBackgroundNotification, UIApplication.willTerminateNotification] {',
      'NotificationCenter.default.addObserver(self, selector: #selector(restoreLabBrightness), name: event, object: nil)',
      '}',
      '}'
    ]);
  });

  test(`${copy} restores the brightness it found, once`, () => {
    const source = read(copy);
    assert.deepEqual(lines(body(source, '    @objc func restoreLabBrightness() {')), [
      '@objc func restoreLabBrightness() {',
      'guard let found = foundBrightness else { return }',
      'foundBrightness = nil',
      'found.screen.brightness = found.level',
      '}'
    ]);
    assert.equal(count(source, '.brightness = '), 2);
    assert.equal(count(source, '    private var foundBrightness: (screen: UIScreen, level: CGFloat)?\n'), 1);
    assert.equal(count(source, '    private var brightnessChecked = false\n'), 1);
  });

  test(`${copy} applies at the first appearance and restores at every end of a run, on leaving the foreground and at termination`, () => {
    const source = read(copy);
    assert.equal(count(source, 'applyLabBrightness()'), 2);
    assert.equal(count(source, '        super.viewDidAppear(animated)\n        applyLabBrightness()\n'), 1);
    assert.deepEqual(lines(body(source, '    func relay(_ url: URL) -> Never {')).slice(0, 2), ['func relay(_ url: URL) -> Never {', 'restoreLabBrightness()']);
    assert.deepEqual(lines(body(source, '    func fail(_ message: String) {')).slice(-4), ['operations?.cancel()', 'restoreLabBrightness()', 'UIApplication.shared.isIdleTimerDisabled = false', '}']);
    assert.equal(count(source, '            UIApplication.shared.isIdleTimerDisabled = true\n            defer {\n                restoreLabBrightness()\n                UIApplication.shared.isIdleTimerDisabled = false\n'), 1);
    for (const mode of ['LANDSCAPE_INNER', 'LANDSCAPE_OPTICS', 'LANDSCAPE_RIM']) {
      const start = source.indexOf(`        if config["${mode}"] == "1" {\n`);
      assert.ok(start >= 0, `missing ${mode}`);
      const block = source.slice(start, source.indexOf('\n            return\n        }\n', start));
      assert.equal(count(block, '            operations = Task { [weak self] in\n                defer { self?.restoreLabBrightness() }\n'), 1, mode);
    }
    const capacity = source.includes('config["LANDSCAPE_CAPACITY"]');
    if (capacity) {
      assert.equal(count(source, '                } catch {\n                    self?.restoreLabBrightness()\n                    FileHandle.standardOutput.write(Data("DUO_CAPACITY error'), 1);
    }
    assert.equal(count(source, 'exit('), capacity ? 5 : 3);
    assert.equal(count(source, 'restoreLabBrightness()'), capacity ? 8 : 7);
    assert.equal(count(source, '#selector(restoreLabBrightness)'), 1);
  });

  test(`${copy} without LANDSCAPE_BRIGHTNESS sets, logs and observes nothing, and every row still reports the screen brightness`, () => {
    const source = read(copy);
    const apply = lines(body(source, '    func applyLabBrightness() {'));
    assert.ok(apply[1].startsWith('guard !brightnessChecked, let text = config["LANDSCAPE_BRIGHTNESS"],') && apply[1].endsWith('else { return }'));
    assert.ok(apply.indexOf('brightnessChecked = true') > 1 && apply.indexOf('screen.brightness = CGFloat(level)') > apply.indexOf('brightnessChecked = true'));
    assert.equal(count(source, 'config["LANDSCAPE_BRIGHTNESS"]'), 1);
    const log = body(source, '    func log(_ fields: Message) {');
    assert.equal(count(log, 'row["brightness"] = screen.brightness'), 1);
    assert.equal(count(log, 'Brightness'), 0);
  });
}

test('both copies carry the same brightness owner', () => {
  const [phone, kit] = copies.map(read);
  for (const signature of ['    func applyLabBrightness() {', '    @objc func restoreLabBrightness() {']) {
    assert.equal(body(phone, signature), body(kit, signature));
  }
});
