import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const APP_CSS = path.resolve(here, '../leptos/style/app.css');
const BEGIN = '/* BEGIN THEME TOKENS (first generated from the retired web-dashboard/ui/theme.slint; this block is their source now) */';
const END = '/* END THEME TOKENS */';
const cssSource = fs.readFileSync(APP_CSS, 'utf8');
const leptosSrc = path.resolve(here, '../leptos/src');

function stripComments(css) {
	return css.replace(/\/\*[\s\S]*?\*\//g, '');
}
const css = stripComments(cssSource);

function rustFiles(dir) {
	return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
		const p = path.join(dir, e.name);
		return e.isDirectory() ? rustFiles(p) : e.name.endsWith('.rs') ? [p] : [];
	});
}

function declared(block) {
	return new Map([...block.matchAll(/--([a-z0-9-]+): ([^;]+);/g)].map((m) => [m[1], m[2].trim()]));
}

test('the theme block is there once, with a light set and two identical dark sets', () => {
	const from = cssSource.indexOf(BEGIN);
	const to = cssSource.indexOf(END);
	assert.ok(from >= 0 && to > from, 'style/app.css has no THEME TOKENS markers');
	assert.equal(cssSource.indexOf(BEGIN, from + 1), -1, 'one theme block');
	const block = cssSource.slice(from, to);
	const [light, ...darkParts] = block.split(/@media|:root\[data-theme='dark'\]/);
	assert.equal(darkParts.length, 2, 'dark by the system scheme and by the explicit theme');
	const lightSet = declared(light);
	assert.ok(lightSet.size >= 30, `the light set names every colour (saw ${lightSet.size})`);
	const [systemDark, chosenDark] = darkParts.map(declared);
	assert.deepEqual([...systemDark], [...chosenDark], 'Dark chosen and dark by the system draw the same colours');
	assert.deepEqual([...systemDark.keys()].sort(), [...lightSet.keys()].sort(), 'every colour is set for light and for dark');
	for (const [name, value] of lightSet) {
		assert.match(value, /#[0-9A-Fa-f]{3,8}\b|rgba?\(/, `--${name} is a colour`);
		if (!/shadow/.test(name)) assert.notEqual(value, systemDark.get(name), `--${name} differs between light and dark`);
	}
});


test('no pill radii', () => {
	assert.equal(/999px|9999px/.test(css), false, 'a 999px radius makes a pill');
});

test('no chip or dot classes', () => {
	const banned = /(^|[^\w-])\.(chip|chip-btn|dot|state-dot|src-dot|badge|pill)(?![\w-])/gm;
	const hits = css.match(banned) ?? [];
	assert.deepEqual(hits, [], 'chips and status dots came back');
});

test('no chip or dot markup in the pages', () => {
	for (const file of rustFiles(leptosSrc)) {
		const text = fs.readFileSync(file, 'utf8');
		for (const m of text.matchAll(/class="([^"]*)"/g)) {
			for (const cls of m[1].split(/\s+/)) {
				assert.equal(['chip', 'chip-btn', 'dot', 'state-dot', 'badge', 'pill'].includes(cls), false, `${path.basename(file)} uses class "${cls}"`);
			}
		}
	}
});

test('no side bars in a state colour', () => {
	const rules = [...css.matchAll(/border-left[^:]*:([^;}]+)/g)].map((m) => m[1]);
	for (const value of rules) {
		assert.equal(/--(accent|calm|warn|crit|over|good|h-)/.test(value), false, `border-left in a state colour: ${value.trim()}`);
	}
});

function tintedBackgrounds(source) {
	const hits = [];
	for (const m of source.matchAll(/background(?:-color)?:([^;}]+)/g)) {
		if (!/--(warn|crit|calm|good)/.test(m[1])) continue;
		const start = source.lastIndexOf('}', m.index);
		const selector = source.slice(start + 1, source.indexOf('{', start)).trim();
		if (!/\.fill/.test(selector)) hits.push(selector);
	}
	return hits;
}

