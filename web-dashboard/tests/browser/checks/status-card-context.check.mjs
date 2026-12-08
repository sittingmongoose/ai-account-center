const id = 'vm.pm-fo-lead--Q3';
const about = 'Chart labels in the usage history';
const consequence = 'The shorter chart stays out of the next release.';
const longWord = 'oneLongLabel'.repeat(24);
const option = 'Keep the label inside the plot';
const gets = 'The label moves left when it would cover a point.';
const fixtureCost = 'Can still feel crowded on a phone.';

export const tests = {
  async 'status card context: phone deck uses the packed native view'(t) {
    await t.viewport(390, 844);
    await t.app.stub('/api/accounts/registry', { schemaVersion: 1, accounts: [] });
    let servedCost;
    await t.page.route((url) => new URL(url).pathname === '/api/status', async (route) => {
      const packet = await route.fetch({ timeout: 12000 });
      const view = await packet.json();
      const card = view.cards?.open?.find((item) => item.id === id);
      servedCost = card?.options?.[0]?.costs;
      if (card) {
        card.title = longWord.slice(0, 96) + ' chart label?';
        card.options[0].costs = longWord;
      }
      await route.fulfill({ response: packet, json: view });
    });
    await t.app.open({ page: 'status' });
    const statusCard = await t.page.evaluate(async (id) => {
      const response = await fetch('/api/status', { signal: AbortSignal.timeout(12000), cache: 'no-store' });
      if (!response.ok) throw new Error(`/api/status answered HTTP ${response.status}`);
      return (await response.json()).cards?.open?.find((card) => card.id === id);
    }, id);
    await t.check('native Status view serves the seeded card', !!statusCard, '', { hard: true });
    await t.check('Status includes project, stream, asker, computer and work', statusCard.projectName === 'Puppet Master' &&
      statusCard.streamName === 'PM7 follow-ups' && statusCard.agentName === 'pm-fo-lead' && !!statusCard.computerName && statusCard.about === about);
    await t.check('Status consequences and undo are distinct', statusCard.neededBy?.ifNoAnswer === consequence &&
      statusCard.blocks === 'FO-33 landing (group 4)' && !!statusCard.neededBy?.at &&
      statusCard.reversible?.yes === true && statusCard.reversible?.how === 'Move the label back.');
    await t.check('Status serves the fixture cost before the wrap case replaces it', servedCost === fixtureCost, String(servedCost));
    await t.check('Status includes gains, costs and the named recommendation',
      statusCard.options[0].gets === gets && statusCard.options[0].costs === longWord &&
      statusCard.recommendation?.key === 'A');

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
      ['Puppet Master', 'PM7 follow-ups', 'pm-fo-lead', statusCard.computerName, about, consequence].every((part) =>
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
