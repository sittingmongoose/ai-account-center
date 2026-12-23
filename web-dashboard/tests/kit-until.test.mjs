import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { untilInPage } from './browser/until-in-page.mjs';

const browserDir = path.join(path.dirname(fileURLToPath(import.meta.url)), 'browser');

function kitFiles(dir) {
	return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
		const file = path.join(dir, entry.name);
		if (entry.isDirectory()) return kitFiles(file);
		return entry.name.endsWith('.mjs') ? [file] : [];
	});
}

function skipTrivia(source, at) {
	for (;;) {
		while (at < source.length && /\s/.test(source[at])) at++;
		if (source.startsWith('//', at)) {
			const end = source.indexOf('\n', at);
			at = end < 0 ? source.length : end + 1;
		} else if (source.startsWith('/*', at)) {
			const end = source.indexOf('*/', at + 2);
			at = end < 0 ? source.length : end + 2;
		} else {
			return at;
		}
	}
}

function skipQuoted(source, at, quote) {
	at++;
	while (at < source.length) {
		if (source[at] === '\\') at += 2;
		else if (quote === '`' && source.startsWith('${', at)) {
			at += 2;
			let depth = 1;
			while (at < source.length && depth) {
				if (source[at] === '\'' || source[at] === '"' || source[at] === '`') {
					at = skipQuoted(source, at, source[at]);
					continue;
				}
				if (source[at] === '{') depth++;
				else if (source[at] === '}') depth--;
				at++;
			}
		} else if (source[at] === quote) {
			return at + 1;
		} else at++;
	}
	return at;
}

function skipExpression(source, at) {
	let depth = 0;
	while (at < source.length) {
		const ch = source[at];
		if (ch === '\'' || ch === '"' || ch === '`') {
			at = skipQuoted(source, at, ch);
			continue;
		}
		if (ch === '(' || ch === '[' || ch === '{') depth++;
		else if (ch === ')' || ch === ']' || ch === '}') {
			if (depth === 0) return at;
			depth--;
		} else if (ch === ',' && depth === 0) return at;
		at++;
	}
	return at;
}

function calls(source, callee) {
	const found = [];
	const needle = new RegExp(`\\.${callee}\\s*\\(`, 'g');
	for (const match of source.matchAll(needle)) {
		const line = source.slice(0, match.index).split('\n').length;
		const args = [];
		let at = match.index + match[0].length;
		for (;;) {
			at = skipTrivia(source, at);
			if (source[at] === ')' || at >= source.length) break;
			const end = skipExpression(source, at);
			args.push(source.slice(at, end));
			at = skipTrivia(source, end);
			if (source[at] !== ',') break;
			at++;
		}
		found.push({ line, args });
	}
	return found;
}

