import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

for (const app of ['PhoneKit', 'ios-app']) {
  test(`${app} creates the hologram layer opaque and no path writes its opacity afterwards`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/DisplayView.swift`, import.meta.url), 'utf8');
    const opacity = source.split('\n').map(line => line.trim())
      .filter(line => /\bisOpaque\b|Opaque\(|"opaque"/.test(line));
    assert.deepEqual(opacity, ['browser.isOpaque = false', 'layer.isOpaque = true']);
    const start = source.indexOf('private func open()');
    const body = source.slice(start, source.indexOf('\n    }\n', start));
    const created = body.indexOf('let layer = CAMetalLayer()');
    const opaque = body.indexOf('layer.isOpaque = true');
    const attached = body.indexOf('self.layer.addSublayer(layer)');
    assert.ok(start >= 0 && created >= 0 && created < opaque && opaque < attached);
  });

  test(`${app} redraws the hologram when a system trait changes the plan background it composites`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/DisplayView.swift`, import.meta.url), 'utf8');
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

  test(`${app} DisplayView keeps only the vendor reference comment`, () => {
    const source = readFileSync(new URL(`../../${app}/AAC/DisplayView.swift`, import.meta.url), 'utf8');
    const comments = source.split('\n').map(line => line.trim()).filter(line => line.startsWith('//'));
    assert.deepEqual(comments, [
      '// https://developer.apple.com/documentation/quartzcore/calayer/isopaque requires opaque content over the whole bounds'
    ]);
  });
}
