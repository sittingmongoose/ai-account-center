import fs from 'node:fs';
import path from 'node:path';

const cardsPath = '/api/status/cards';
const id = 'vm.pm-fo-lead--CTX1';
const about = 'Chart labels in the usage history';
const consequence = 'The shorter chart stays out of the next release.';
const longWord = 'oneLongLabel'.repeat(24);

export const tests = {
  async 'status card context: phone deck and read-only tray use the packed native view'(t) {
    const dir = path.join(t.state.reports, 'v1', 'writers', 'vm.pm-fo-lead', 'cards');
    const original = JSON.parse(fs.readFileSync(path.join(dir, 'vm.pm-fo-lead--Q3.json'), 'utf8'));
    const example = {
      ...original,
      id, label: 'CTX1', askedBy: 'vm.pm-fo-lead',
      title: longWord.slice(0, 96) + ' chart label?',
      about, now: 'A label hides the newest point.',
      blocks: 'The phone layout review',
      neededBy: { at: '2026-12-20T15:00:00Z', ifNoAnswer: consequence },
      reversible: { yes: true, how: 'Move the label back.' },
      options: [
        { key: 'A', label: 'Under the chart', gets: 'Uncovered readings', costs: longWord },
        { key: 'B', label: 'Inside the chart', gets: 'More vertical space', costs: 'A crowded chart' },
      ],
      recommendation: { key: 'A', why: 'The number stays visible.', confidence: 'high' },
      sections: [], batch: null, urgency: 'now',
    };
    const temporary = path.join(dir, 'card-context.tmp');
    try {
      fs.writeFileSync(temporary, JSON.stringify(example), { flag: 'wx' });
      fs.renameSync(temporary, path.join(dir, `${id}.json`));
    } finally {
      fs.rmSync(temporary, { force: true });
    }
    await t.viewport(390, 844);
    await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
    await t.app.open({ page: 'status' });
    const read = await t.page.evaluate(async ({ cardsPath, id }) => {
      const response = await fetch(cardsPath, { signal: AbortSignal.timeout(12000) });
      return { status: response.status, card: (await response.json()).cards?.find((card) => card.id === id) };
    }, { cardsPath, id });
    await t.check('native read-only tray endpoint serves this card', read.status === 200 && !!read.card, `HTTP ${read.status}`, { hard: true });
    const context = Object.fromEntries(read.card.context.map((row) => [row.label, row.text]));
    await t.check('tray includes project, stream, asker, computer and work', context.Project === 'Puppet Master' &&
      context.Stream === 'PM7 follow-ups' && context['Asked by'] === 'Pm fo lead' && !!context.Computer && context.About === about);
    await t.check('tray consequences and undo are distinct', context['If unanswered'] === consequence &&
      context['Waiting on this'] === 'The phone layout review' && !!context['Needed by'] &&
      context['Can be undone'] === 'Yes — Move the label back.');
    await t.check('tray includes gains, costs and named recommendation without signing fields',
      read.card.options[0].fields[0].text === 'Uncovered readings' && read.card.options[0].fields[1].text === longWord &&
      read.card.recommendation.title === 'Under the chart' && !('cardSha256' in read.card) && !('seq' in read.card));

    const list = t.page.locator('.q-list-phone');
    await t.page.getByRole('button', { name: 'All questions', exact: true }).click({ timeout: 15000 });
    await list.getByRole('searchbox').fill('CTX1', { timeout: 8000 });
    await list.locator('[data-label="CTX1"]').click({ timeout: 8000 });
    const deck = t.page.locator('article.q-card');
    await deck.getByText(about, { exact: true }).waitFor({ timeout: 8000 });
    const layout = await deck.evaluate((card) => {
      const body = card.innerText;
      const right = card.getBoundingClientRect().right;
      const left = card.getBoundingClientRect().left;
      const checks = [...card.querySelectorAll('.q-title, .q-facts dd, .opt-gc dd')];
      const fragments = checks.flatMap((el) => {
        const range = document.createRange();
        range.selectNodeContents(el);
        return Array.from(range.getClientRects());
      });
      return {
        body,
        fits: fragments.length > 0 && fragments.every((rect) => rect.right <= right + 1 && rect.left >= left - 1),
        pageFits: document.documentElement.scrollWidth <= innerWidth + 1,
      };
    });
    await t.check('phone deck shows plain identity and what happens before options',
      ['Puppet Master', 'PM7 follow-ups', 'Pm fo lead', context.Computer, about, consequence].every((part) =>
        layout.body.includes(part) && layout.body.indexOf(part) < layout.body.indexOf('Under the chart'))
      && !layout.body.includes(original.writer));
    await t.check('phone wraps long headings and option text without sideways scrolling', layout.fits && layout.pageFits);
    await t.check('phone deck retains the decision facts and recommendation',
      ['The phone layout review', 'Needed by', 'Yes — Move the label back.', 'Recommended — Under the chart.', 'Uncovered readings', longWord]
        .every((part) => layout.body.includes(part)));
  },
};
