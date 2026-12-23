import assert from 'node:assert/strict';
import test from 'node:test';
import { tests as home } from './browser/checks/home-server-view.check.mjs';
import { tests as phone } from './browser/checks/phone-poses.check.mjs';
import { tests as splash } from './browser/checks/splash.check.mjs';
import { tests as images } from './browser/home-images/images.check.mjs';
import { attempt } from './fixtures/check-outcome.mjs';

const waiting = [
	{ checks: home, name: 'home server view: real account Details opens on a phone', unasked: {}, asked: { homeDetails: '1' } },
	{ checks: phone, name: 'phone poses: an Accounts card opens Details', unasked: {}, asked: { homeDetails: '1' } },
	{ checks: splash, name: 'splash screenshots: light and dark, desktop and phone', unasked: {}, asked: { shots: '1' } },
	...Object.keys(images).map((name) => ({ checks: images, name, unasked: { only: 'another' }, asked: { only: name.split(' ')[1] } })),
];

test('A check that nobody asked for says that it did not run, and what it names makes it run', async () => {
	for (const { checks, name, unasked } of waiting) {
		const { outcome, hint } = await attempt(checks[name], unasked);
		assert.equal(outcome, 'says that it did not run', name);
		assert.equal((await attempt(checks[name], hint)).outcome, 'measures', `${name} with ${JSON.stringify(hint)}`);
	}
});

test('Asked for, each of these checks does its work', async () => {
	for (const { checks, name, asked } of waiting) assert.equal((await attempt(checks[name], asked)).outcome, 'measures', name);
	for (const [name, run] of Object.entries(images)) assert.equal((await attempt(run, {})).outcome, 'measures', `${name} without a pattern`);
});
