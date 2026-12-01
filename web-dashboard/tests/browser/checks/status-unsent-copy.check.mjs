// Copying the words an unsent draft holds for a question that has closed (AAC-FOLLOWUPS wave4-Astra-L4 /
// wave4-Sol-L4, "clipboard arguments"; MASTER row 40). cards.rs's UnsentClosed offers "Copy words" for exactly the
// stored note: no added whitespace, no HTML, not trimmed to what the display shows. The kit replaces
// navigator.clipboard.writeText with a recorder, seeds two drafts for cards the answer proves closed, and presses
// the real buttons. Discard drops only its own row, and neither copy nor discard sends anything.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const LEPTOS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos');
const DESIGN = JSON.parse(fs.readFileSync(path.join(LEPTOS, 'fixtures', 'status-design-view.json'), 'utf8'));
const DESKTOP = { viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 };

// The exact stored notes: leading and trailing spaces, a line break, and text that would be markup if it were HTML.
const NOTE_ONE = '  Line one.\nLine two.  ';
const NOTE_TWO = '<b>not bold</b> & ampersand';

function seed([noteOne, noteTwo]) {
	const draft = (note, nonce) => ({ choice: [], note, via: '', version: '', note_version: '', nonce, recorded: [] });
	try {
		localStorage.setItem('aac.status.drafts.v1', JSON.stringify({
			'vm.lead--GONE1': draft(noteOne, 'n1'),
			'vm.lead--GONE2': draft(noteTwo, 'n2'),
		}));
	} catch {}
	Object.defineProperty(navigator, 'clipboard', {
		configurable: true,
		value: { writeText: async (text) => { window.__copied = text; } },
	});
}

export const tests = {
	async 'status: unsent words copy byte-for-byte and discard only their own row'(t) {
		await t.newContext({ ...DESKTOP, serviceWorkers: 'block' });
		await t.page.addInitScript(seed, [NOTE_ONE, NOTE_TWO]);
		await t.app.signIn();

		// The answer proves the card list complete and holds neither card, which is how a closed card is known.
		const view = structuredClone(DESIGN);
		view.refresh.pollSeconds = 600;
		view.cards.open = [];
		view.cards.answered = [];
		view.cards.complete = true;
		let sends = 0;
		await t.page.route((u) => new URL(u).pathname === '/api/status', (r) => r.fulfill({ json: view }));
		await t.page.route((u) => new URL(u).pathname === '/api/status/answers', (r) => { sends++; return r.fulfill({ json: { results: [] } }); });

		await t.goto('/app/status?e2e', { settleMs: 300 });
		await t.until('both unsent rows are on screen', () => document.querySelectorAll('.q-unsent ul.answered li').length === 2, null, { timeout: 60000, hard: true });

		const shown = await t.page.evaluate(() => [...document.querySelectorAll('.q-unsent ul.answered li')].map((li) => ({
			title: li.querySelector('b')?.textContent ?? '',
			quote: li.querySelector('blockquote')?.textContent ?? null,
			buttons: [...li.querySelectorAll('button')].map((b) => b.textContent.trim()),
		})));
		await t.check('the first row shows the stored note as it was kept', shown[0]?.quote === NOTE_ONE, JSON.stringify(shown[0]?.quote));
		await t.check('the second row shows the stored note as it was kept', shown[1]?.quote === NOTE_TWO, JSON.stringify(shown[1]?.quote));
		await t.check('each row offers Copy words and Discard', shown.every((r) => r.buttons.includes('Copy words') && r.buttons.includes('Discard')), JSON.stringify(shown.map((r) => r.buttons)));

		const row = (i) => t.page.locator('.q-unsent ul.answered li').nth(i);
		const copied = () => t.page.evaluate(() => window.__copied ?? null);

		await row(0).getByRole('button', { name: 'Copy words' }).click();
		await t.page.waitForFunction(() => window.__copied !== undefined && window.__copied !== null, null, { timeout: 5000 });
		await t.equal('the clipboard gets the stored note exactly, surrounding spaces and newline kept', await copied(), NOTE_ONE);
		await t.until('the button says Copied', () => [...document.querySelectorAll('.q-unsent ul.answered li')][0].textContent.includes('Copied'), null, { timeout: 5000, hard: true });

		await t.page.evaluate(() => { window.__copied = null; });
		await row(1).getByRole('button', { name: 'Copy words' }).click();
		await t.page.waitForFunction(() => window.__copied !== undefined && window.__copied !== null, null, { timeout: 5000 });
		await t.equal('markup characters copy as plain text, not HTML', await copied(), NOTE_TWO);

		await row(0).getByRole('button', { name: 'Discard' }).click();
		await t.until('one row is left', () => document.querySelectorAll('.q-unsent ul.answered li').length === 1, null, { timeout: 5000, hard: true });
		const left = await t.page.evaluate(() => JSON.parse(localStorage.getItem('aac.status.drafts.v1') || '{}'));
		await t.check('discard forgets only the discarded draft', !('vm.lead--GONE1' in left) && !!left['vm.lead--GONE2'], JSON.stringify(Object.keys(left)));
		await t.equal('copying and discarding send nothing to the server', sends, 0);
	},
};
