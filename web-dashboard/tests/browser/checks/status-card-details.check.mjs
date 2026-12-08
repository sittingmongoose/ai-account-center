import fs from 'node:fs';

const fixture = (name) => JSON.parse(fs.readFileSync(new URL(`../../../leptos/fixtures/${name}.json`, import.meta.url), 'utf8'));
const longWord = 'LongUnbrokenCardText'.repeat(16);
const wrapWord = 'WrapWithoutBreaks'.repeat(18);
const wrapBatch = 'wrap-batch';
const wrapWriter = 'vm.fixture';
const boundaryTitle = `Boundary ${'X'.repeat(1991)}…`;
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

async function checkDetails(t, details, label) {
  await t.check(`${label}: one card details disclosure is present`, await details.count() === 1, '', { hard: true });
  await details.locator('summary').click({ timeout: 8000 });
  const display = await details.evaluate((root) => ({
    text: root.innerText,
    options: root.querySelectorAll('.q-answered-option').length,
  }), null, { timeout: 8000 });
  await t.check(`${label}: identity and decision facts come before options`, [
    words.projectName, words.streamName, words.agentName, words.computerName, words.about, words.now,
    words.blocks, words.neededBy.ifNoAnswer, 'Needed by', 'Can be undone', words.reversible.how,
  ].every((text) => display.text.includes(text) && display.text.indexOf(text) < display.text.indexOf('Option 1:')));
  await t.check(`${label}: all seven options include gains and costs, and the recommendation remains`,
    display.options === 7 && words.options.every(({ label, gets, costs }) =>
      [label, gets, costs].every((text) => display.text.includes(text))) &&
      display.text.includes('Recommended') && display.text.includes(words.recommendation.why));
}

async function openCardDetailsFixture(t, view, width = 390) {
  await t.viewport(width, 844);
  await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
  await t.app.stub('/api/status', view);
  await t.app.open({ page: 'status' });
}

function wrapCard(seed, id, kind, label) {
  return {
    ...seed,
    id,
    kind,
    label,
    writer: wrapWriter,
    title: `${label} ${wrapWord}?`,
    project: 'wrap-project',
    projectName: `Project ${wrapWord}`,
    stream: 'WRAP',
    streamName: `Stream board ${wrapWord}`,
    streamLabel: `Stream label ${wrapWord}`,
    askedBy: wrapWriter,
    agentName: `Asker ${wrapWord}`,
    computerName: `Computer ${wrapWord}`,
    about: `About ${wrapWord}`,
    now: `Now ${wrapWord}`,
    blocks: `Blocks ${wrapWord}`,
    batch: wrapBatch,
    neededBy: { at: '2026-12-08T14:00:00.000Z', ifNoAnswer: `Without an answer ${wrapWord}` },
    reversible: { yes: true, how: `Undo ${wrapWord}` },
    recommendation: { key: 'A', why: `Because ${wrapWord}`, confidence: 'high', flip: `Flip ${wrapWord}` },
    options: ['A', 'B'].map((key) => ({
      key,
      label: `Option ${key} ${wrapWord}`,
      gets: `Gets ${key} ${wrapWord}`,
      costs: `Costs ${key} ${wrapWord}`,
      media: [],
      sections: [],
    })),
    evidence: [],
    sections: [],
    notes: [],
    replies: [],
    oldAnswer: null,
    whatChanged: null,
  };
}

function wrapView() {
  const view = fixture('status-view');
  const seed = view.cards.open[0];
  const objection = wrapCard(seed, 'vm.fixture--WrapObjection', 'objection', 'Objection');
  const question = wrapCard(seed, 'vm.fixture--WrapQuestion', 'question', 'Question');
  const boundary = { ...wrapCard(seed, 'vm.fixture--WrapBoundary', 'question', 'Boundary'), title: boundaryTitle };
  view.cards.open = [objection, question, boundary];
  view.cards.batches = [{ id: wrapBatch, label: `Batch ${wrapWord}`, cardIds: [objection.id, question.id, boundary.id] }];
  const answered = view.cards.answered[0];
  const answeredCard = wrapCard(seed, 'vm.fixture--WrapAnswered', 'question', 'Answered');
  view.cards.answered = [{
    ...answered,
    card: answeredCard,
    answer: { ...answered.answer, choice: ['A'], note: `Answer note ${wrapWord}` },
  }];
  const pin = fixture('status-c2-pins').pinned.updates.find(({ id }) => id === 'c2-readme');
  pin.reported.writer = wrapWriter;
  pin.cardTitle = objection.title;
  view.pinned = { ...view.pinned, updates: [pin] };
  return { view, objection, question };
}