test('no tinted state backgrounds', () => {
	assert.equal(/--(warn|crit|good|calm)-soft/.test(css), false, 'a --warn-soft style token came back');
	assert.deepEqual(tintedBackgrounds(css), [], 'state colour used as a background outside a meter fill');
});

test('a tinted background is caught even when a meter fill uses the same colour', () => {
	assert.deepEqual(tintedBackgrounds(`${css}\n.review-alert { background: var(--warn); }`), ['.review-alert']);
	assert.deepEqual(tintedBackgrounds(`${css}\n.review-alert { background-color: var(--crit); }`), ['.review-alert']);
});


test('every font-weight also sets the wght axis (iOS WebKit ignores font-weight on these fonts)', () => {
	for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
		const body = m[2];
		for (const w of body.matchAll(/font-weight:\s*(\d+)/g)) {
			if (body.includes('@font-face')) continue;
			if (/@font-face/.test(m[1])) continue;
			assert.ok(new RegExp(`font-variation-settings:\\s*'wght' ${w[1]}\\b`).test(body), `rule "${m[1].trim().slice(0, 60)}" sets font-weight ${w[1]} without its wght`);
		}
	}
});

test('every endless sign follows the pace that an open scene sets to zero', () => {
	const endless = [...css.matchAll(/animation[\w-]*:[^;}]*\binfinite\b[^;}]*/g)].map(([sign]) => sign);
	assert.ok(endless.length > 0, 'the page has endless signs');
	for (const sign of endless) {
		assert.match(sign, /^animation: [\w-]+ calc\([\d.]+s \* var\(--pace\)\) /, `"${sign}" would turn on behind an open scene`);
	}
});

test('the compact sizes below desktop are the approved ones', () => {
	assert.match(css, /--fs-body: 12\.5px; --fs-small: 11\.5px; --fs-title: 14\.5px; --fs-page: 19px; --fs-tiny: 11px/);
	assert.match(css, /--fs-body: 13\.5px; --fs-small: 12px; --fs-title: 17px; --fs-page: 28px/);
});

test('the iframe gets no rail or band space', () => {
	assert.match(css, /data-chrome='none'\] \.shell \{ grid-template-rows: minmax\(0, 1fr\); background: transparent; \}/);
	const rail = css.indexOf("[data-chrome='rail'] .content");
	assert.ok(rail > 0, 'the bottom inset applies only to the rail and band layouts');
});

test('the Duo band hides page heads it already names, never the Analytics head with its controls', () => {
	const hide = css.match(/:root\[data-chrome='band'\] \.page-head([^{]*)\{ display: none; \}/g) || [];
	assert.equal(hide.length, 1, 'one band rule hides page heads');
	assert.match(hide[0], /:not\(\.ax-top\)/);
});

test('the quota group head keeps one line, and a phone keeps the name', () => {
	const laidOut = [...css.matchAll(/\.qh-ghead \{([^}]*)\}/g)].map((m) => m[1]);
	assert.ok(laidOut.length > 0, 'a rule lays out the group head');
	const oneLine = laidOut.filter((body) => /white-space: nowrap/.test(body));
	assert.equal(oneLine.length, 1, 'the group head itself never wraps');
	assert.match(oneLine[0], /overflow: hidden/, 'what runs past the head line is clipped');
	const head = css.match(/\.qh-ghead b \{[^}]*\}/g) || [];
	assert.equal(head.length, 1, 'one rule draws the group name');
	assert.match(head[0], /text-overflow: ellipsis/, 'a long name truncates instead of wrapping');
	assert.match(head[0], /min-width: 0/, 'the name may shrink as a flex item');
	const narrow = css.match(/@container content \(max-width: 599\.98px\) \{[^@]*\.qh-ghead \.qh-meta \{ display: none; \}/);
	assert.ok(narrow, 'the counts leave the head below 600 px');
});
