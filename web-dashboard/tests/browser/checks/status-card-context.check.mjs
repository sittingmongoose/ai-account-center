const cardsPath = '/api/status/cards';
const id = 'vm.pm-fo-lead--Q3';
const about = 'Chart labels in the usage history';
const consequence = 'The shorter chart stays out of the next release.';
const longWord = 'oneLongLabel'.repeat(24);
const option = 'Keep the label inside the plot';
const gets = 'The label moves left when it would cover a point.';

export const tests = {
  async 'status card context: phone deck and read-only tray use the packed native view'(t) {
    await t.viewport(390, 844);
    await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
    await t.page.route((url) => new URL(url).pathname === '/api/status', async (route) => {
      const packet = await route.fetch({ timeout: 12000 });
      const view = await packet.json();
      const card = view.cards?.open?.find((item) => item.id === id);
      if (card) {
        card.title = longWord.slice(0, 96) + ' chart label?';
        card.options[0].costs = longWord;
      }
      await route.fulfill({ response: packet, json: view });
    });
    await t.app.open({ page: 'status' });
    const read = await t.page.evaluate(async ({ cardsPath, id }) => {
      const response = await fetch(cardsPath, { signal: AbortSignal.timeout(12000) });
      return { status: response.status, card: (await response.json()).cards?.find((card) => card.id === id) };
    }, { cardsPath, id });
    await t.check('native read-only tray endpoint serves the seeded card', read.status === 200 && !!read.card, `HTTP ${read.status}`, { hard: true });
    const context = Object.fromEntries(read.card.context.map((row) => [row.label, row.text]));
    await t.check('tray includes project, stream, asker, computer and work', context.Project === 'Puppet Master' &&
      context.Stream === 'PM7 follow-ups' && context['Asked by'] === 'pm-fo-lead' && !!context.Computer && context.About === about);
    await t.check('tray consequences and undo are distinct', context['If unanswered'] === consequence &&
      context['Waiting on this'] === 'FO-33 landing (group 4)' && !!context['Needed by'] &&
      context['Can be undone'] === 'Yes — Move the label back.');
    await t.check('tray includes gains, costs and named recommendation without signing fields',
      read.card.options[0].fields[0].text === gets && read.card.options[0].fields[1].text === 'Can still feel crowded on a phone.' &&
      read.card.recommendation.title === option && !('cardSha256' in read.card) && !('seq' in read.card));

    const list = t.page.locator('.q-list-phone');
    await t.page.getByRole('button', { name: 'All questions', exact: true }).click({ timeout: 15000 });
    await list.getByRole('searchbox').fill('F-Q3', { timeout: 8000 });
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
        kicker: card.querySelector('.q-kicker .cap')?.textContent.trim() || '',
        fits: fragments.length > 0 && fragments.every((rect) => rect.right <= right + 1 && rect.left >= left - 1),
        pageFits: document.documentElement.scrollWidth <= innerWidth + 1,
      };
    });
    await t.check('phone deck shows plain identity and what happens before options',
      ['Puppet Master', 'PM7 follow-ups', 'pm-fo-lead', context.Computer, about, consequence].every((part) =>
        layout.body.includes(part) && layout.body.indexOf(part) < layout.body.indexOf(option))
      && !layout.body.includes('vm.pm-fo-lead'));
    await t.check('phone deck kicker uses plain project and stream names',
      layout.kicker === 'Puppet Master · PM7 follow-ups', layout.kicker);
    await t.check('phone wraps long headings and option text without sideways scrolling', layout.fits && layout.pageFits,
      JSON.stringify({ fits: layout.fits, pageFits: layout.pageFits }));
    await t.check('phone deck retains the decision facts and recommendation',
      ['FO-33 landing (group 4)', 'Needed by', 'Yes — Move the label back.', `Recommended — ${option}.`, gets, longWord]
        .every((part) => layout.body.includes(part)));
  },
};