async function scanContainers(t, selector, label, scan) {
  const roots = t.page.locator(`${selector}:visible`);
  await roots.first().waitFor({ timeout: 8000 });
  const count = await roots.count();
  for (let i = 0; i < count; i += 1) {
    const part = await roots.nth(i).evaluate((root) => {
      const bounds = root.getBoundingClientRect();
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const offenders = [];
      const widthOffenders = [];
      let offenderCount = 0;
      let textNodes = 0;
      if (root.scrollWidth > root.clientWidth + 1) widthOffenders.push(`container scrollWidth ${root.scrollWidth} exceeds clientWidth ${root.clientWidth}`);
      if (document.documentElement.scrollWidth > innerWidth + 1) widthOffenders.push(`page scrollWidth ${document.documentElement.scrollWidth} exceeds viewport ${innerWidth}`);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const parent = node.parentElement;
        if (!node.nodeValue.trim() || !parent || parent.closest('script,style,textarea,template')) continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        const rects = [...range.getClientRects()].filter((rect) => rect.width > 0 || rect.height > 0);
        if (rects.length === 0) continue;
        textNodes += 1;
        const outside = rects.find((rect) => rect.left < bounds.left - 1 || rect.right > bounds.right + 1);
        if (!outside) continue;
        offenderCount += 1;
        if (offenders.length < 30) {
          const classes = typeof parent.className === 'string' ? parent.className.trim().split(/\s+/).filter(Boolean).slice(0, 3).join('.') : '';
          offenders.push({
            text: node.nodeValue.trim().replace(/\s+/g, ' ').slice(0, 100),
            at: `${parent.tagName.toLowerCase()}${classes ? '.' + classes : ''}`,
            left: Math.round(outside.left * 10) / 10,
            right: Math.round(outside.right * 10) / 10,
            containerLeft: Math.round(bounds.left * 10) / 10,
            containerRight: Math.round(bounds.right * 10) / 10,
          });
        }
      }
      return { offenders, offenderCount, textNodes, widthOffenders };
    }, null, { timeout: 8000 });
    scan.textNodes += part.textNodes;
    scan.offenderCount += part.offenderCount;
    scan.widthOffenderCount += part.widthOffenders.length;
    for (const offender of part.offenders) {
      scan.offenders.push(`${label} ${i + 1}: ${offender.at} "${offender.text}" spans ${offender.left}..${offender.right} outside ${offender.containerLeft}..${offender.containerRight}`);
    }
    for (const offender of part.widthOffenders) scan.widthOffenders.push(`${label} ${i + 1}: ${offender}`);
  }
}

async function openAllQuestions(t, width) {
  if (width < 1280) await t.page.getByRole('button', { name: 'All questions', exact: true }).click({ timeout: 8000 });
  await t.page.locator('.q-index-items:visible').first().waitFor({ timeout: 8000 });
}

async function openCardDetails(scope) {
  const details = scope.locator('details.q-answered-context');
  const count = await details.count();
  for (let i = 0; i < count; i += 1) await details.nth(i).locator('summary').click({ timeout: 8000 });
}

async function clearWrapDrafts(t) {
  await t.page.evaluate(() => {
    const key = 'aac.status.drafts.v1';
    const drafts = JSON.parse(localStorage.getItem(key) || '{}');
    for (const id of Object.keys(drafts)) if (id.startsWith('vm.fixture--Wrap')) delete drafts[id];
    localStorage.setItem(key, JSON.stringify(drafts));
  }, null, { timeout: 8000 });
}

