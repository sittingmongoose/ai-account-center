import { createHash, verify } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { untilInPage } from '../until-in-page.mjs';

const wait = 12000;
const card = 'article.q-card';
const list = '.q-list-phone';
const longLabel = 'usage-chart-labels-on-small-screens';
const cjk = '使用歷史圖表標籤'.repeat(4);
const id = (local) => `vm.card-fixture--${local}`;
const seed = (local) => fs.readFileSync(new URL(`./fixtures/${id(local)}.json`, import.meta.url));
const checksum = (bytes) => createHash('sha256').update(bytes).digest('hex');
const canonical = (value) => {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`;
  if (value !== null && typeof value === 'object') {
    return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}`;
  }
  return JSON.stringify(value);
};
const find = (cards, local) => cards.find((item) => item.id === id(local));

async function open(t) {
  await t.viewport(390, 844);
  await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
  await t.app.open({ page: 'status' });
  await t.page.locator(card).waitFor({ timeout: wait });
}

async function views(t) {
  return t.page.evaluate(async () => {
    const get = async (url) => {
      const response = await fetch(url, { signal: AbortSignal.timeout(10000), cache: 'no-store' });
      if (!response.ok) throw new Error(`${url} answered HTTP ${response.status}`);
      return response.json();
    };
    const status = await get('/api/status');
    return status.cards.open;
  });
}

async function search(t, words) {
  const phone = t.page.locator(list);
  await phone.getByRole('searchbox').fill(words, { timeout: wait });
  await phone.locator('.q-index-pages span').filter({ hasText: /^(?:1–1 of 1|No matches)$/ }).waitFor({ timeout: wait });
  return phone.locator('.q-item');
}

async function openIndex(t) {
  await t.page.getByRole('button', { name: 'All questions', exact: true }).click({ timeout: wait });
}

async function choose(t, local) {
  await openIndex(t);
  const row = await search(t, `--${local}`);
  await row.click({ timeout: wait });
  await t.page.locator(`${card} .q-label[data-card-id="${id(local)}"]`).waitFor({ timeout: wait });
}

async function checkBoundaryAnswer(t, local, control, expectedLabel) {
  const raw = seed(local);
  const doc = JSON.parse(raw);
  const hash = checksum(raw);
  await open(t);
  const read = await views(t);
  const statusCard = find(read, local);
  await t.check(`${control} still appears in the Status read route`, !!find(read, control));
  await t.equal('Status carries the full title and original answer identity', statusCard && [statusCard.title, statusCard.label, statusCard.seq, statusCard.cardSha256], [doc.title, expectedLabel, doc.seq, hash]);
  await t.check('the writer card is available to answer', statusCard?.answerable === true, '', { hard: true });
  await choose(t, local);
  await t.equal('the 390 px deck shows the trimmed display label', await t.page.locator(`${card} .q-label`).innerText({ timeout: wait }), expectedLabel);
  const heading = await t.page.locator(`${card} .q-title`).evaluate((node) => {
    const bounds = node.closest('article').getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(node);
    return {
      words: [...node.childNodes].map((child) => child.textContent).join(''),
      fits: [...range.getClientRects()].every((rect) => rect.left >= bounds.left - 1 && rect.right <= bounds.right + 1),
    };
  }, null, { timeout: wait });
  await t.check('the 390 px deck shows the full title inside the card', heading.words.includes(doc.title) && heading.fits);

  await t.page.locator(`${card} .opt-pick`).first().click({ timeout: wait });
  await t.page.locator('.q-send .primary').click({ timeout: wait });
  await t.page.locator('.review .q-send .primary').click({ timeout: wait });
  await t.page.locator('.sent .ok').filter({ hasText: /Sent 1 at/ }).waitFor({ timeout: wait });
  await untilInPage(t, 'the sent answer appears in the Status read', async (cardId) => {
    const read = async (url) => (await fetch(url, { signal: AbortSignal.timeout(10000), cache: 'no-store' })).json();
    const status = await read('/api/status');
    const answered = status.cards.answered.some((row) => row.card.id === cardId);
    const open = status.cards.open.some((row) => row.id === cardId);
    return { met: answered && !open, answered, open };
  }, id(local), { timeout: 30000, hard: true });

  const dir = path.join(t.state.reports, 'v1');
  const answerDir = path.join(dir, 'answers');
  const answers = fs.readdirSync(answerDir).filter((file) => file.endsWith('.json'))
    .map((file) => JSON.parse(fs.readFileSync(path.join(answerDir, file), 'utf8')));
  const signed = answers.find((answer) => answer.cardId === id(local));
  await t.check('the answer is published for the original card', !!signed, '', { hard: true });
  const { signature, ...original } = signed;
  const publicKey = fs.readFileSync(path.join(dir, 'keys', 'aac-answers.pub'));
  await t.equal('the signed answer binds the original bytes, sequence and choice',
    [original.cardId, original.cardSeq, original.cardSha256, original.choice], [id(local), doc.seq, hash, ['A']]);
  await t.check('the answer verifies against the fixture Ed25519 public key',
    signature.alg === 'ed25519' && verify(null, Buffer.from(canonical(original)), publicKey, Buffer.from(signature.value, 'base64')));
}

