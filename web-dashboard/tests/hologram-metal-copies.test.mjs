import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const shared = [
  'DisplayPlan.swift', 'DisplayScaler.swift', 'GlacierSurface.swift', 'LandscapeBuilder.swift', 'LandscapeFrame.swift', 'LandscapeShadows.swift',
  'MetalFinish.metal', 'MetalFinish.swift', 'MetalFlights.swift', 'MetalGradePatterns.swift', 'MetalGradeRenderer.swift',
  'MetalMaps.swift', 'MetalTypography.swift', 'TemporalGlass.metal', 'TemporalGlass.swift', 'aac_kernel.cpp', 'aac_kernel.h'
];
const hands = ['FaceTracker.swift', 'HandGestures.swift', 'HandVision.swift'];

for (const file of [...shared.map(name => `Metal/${name}`), ...hands]) {
  test(`the PhoneKit and ios-app copies of AAC/${file} are identical`, () => {
    const read = app => readFileSync(new URL(`../../${app}/AAC/${file}`, import.meta.url));
    assert.ok(read('PhoneKit').equals(read('ios-app')));
  });
}
