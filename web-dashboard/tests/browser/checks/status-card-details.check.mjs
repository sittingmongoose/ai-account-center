import fs from 'node:fs';

const fixture = (name) => JSON.parse(fs.readFileSync(new URL(`../../../leptos/fixtures/${name}.json`, import.meta.url), 'utf8'));
const longWord = 'LongUnbrokenCardText'.repeat(16);
const words = {
  title: `Review ${longWord}?`,
  projectName: 'Account usage dashboard',
  streamName: 'History charts',
  agentName: 'Usage lead',
  computerName: 'Ubuntu VM',
  about: `Usage chart labels ${longWord}`,
  now: 'The chart currently hides its labels.',
  blocks: `The history release needs these labels ${longWord}`,
  neededBy: { at: '2026-12-08T14:00:00.000Z', ifNoAnswer: `The chart stays in testing ${longWord}` },
  reversible: { yes: true, how: 'Restore the old label placement.' },
  recommendation: { key: 'A', why: 'This keeps each point visible.' },
  options: Array.from({ length: 7 }, (_, i) => ({
    key: String.fromCharCode(65 + i),
    label: `Option ${i + 1}: ${longWord}`,
    gets: `Gain ${i + 1}`,
    costs: `Cost ${i + 1} ${longWord}`,
  })),
};

async function checkDetails(t, details, pane, label) {
  await t.check(`${label}: one card details disclosure is present`, await details.count() === 1, '', { hard: true });
  await details.locator('summary').click({ timeout: 8000 });
  const display = await details.evaluate((root, selector) => {
    const container = document.querySelector(selector);
    const bounds = container.getBoundingClientRect();
    const fragments = [...root.querySelectorAll('summary, .q-facts dd, .q-answered-option > b')].flatMap((node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      return [...range.getClientRects()];
    });
    return {
      text: root.innerText,
      options: root.querySelectorAll('.q-answered-option').length,
      fits: fragments.length > 0 && fragments.every((rect) =>
        rect.left >= bounds.left - 1 && rect.right <= bounds.right + 1),
      pageFits: document.documentElement.scrollWidth <= innerWidth + 1,
      paneFits: container.scrollWidth <= container.clientWidth + 1,
    };
  }, pane, { timeout: 8000 });
  await t.check(`${label}: identity and decision facts come before options`, [
    words.projectName, words.streamName, words.agentName, words.computerName, words.about, words.now,
    words.blocks, words.neededBy.ifNoAnswer, 'Needed by', 'Can be undone', words.reversible.how,
  ].every((text) => display.text.includes(text) && display.text.indexOf(text) < display.text.indexOf('Option 1:')));
  await t.check(`${label}: all seven options include gains and costs, and the recommendation remains`,
    display.options === 7 && words.options.every(({ label, gets, costs }) =>
      [label, gets, costs].every((text) => display.text.includes(text))) &&
      display.text.includes('Recommended') && display.text.includes(words.recommendation.why));
  await t.check(`${label}: long titles, facts and option words fit at 390 px`,
    display.fits && display.pageFits && display.paneFits, JSON.stringify({ fits: display.fits, pageFits: display.pageFits, paneFits: display.paneFits }));
}

async function openCardDetailsFixture(t, view) {
  await t.viewport(390, 844);
  await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
  await t.app.stub('/api/status', view);
  await t.app.open({ page: 'status' });
}

export const tests = {
  async 'status card details: answered history at 390 px'(t) {
    const view = fixture('status-view');
    const answered = view.cards.answered[0];
    const blank = { ...answered, card: {
      ...answered.card, id: 'vm.fixture--Empty', title: 'Blank context fixture',
      project: null, stream: null, askedBy: 'vm.t3-1234abcd', now: '', recommendation: null, options: [],
    } };
    view.cards.answered = [{ ...answered, card: { ...answered.card, ...words } }, blank];
    await openCardDetailsFixture(t, view);

    await t.page.getByRole('button', { name: /^Answered \(2\)$/ }).click({ timeout: 15000 });
    const history = t.page.locator('.sec-questions ul.answered');
    await history.waitFor({ timeout: 8000 });
    await checkDetails(t, history.locator('li').filter({ hasText: words.title }).locator('details.q-answered-context'), '.sec-questions', 'answered history');
    const blankDetails = history.locator('li').filter({ hasText: 'Blank context fixture' }).locator('details.q-answered-context');
    await blankDetails.locator('summary').click({ timeout: 8000 });
    await t.check('blank history card has no invented identity, context or filler',
      (await blankDetails.innerText({ timeout: 8000 })).trim() === 'Card details');
  },

  async 'status card details: pinned Needs you sheet at 390 px'(t) {
    const view = fixture('status-view');
    view.cards.open[0] = { ...view.cards.open[0], ...words, writer: 'vm.fixture' };
    const pin = fixture('status-c2-pins').pinned.updates.find(({ id }) => id === 'c2-readme');
    pin.reported.writer = 'vm.fixture';
    view.pinned = { ...view.pinned, updates: [pin] };
    await openCardDetailsFixture(t, view);

    await t.page.locator('.c2-row').filter({ hasText: pin.title }).click({ timeout: 8000 });
    const sheet = t.page.locator('.c2-sheet-host .c2-sheet');
    await sheet.getByText('Needs you', { exact: true }).waitFor({ timeout: 8000 });
    await checkDetails(t, sheet.locator('details.q-answered-context'), '.c2-sheet-host .c2-sheet', 'pinned Needs you sheet');
  },
};
