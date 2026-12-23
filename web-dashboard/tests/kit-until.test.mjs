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

function skipExpression(source, at) {
	let depth = 0;
	while (at < source.length) {
		const ch = source[at];
		if (ch === '\'' || ch === '"' || ch === '`') {
			const quote = ch;
			at++;
			while (at < source.length) {
				if (source[at] === '\\') at += 2;
				else if (quote === '`' && source.startsWith('${', at)) {
					let nested = 1;
					at += 2;
					while (at < source.length && nested) {
						if (source[at] === '{') nested++;
						else if (source[at] === '}') nested--;
						at++;
					}
				} else if (source[at] === quote) {
					at++;
					break;
				} else at++;
			}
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

function asyncCalls(source, callee, argumentIndex) {
	const hits = [];
	const needle = new RegExp(`\\b(?:[A-Za-z_$][\\w$]*\\.)*${callee}\\s*\\(`, 'g');
	for (const match of source.matchAll(needle)) {
		if (callee === 'until' && !match[0].includes('.')) continue;
		let at = match.index + match[0].length;
		for (let index = 0; index <= argumentIndex; index++) {
			at = skipTrivia(source, at);
			const end = skipExpression(source, at);
			if (index === argumentIndex) {
				const argument = source.slice(at, end).trim();
				if (/^async(?:\s+function\b|\s*\(|\s+[A-Za-z_$])/.test(argument)) {
					const line = source.slice(0, match.index).split('\n').length;
					hits.push(`${line}: ${argument.split('\n')[0].slice(0, 80)}`);
				}
				break;
			}
			at = end + 1;
		}
	}
	return hits;
}

test('the kit never gives an async function to t.until or waitForFunction', () => {
	const problems = [];
	for (const file of kitFiles(browserDir)) {
		const source = fs.readFileSync(file, 'utf8');
		for (const hit of asyncCalls(source, 'until', 1)) problems.push(`${path.relative(browserDir, file)}:${hit}`);
		for (const hit of asyncCalls(source, 'waitForFunction', 0)) problems.push(`${path.relative(browserDir, file)}:${hit}`);
	}
	assert.deepEqual(problems, [], `async predicates cannot be awaited by Playwright's waitForFunction:\n${problems.join('\n')}`);
});

test('the async-predicate scan catches an async second argument to t.until', () => {
	assert.equal(asyncCalls("await t.until('ready', async () => true, null, { timeout: 10 });", 'until', 1).length, 1);
	assert.equal(asyncCalls("await t.until('ready', async (arg) => arg.ok, arg, {});", 'until', 1).length, 1);
	assert.equal(asyncCalls("await t.until('ready', () => true);", 'until', 1).length, 0);
	assert.equal(asyncCalls("await t.until('ready', (arg) => arg.ok, arg);", 'until', 1).length, 0);
});
