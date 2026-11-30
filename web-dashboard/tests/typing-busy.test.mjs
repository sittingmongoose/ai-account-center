// The build check must not reload over a focused iframe or an open confirmation (review L5):
// typing() counts each as busy. Guards the wiring statically (the kit would need a real iframe
// to focus, which is not run tonight).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = path.dirname(fileURLToPath(import.meta.url));
const src = fs.readFileSync(path.join(dir, '../leptos/src/ui/device.rs'), 'utf8');
// Only the implementation, not the in-module tests, proves the wiring.
const impl = src.split('#[cfg(test)]')[0];
/** One function's body, so a name defined or mentioned elsewhere in the file cannot satisfy a match. */
const fnBody = (text, name) => {
	const start = text.indexOf(`fn ${name}(`);
	assert.notEqual(start, -1, `fn ${name} is present`);
	const end = text.indexOf('\n}', start);
	assert.notEqual(end, -1, `fn ${name} ends at column 0`);
	return text.slice(start, end);
};

test('typing counts a focused iframe and open confirmations as busy', () => {
	const typing = fnBody(impl, 'typing');
	assert.match(typing, /busy_for_reload\(field_typing, iframe_focused, dialog_open\)/, 'typing hands all three answers to busy_for_reload');
	assert.match(typing, /tag == "iframe"/, 'a focused iframe counts');
	assert.match(typing, /query_selector\("\.adialog"\)/, 'the frame switch dialog counts');
	assert.match(fnBody(impl, 'busy_for_reload'), /field_typing \|\| iframe_focused \|\| dialog_open/, 'every answer keeps the reload off');
	assert.doesNotMatch(impl, /slint-host/, 'nothing waits on the retired Slint dashboard');
});
