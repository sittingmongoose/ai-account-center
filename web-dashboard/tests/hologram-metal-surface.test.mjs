import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const lines = source => source.split('\n').map(line => line.trim());
const opacity = source => lines(source).filter(line => /\bisOpaque\b|Opaque\(|"opaque"/.test(line));

test('a hologram picture starts out composed over the page and is opaque only while it stands alone in front', () => {
  const view = read('ios-app/AAC/DisplayView.swift');
  assert.deepEqual(opacity(read('ios-app/AAC/Metal/DisplaySurface.swift')), ['layer.isOpaque = false']);
  assert.deepEqual(opacity(view), ['browser.isOpaque = false', 'display.surface?.isOpaque = cover.isInFront']);
  assert.equal(view.includes('CAMetalLayer()'), false);
  const start = view.indexOf('private func open()');
  const body = view.slice(start, view.indexOf('\n    }\n', start));
  const created = body.indexOf('let layer = DisplaySurface.composedByTheSystem(on: device)');
  const attached = body.indexOf('self.layer.addSublayer(layer)');
  assert.ok(start >= 0 && created >= 0 && created < attached);
});

test('the last hologram picture stays on the glass until the page has painted itself', () => {
  const view = read('ios-app/AAC/DisplayView.swift');
  const body = (opening, from = 0) => {
    const start = view.indexOf(opening, from);
    assert.ok(start >= 0, opening);
    return view.slice(start, view.indexOf('\n    }\n', start));
  };
  const picture = view.indexOf('final class DisplayView: UIView, @preconcurrency CAMetalDisplayLinkDelegate {');
  assert.deepEqual(lines(view).filter(line => /\bisHidden = /.test(line)), [
    'display.isHidden = true',
    'if cover.fillsTheGlass { display.isHidden = false } else { clearTheGlassOnceThePageIsPainted() }',
    'isHidden = true',
    'func leaveTheGlass() { isHidden = true }'
  ], 'a pause, an inactive app or a stop never takes the picture away');
  assert.doesNotMatch(body('private func suspend() {'), /isHidden|dropPicture|removeFromSuperlayer/);
  assert.deepEqual(lines(view).filter(line => line.includes('.leaveTheGlass()')), ['self.display.leaveTheGlass()']);
  const leaving = body('private func clearTheGlassOnceThePageIsPainted() {');
  assert.ok(leaving.indexOf('browser.callAsyncJavaScript(Self.painted') < leaving.indexOf('guard let self, !self.cover.fillsTheGlass'));
  assert.ok(leaving.indexOf('guard let self, !self.cover.fillsTheGlass') < leaving.indexOf('self.display.leaveTheGlass()'));
  const turned = body('override func layoutSubviews() {', picture);
  assert.ok(turned.indexOf('turnWithTheGlass(surface)') >= 0);
  assert.ok(turned.indexOf('turnWithTheGlass(surface)') < turned.indexOf('surface.drawableSize = pixels'));
  assert.match(body('private func open()'), /layer\.contentsGravity = \.resizeAspectFill\n/);
});

test('each hologram picture is opaque at every point, so composing it lets nothing through', () => {
  const shader = read('ios-app/AAC/Metal/MetalFinish.metal');
  const start = shader.indexOf('fragment half4 finishShaded(');
  const body = shader.slice(start, shader.indexOf('\n}\n', start));
  assert.ok(start >= 0);
  assert.deepEqual(lines(body).filter(line => /\bresult = |\breturn\b/.test(line)),
    ['half4 result = half4(half3(outRgb), 1.0h);', 'return result;']);
  assert.match(read('ios-app/AAC/Metal/MetalFinish.swift'),
    /clearColor = MTLClearColorMake\(Double\(backdrop\.x\), Double\(backdrop\.y\), Double\(backdrop\.z\), 1\)/);
});

function namedCases(source, opening) {
  const start = source.indexOf(opening);
  assert.ok(start >= 0, opening);
  const indent = source.slice(source.lastIndexOf('\n', start) + 1, start).match(/^ */)[0];
  const block = source.slice(start, source.indexOf('\n' + indent + '}\n', start));
  const step = opening.startsWith('enum') ? indent + '    ' : indent;
  return block.split('\n').filter(line => line.startsWith(step + 'case '))
    .flatMap(line => line.slice(step.length + 5).split(':')[0].split(','))
    .map(name => name.trim().replace('.', '')).sort();
}

test('the phone and the Mac display decide by name about every message the page sends', () => {
  const known = namedCases(read('ios-app/AAC/Metal/DisplayPlan.swift'), 'enum Action: String {');
  const page = read('web-dashboard/hologram/swift.js');
  const sent = [...page.matchAll(/\bpost\('(\w+)'|\boperation: ?'(\w+)'/g)].map(([, posted, direct]) => posted ?? direct);
  assert.deepEqual([...new Set(sent)].sort(), known);
  for (const view of ['ios-app/AAC/DisplayView.swift', 'macos-landscapes/MacDisplayView.swift']) {
    assert.deepEqual(namedCases(read(view), 'switch command.action {'), known, view);
  }
});

test('ios-app redraws the hologram when a system trait changes the plan background it composites', () => {
  const source = readFileSync(new URL('../../ios-app/AAC/DisplayView.swift', import.meta.url), 'utf8');
  const start = source.indexOf('override init(frame: CGRect) {');
  const body = source.slice(start, source.indexOf('\n    }\n', start));
  assert.ok(start >= 0);
  assert.equal(source.split('registerForTraitChanges(').length, 2);
  assert.ok(body.includes('registerForTraitChanges(UITraitCollection.systemTraitsAffectingColorAppearance)'));
  const compared = body.indexOf('view.planBackdrop(in: surface, traits: previous) != view.planBackdrop(in: surface, traits: view.traitCollection) else { return }');
  const redrawn = body.indexOf('view.refresh()');
  assert.ok(compared >= 0 && compared < redrawn);
  assert.equal(source.split('planBackdrop(in: surface, traits: traitCollection)').length, 2);
  assert.equal(source.split('resolvedColor(with:').length, 2);
  assert.ok(source.includes('backgroundColor?.resolvedColor(with: traits)'));
});

test('ios-app DisplayView keeps no comment', () => {
  assert.deepEqual(lines(read('ios-app/AAC/DisplayView.swift')).filter(line => line.startsWith('//')), []);
});

test('the simulator build leaves out every hologram file that needs Metal 4', () => {
  const [, names] = read('ios-app/AAC.xcconfig').match(/^EXCLUDED_SOURCE_FILE_NAMES\[sdk=iphonesimulator\*\] = (.+)$/m);
  const left = names.trim().split(/\s+/).map(name => RegExp('^' + name.replaceAll('.', '\\.').replaceAll('*', '.*') + '$'));
  const sources = readdirSync(new URL('../../ios-app/AAC/Metal/', import.meta.url)).filter(name => name.endsWith('.swift'));
  const metal4 = sources.filter(name => /\bMTL4\w|\bMTLResidencySet\b|^import MetalFX$/m.test(read('ios-app/AAC/Metal/' + name)));
  assert.ok(metal4.length > 5);
  assert.deepEqual(metal4.filter(name => !left.some(pattern => pattern.test(name))), []);
});