async function scanWidth(t, width) {
  const { view, objection, question } = wrapView();
  await openCardDetailsFixture(t, view, width);
  const scan = { offenders: [], offenderCount: 0, widthOffenders: [], widthOffenderCount: 0, textNodes: 0 };

  await openAllQuestions(t, width);
  await scanContainers(t, '.q-index-items', 'All questions', scan);

  await t.page.locator('.q-index-items .q-item').filter({ hasText: objection.title }).first().click({ timeout: 8000 });
  await t.page.locator('article.q-card .q-title').filter({ hasText: objection.title }).waitFor({ timeout: 8000 });
  await scanContainers(t, 'article.q-card', 'deck objection card', scan);

  await scanContainers(t, '.c2-item.needs', 'Needs you roster', scan);
  await t.page.locator('.c2-item.needs .c2-row').first().click({ timeout: 8000 });
  const sheet = t.page.locator('.c2-sheet:visible').first();
  await sheet.getByText('Needs you', { exact: true }).waitFor({ timeout: 8000 });
  await openCardDetails(sheet);
  await scanContainers(t, '.c2-sheet', 'Needs you sheet', scan);

  const close = t.page.locator('.c2-sheet-host .sheet-close:visible');
  if (await close.count()) {
    await close.first().click({ timeout: 8000 });
    await t.page.locator('.c2-sheet-host').first().waitFor({ state: 'hidden', timeout: 8000 });
  }

  await openAllQuestions(t, width);
  await t.page.locator('.q-index-items .q-item').filter({ hasText: question.title }).first().click({ timeout: 8000 });
  await t.page.locator('article.q-card .q-title').filter({ hasText: question.title }).waitFor({ timeout: 8000 });
  const option = t.page.locator('article.q-card .opt').first();
  if ((await option.getAttribute('data-checked')) !== '1') await option.locator('.opt-pick').click({ timeout: 8000 });
  await scanContainers(t, 'article.q-card', 'deck question card', scan);

  await t.page.locator('.q-deck-nav button.primary').click({ timeout: 8000 });
  await t.page.locator('.review:visible').waitFor({ timeout: 8000 });
  await scanContainers(t, '.review', 'Review', scan);

  await t.page.getByRole('button', { name: /^Answered \(1\)$/ }).click({ timeout: 8000 });
  const history = t.page.locator('.sec-questions > ul.answered');
  await history.waitFor({ timeout: 8000 });
  await openCardDetails(history);
  await scanContainers(t, '.sec-questions > ul.answered', 'answered history', scan);
  return scan;
}

export const tests = {
  async 'status card details: every card text fragment fits its container'(t) {
    const scans = [];
    try {
      for (const width of [390, 1440]) scans.push({ width, ...(await scanWidth(t, width)) });
    } finally {
      await clearWrapDrafts(t);
    }
    const offenders = scans.flatMap(({ width, offenders }) => offenders.map((line) => `${width} px ${line}`));
    const widthOffenders = scans.flatMap(({ width, widthOffenders: lines }) => lines.map((line) => `${width} px ${line}`));
    const offenderCount = scans.reduce((sum, scan) => sum + scan.offenderCount, 0);
    const widthOffenderCount = scans.reduce((sum, scan) => sum + scan.widthOffenderCount, 0);
    const textNodes = scans.reduce((sum, scan) => sum + scan.textNodes, 0);
    const detail = `${offenderCount} offending fragments and ${widthOffenderCount} horizontal width overflows in ${textNodes} text nodes\n${[...offenders, ...widthOffenders].slice(0, 30).join('\n')}`;
    await t.check('every card text fragment fits its card container at 390 px and 1440 px', offenderCount === 0 && widthOffenderCount === 0 && textNodes > 0, detail);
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
    await checkDetails(t, history.locator('li').filter({ hasText: words.title }).locator('details.q-answered-context'), 'answered history');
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
    await checkDetails(t, sheet.locator('details.q-answered-context'), 'pinned Needs you sheet');
  },
};