const ASYNC_FUNCTION = String.raw`async(?:\s+function\b|\s*\(|\s+[A-Za-z_$])`;
const startsAsync = new RegExp(`^[\\s(]*${ASYNC_FUNCTION}`);
const startsArrow = /^[\s(]*(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>/;
const NAME = /^\s*([A-Za-z_$][\w$]*)\s*$/;

function asyncNames(source) {
	const named = new RegExp(String.raw`(?:(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*${ASYNC_FUNCTION})|(?:async\s+function\s+([A-Za-z_$][\w$]*))`, 'g');
	return new Set([...source.matchAll(named)].map((match) => match[1] ?? match[2]));
}

const givesPromise = (text, names) =>
	startsAsync.test(text) || (startsArrow.test(text) && /\.then\s*\(/.test(text)) || names.has(NAME.exec(text)?.[1]);

function untilOption(options) {
	const at = /(?:^|[,{\s])until\s*(?::|(?=[,}]))/.exec(options);
	if (!at) return '';
	const value = at.index + at[0].length;
	return at[0].endsWith(':') ? options.slice(value, skipExpression(options, value)) : 'until';
}

const rules = [
	['until', (args) => args[1]],
	['markWhen', (args) => args[1]],
	['quickClick', (args) => untilOption(args[1] ?? '')],
	['count', (args) => args[1]],
	['waitForFunction', (args) => args[0]],
];

function problemsIn(source, shared = new Set()) {
	const hits = [];
	const names = new Set([...asyncNames(source), ...shared]);
	for (const [callee, condition] of rules) {
		for (const call of calls(source, callee)) {
			if (givesPromise(condition(call.args) ?? '', names)) hits.push(`${call.line}: ${callee}(${call.args.map((arg) => arg.trim().split('\n')[0]).join(', ')})`);
		}
	}
	return hits;
}

function importedAsyncNames(file, source) {
	const names = new Set();
	for (const [, list, from] of source.matchAll(/^import\s*\{([^}]*)\}\s*from\s*'(\.[^']+)'/gm)) {
		const exported = asyncNames(fs.readFileSync(path.resolve(path.dirname(file), from), 'utf8'));
		for (const entry of list.split(',')) {
			const [name, local = name] = entry.trim().split(/\s+as\s+/);
			if (exported.has(name)) names.add(local);
		}
	}
	return names;
}

test('the kit never gives an async condition or rule to a Playwright-backed wait', () => {
	const problems = [];
	for (const file of kitFiles(browserDir)) {
		const source = fs.readFileSync(file, 'utf8');
		for (const hit of problemsIn(source, importedAsyncNames(file, source))) problems.push(`${path.relative(browserDir, file)}:${hit}`);
	}
	assert.deepEqual(problems, [], `Playwright treats async predicates as truthy; use untilInPage:\n${problems.join('\n')}`);
});

test('the scan catches all five async wait forms', () => {
	assert.equal(problemsIn("await t.until('ready', async () => true, null, {});").length, 1);
	assert.equal(problemsIn("await t.markWhen('ready', async () => true);").length, 1);
	assert.equal(problemsIn("await t.quickClick('#save', { until: async () => true });").length, 1);
	assert.equal(problemsIn("await t.count('.row', async (n) => n === 3);").length, 1);
	assert.equal(problemsIn("await t.page.waitForFunction(async (x) => x.ok, arg, {});").length, 1);
	assert.equal(problemsIn("await first.waitForFunction(async () => true, null, {});").length, 1);
	assert.equal(problemsIn("await t.until('ready', () => true); await t.markWhen('ready', '#row'); await t.quickClick('#save', { until: () => true }); await t.count('.row', 3); await t.page.waitForFunction(() => true);").length, 0);
});

test('the scan follows a condition given by name, in brackets or as a promise chain', () => {
	const named = 'const ready = async () => false;\nasync function idle() {}\n';
	assert.equal(problemsIn(`${named}await t.until('ready', ready);`).length, 1);
	assert.equal(problemsIn(`${named}await t.until('idle', idle, null, {});`).length, 1);
	assert.equal(problemsIn(`${named}await t.quickClick('#save', { until: ready });`).length, 1);
	assert.equal(problemsIn("await t.until('ready', ready);", new Set(['ready'])).length, 1);
	assert.equal(problemsIn("await t.page.waitForFunction((async () => false));").length, 1);
	assert.equal(problemsIn("await t.until('ready', () => caches.keys().then((names) => names.length));").length, 1);
	assert.equal(problemsIn("const ready = () => true;\nawait t.until('ready', ready); await t.count('.row', 3);").length, 0);
});

const inThisProcess = {
	root: { evaluate: (run, input) => run(input) },
	record: (name, ok, detail) => ({ name, ok, detail }),
};

test('a condition that never answers ends at the limit and says so', { timeout: 5000 }, async () => {
	const outcome = await untilInPage(inThisProcess, 'hangs', () => new Promise(() => {}), null, { timeout: 300 });
	assert.equal(outcome.ok, false);
	assert.match(outcome.detail, /not met within 300 ms; .*the condition did not answer/);
});

test('a slow condition that did answer keeps its last answer when the limit comes', { timeout: 5000 }, async () => {
	const slowly = () => new Promise((resolve) => setTimeout(resolve, 200, { met: false, missing: '/app/home' }));
	const outcome = await untilInPage(inThisProcess, 'slow', slowly, null, { timeout: 500 });
	assert.equal(outcome.ok, false);
	assert.match(outcome.detail, /not met within 500 ms; .*\/app\/home/);
});

test('only a plain true answer or met: true counts as met', { timeout: 10000 }, async () => {
	const answer = async (predicate) => (await untilInPage(inThisProcess, 'answer', predicate, null, { timeout: 150 })).ok;
	for (const unmet of [() => ({}), () => [], () => ({ ready: false }), () => ({ met: 'yes' }), () => ({ met: undefined }), () => null, async () => false, () => { throw new Error('gone'); }]) {
		assert.equal(await answer(unmet), false, unmet.toString());
	}
	for (const met of [() => true, async () => ({ met: true }), async () => 3]) assert.equal(await answer(met), true, met.toString());
});

test('a condition that turns true before the limit passes', { timeout: 5000 }, async () => {
	const outcome = await untilInPage(inThisProcess, 'turns true', (start) => ({ met: Date.now() - start > 250 }), Date.now(), { timeout: 1000 });
	assert.equal(outcome.ok, true);
});