export const tests = {
  async 'writer card with the 35-unit default label is visible and signed against its original bytes'(t) {
    await checkBoundaryAnswer(t, longLabel, 'usage-chart-labels-on-short-screens', `${longLabel.slice(0, 32)}…`);
  },

  async 'writer card with a 301-unit title is visible and signed against its original bytes'(t) {
    await checkBoundaryAnswer(t, 'title-301', 'title-300', 'title-301');
  },

  async 'writer stream label without an id and plain or legacy asker names survive the Status read route'(t) {
    await open(t);
    const read = await views(t);
    await t.equal('Status carries a stream name without a stream id',
      [find(read, 'ONLYLABEL')?.stream, find(read, 'ONLYLABEL')?.streamName], [null, 'Editorial review']);
    for (const [local, expected] of [
      ['ONLYLABEL', 'Dr. Rivera'], ['stream-search', 'Release 2.1 reviewer'],
      ['legacy-canonical', 'Chart review'], ['legacy-alias', 'Chart review'], ['legacy-unknown', null],
    ]) {
      await t.equal(`Status asker for ${local}`, find(read, local)?.agentName ?? null, expected);
    }
    await choose(t, 'ONLYLABEL');
    const selected = t.page.locator(`${card}:has(.q-label[data-card-id="${id('ONLYLABEL')}"])`).filter({ visible: true });
    const streamRow = selected.locator('.q-facts > div')
      .filter({ has: t.page.locator('dt', { hasText: /^Stream$/ }) })
      .filter({ visible: true });
    const streamRows = await streamRow.count();
    const streamText = streamRows === 1 ? (await streamRow.locator('dd').innerText()).trim() : '';
    await t.check('label-only stream is present in the 390 px deck',
      streamRows === 1 && streamText === 'Editorial review',
      `${streamRows} visible Stream row(s), dd ${JSON.stringify(streamText)}`);
    await t.check('the plain name with punctuation is present in the 390 px deck',
      await t.page.locator(card).getByText('Dr. Rivera', { exact: true }).count() === 1);
  },

  async 'writer card can be found by either stream spelling at phone width'(t) {
    await open(t);
    await openIndex(t);
    for (const name of ['History charts', 'Stream619']) {
      const row = await search(t, name);
      await t.equal(`search finds the stream-search card by ${name}`,
        await row.locator('.q-label').evaluateAll((labels) => labels.map((label) => label.dataset.cardId)), [id('stream-search')]);
    }
  },

  async 'the phone index keeps the quiet warning beside an unsent choice'(t) {
    const notice = 'asked 7 days ago; thread quiet since 2026-11-30';
    await t.page.route((url) => new URL(url).pathname === '/api/status', async (route) => {
      const response = await route.fetch({ timeout: wait });
      const body = await response.json();
      const quiet = find(body.cards.open, 'stream-search');
      if (quiet) quiet.quietNotice = notice;
      await route.fulfill({ response, json: body });
    });
    await open(t);
    await openIndex(t);
    const before = await search(t, '--stream-search');
    await t.check('the quiet notice is shown before picking an option', (await before.innerText({ timeout: wait })).includes(notice));
    await before.click({ timeout: wait });
    await t.page.locator(`${card} .opt-pick`).first().click({ timeout: wait });
    await openIndex(t);
    const after = await search(t, '--stream-search');
    const words = await after.innerText({ timeout: wait });
    await t.check('the quiet notice and draft status are both shown after picking an option',
      words.includes(notice) && words.includes('answered, not sent'));
  },

  async 'a valid 32-unit Chinese label fits its own card at 390 px'(t) {
    await open(t);
    await choose(t, 'cjk-label');
    await t.page.addStyleTag({ content: '.q-title .q-label { letter-spacing: 8px; }' });
    const layout = await t.page.locator(`${card} .q-label`).evaluate((label) => {
      const bounds = label.closest('article').getBoundingClientRect();
      const rect = label.getBoundingClientRect();
      return { words: label.textContent, labelFits: rect.left >= bounds.left - 1 && rect.right <= bounds.right + 1,
        pageFits: document.documentElement.scrollWidth <= innerWidth + 1 };
    }, null, { timeout: wait });
    await t.equal('the full label remains inside its card and the page does not overflow',
      layout, { words: cjk, labelFits: true, pageFits: true });
  },
};
