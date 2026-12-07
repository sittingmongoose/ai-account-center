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

async function openCardDetailsFixture(t, view, width = 390) {
  await t.viewport(width, 844);
  await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
  await t.app.stub('/api/status', view);
  await t.app.open({ page: 'status' });
}

async function checkTextFitsRow(t, text, row, label) {
  await text.waitFor({ timeout: 8000 });
  const bounds = await text.evaluate((node, selector) => {
    const { left, right } = node.closest(selector).getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(node);
    const fragments = [...range.getClientRects()];
    return {
      left, right, count: fragments.length,
      textLeft: Math.min(...fragments.map((rect) => rect.left)),
      textRight: Math.max(...fragments.map((rect) => rect.right)),
    };
  }, row, { timeout: 8000 });
  await t.check(label, bounds.count > 0 && bounds.textLeft >= bounds.left - 1 &&
    bounds.textRight <= bounds.right + 1, JSON.stringify(bounds));
}

export const tests = {
  async 'status card details: long card words fit each list row'(t) {
    const view = fixture('status-view');
    const seed = view.cards.open[0];
    const title = `Review ${'LongUnbrokenSecondWord'.repeat(12)}?`;
    const option = `Option 1: ${'LongUnbrokenOptionWord'.repeat(14)}`;
    const maxTitle = `Boundary ${'X'.repeat(1991)}…`;
    const card = { ...seed, title, writer: 'vm.fixture', options: [{ ...seed.options[0], label: option }] };
    view.cards.open = [card, { ...seed, id: 'vm.fixture--Boundary', label: 'Boundary', title: maxTitle }];
    const pin = fixture('status-c2-pins').pinned.updates.find(({ id }) => id === 'c2-readme');
    pin.reported.writer = card.writer;
    pin.cardTitle = title;
    view.pinned = { ...view.pinned, updates: [pin] };

    await openCardDetailsFixture(t, view);
    await t.page.getByRole('button', { name: 'All questions', exact: true }).click({ timeout: 8000 });
    const phoneTitles = t.page.locator('.q-list-phone .q-item .q-t');
    await checkTextFitsRow(t, phoneTitles.filter({ hasText: title }), '.q-item', '390 px All questions: title fits its row');
    await checkTextFitsRow(t, phoneTitles.filter({ hasText: maxTitle }), '.q-item', '390 px All questions: 2,001-unit display title fits its row');
    await checkTextFitsRow(t, t.page.locator('.c2-item.needs .c2-row .c2-l2').filter({ hasText: title }),
      '.c2-row', '390 px Needs you: title fits its row');
    await phoneTitles.filter({ hasText: title }).click({ timeout: 8000 });
    await t.page.locator('.q-card .opt-pick').first().click({ timeout: 8000 });
    await t.page.getByRole('button', { name: 'Review and send (1)', exact: true }).click({ timeout: 8000 });
    const reviewTitles = t.page.locator('.review-title');
    await checkTextFitsRow(t, reviewTitles.filter({ hasText: title }), '.review-row', '390 px Review: title fits its row');
    await checkTextFitsRow(t, reviewTitles.filter({ hasText: maxTitle }), '.review-row', '390 px Review: 2,001-unit display title fits its row');
    await checkTextFitsRow(t, t.page.locator('.review-what').filter({ hasText: option }),
      '.review-row', '390 px Review: chosen option fits its row');

    await openCardDetailsFixture(t, view, 1440);
    const desktopTitles = t.page.locator('.q-list .q-item .q-t');
    await checkTextFitsRow(t, desktopTitles.filter({ hasText: title }), '.q-item', '1440 px All questions: title fits its row');
    await checkTextFitsRow(t, desktopTitles.filter({ hasText: maxTitle }), '.q-item', '1440 px All questions: 2,001-unit display title fits its row');
  },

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
