import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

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

const isAsync = (text) => /^\s*async(?:\s+function\b|\s*\(|\s+[A-Za-z_$])/.test(text);
const untilIsAsync = (options) => /(?:^|[,{\s])until\s*:\s*async(?:\s+function\b|\s*\(|\s+[A-Za-z_$])/.test(options);

const rules = [
	['until', (args) => isAsync(args[1] ?? '')],
	['markWhen', (args) => isAsync(args[1] ?? '')],
	['quickClick', (args) => untilIsAsync(args[1] ?? '')],
	['count', (args) => isAsync(args[1] ?? '')],
	['waitForFunction', (args) => isAsync(args[0] ?? '')],
];

function problemsIn(source) {
	const hits = [];
	for (const [callee, bad] of rules) {
		for (const call of calls(source, callee)) {
			if (bad(call.args)) hits.push(`${call.line}: ${callee}(${call.args.map((arg) => arg.trim().split('\n')[0]).join(', ')})`);
		}
	}
	return hits;
}

test('the kit never gives an async condition or rule to a Playwright-backed wait', () => {
	const problems = [];
	for (const file of kitFiles(browserDir)) {
		for (const hit of problemsIn(fs.readFileSync(file, 'utf8'))) problems.push(`${path.relative(browserDir, file)}:${hit}`);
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
