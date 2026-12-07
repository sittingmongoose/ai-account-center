const cardsPath = '/api/status/cards';
const query = '?unexpected=1';

export const tests = {
  async 'status tray cards: a paired tray reads through the dashboard front door'(t) {
    const credentials = { username: 'labadmin', password: 'Lab-Correct-Horse-Battery-9' };
    await t.app.signIn(credentials);
    const read = await t.page.evaluate(async ({ credentials, cardsPath, query }) => {
      const request = (url, options = {}) =>
        fetch(url, { credentials: 'omit', signal: AbortSignal.timeout(12000), ...options });
      const pair = await request('/api/auth/devices/pair', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ...credentials, deviceName: 'Fixture tray cards', platform: 'mac' }),
      });
      if (pair.status !== 201) return { pair: pair.status };
      const { token } = await pair.json();
      if (!token) return { pair: pair.status };
      const headers = { Authorization: `Bearer ${token}` };
      try {
        const get = await request(cardsPath, { headers });
        const head = await request(cardsPath, { headers, method: 'HEAD' });
        const post = await request(cardsPath, { headers, method: 'POST' });
        const anonymous = await request(cardsPath);
        const queried = await request(cardsPath + query, { headers });
        const card = get.ok ? (await get.json()).cards?.find(({ id }) => id === 'vm.pm-fo-lead--Q3') : null;
        return {
          pair: pair.status,
          get: get.status,
          card: Boolean(card),
          head: head.status,
          headBody: await head.text(),
          post: post.status,
          anonymous: anonymous.status,
          query: queried.status,
        };
      } finally {
        const revoked = await request('/api/auth/devices/me', { headers, method: 'DELETE' });
        if (revoked.status !== 204) throw new Error(`Fixture device cleanup answered ${revoked.status}`);
      }
    }, { credentials, cardsPath, query });

    await t.noConsoleErrors('console (only the expected tray refusals)', { allow: [/status of (400|401|403) .*\/api\/status\/cards\b/] });
    await t.app.provokedRequests([/\/api\/status\/cards(?:\?unexpected=1)?$/], 'POST 403, anonymous 401 and query 400');
    await t.equal('fixture tray pairs with a device token', read.pair, 201);
    await t.equal('paired device receives the open card', [read.get, read.card], [200, true]);
    await t.equal('paired HEAD is read-only and has no body', [read.head, read.headBody], [200, '']);
    await t.equal('paired POST is forbidden', read.post, 403);
    await t.equal('anonymous GET needs authentication', read.anonymous, 401);
    await t.equal('paired GET refuses a query', read.query, 400);
  },
};
