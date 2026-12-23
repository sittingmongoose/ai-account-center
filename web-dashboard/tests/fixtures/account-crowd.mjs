const meter = (key, label, used, fullLabel = label) => ({ key, label, fullLabel, used });
const row = (provider, owner, meters, more) => ({ provider, owner, meters, status: 'Live', ...more });
const claude = (owner, five, weekly, fable) => row('Claude', owner, [
  five != null && meter('five_hour', '5-hour', five, '5-hour usage'), meter('seven_day', 'Weekly', weekly, 'Weekly usage'),
  fable != null && meter('seven_day_fable', 'Fable', fable, 'Fable weekly'),
], { plan: 'Team' });
const codex = (owner, five, weekly) => row('Codex', owner, [
  five != null && meter('five_hour', '5-hour', five, '5-hour usage'), meter('seven_day', 'Weekly', weekly, 'Weekly usage'),
], { plan: 'plus', amounts: '12 credits · 3 banked' });
const antigravity = (owner, status, ...used) => row('Antigravity', owner, [
  ['gemini-5h', 'Gemini Models · 5-hour'], ['gemini-weekly', 'Gemini Models · Weekly'],
  ['3p-5h', 'Claude and GPT models · 5-hour'], ['3p-weekly', 'Claude and GPT models · Weekly'],
].map(([key, label], i) => used[i] != null && meter(key, label, used[i])), { status });
const opencode = (owner, ...used) => row('OpenCode Go', owner,
  [['rolling', '5-hour'], ['weekly', 'Weekly'], ['monthly', 'Monthly']].map(([key, label], i) => meter(key, label, used[i])), { plan: 'Basic' });

export const crowd = [
  claude('harbor.light.room', null, 41, 38), claude('north.pier', 16, 67), claude('old.mill', null, 11, 3),
  claude('green.valley', 50, 33, 0), claude('lantern', null, 117, 26), claude('copper.kettle.works', null, 100, 100),
  codex('north.pier', null, 64), codex('old.mill', 31, 100), codex('reserve.desk.0042', 6, 14),
  antigravity('lighthouse.keeper@example.com', 'Saved login', 38.4, 91.25, 0, 47.9),
  antigravity('ferry.office@example.org', 'Selected', null, 100), antigravity('tide.table@example.net', 'Live', 3.5, 17, null, 8.75),
  row('Muse Code', 'lighthouse.keeper@example.com', [
    meter('window', '5-hour', 22, 'Current usage (5-hour)'), meter('weekly', 'Weekly', 68.5, 'Weekly limit'),
  ], { status: 'Cached', plan: 'Plus Usage' }),
  row('Muse Code', 'ferry.office@example.org', [
    meter('window', '5-hour', 0, 'Current usage (5-hour)'), meter('weekly', 'Weekly', 4.2, 'Weekly limit'),
  ], { plan: 'Plus Usage' }),
  row('Cursor', 'Cursor', [meter('plan-reported', 'Included', 36.7, 'Included usage'), meter('autoPercentUsed', 'Cursor models', 19.2)]),
  row('Kimi Code', 'Kimi Code', [], { status: 'Unavailable' }),
  ...[['blue desk', 24], ['red desk', 0]].map(([owner, used]) => row('Qwen token plan', owner, [meter('monthly', 'Monthly', used)], { plan: 'starter' })),
  ...[['blue desk', 14, 72, 5], ['red desk', 0, 100, 88]].map(([owner, five, weekly, monthly]) => row('Z.ai coding plan', owner, [
    meter('tokens-3-5.0', '5-hour', five, '5 hours · Tokens'), meter('tokens-6-1.0', 'Weekly', weekly, 'Weekly · Tokens'),
    meter('time-5-1.0', 'Monthly', monthly, 'Monthly · Requests'),
  ], { status: 'Cached', plan: 'starter' })),
  opencode('ferry go', 13, 44, 29), opencode('mill go', 0, 0, 0), opencode('harbor go', 61, 96, 82),
  row('Mistral Vibe', 'Mistral Vibe', [meter('vibe-monthly', 'Vibe monthly', 52.3)], { plan: 'Solo' }),
].map((account, i) => ({ id: 'account-' + i, ...account, meters: account.meters.filter(Boolean) }));

export const twice = accounts => [...accounts, ...accounts.map(account => ({
  ...account, id: account.id + '-b', owner: account.owner.replace(/^[^@]+/, '$&.two'),
}))];

const columns = {
  Claude: [['five', '5-hour', 'five_hour'], ['weekly', 'Weekly', 'seven_day'], ['seven_day_fable', 'Fable', 'seven_day_fable']],
  Codex: [['five', '5-hour', 'five_hour'], ['weekly', 'Weekly', 'seven_day']],
  Antigravity: [['gemini-5h', 'Gemini Models · 5-hour'], ['gemini-weekly', 'Gemini Models · Weekly'],
    ['3p-5h', 'Claude and GPT models · 5-hour'], ['3p-weekly', 'Claude and GPT models · Weekly']],
};
const reading = ({ id, status }, { key, label, fullLabel, used }) => ({
  key: id + '|' + key, label, fullLabel, hasValue: true, value: used, valueText: String(used), naText: '',
  reset: 'resets in 3h 20m', sampled: 'Mar 4, 9:15 AM · 3m ago', source: 'Verified quota · Linux · ' + (status === 'Cached' ? 'Cached' : 'Live'),
});
const blank = { key: '', label: '', hasValue: false, value: 0, valueText: '', naText: 'Not reported' };

export const homeOf = accounts => ({
  version: 3, chrome: { statusLead: 'Updated', statusStrong: 'just now', statusMore: 'cached readings', statusTip: '' },
  sections: Object.entries(columns).map(([label, list]) => ({
    id: label.toLowerCase(), label, columns: list.map(([key, name]) => ({ key, label: name })), foot: {},
    rows: accounts.filter(a => a.provider === label).map(a => ({
      id: a.id, email: a.owner, plan: a.plan, status: a.status, amountsLine: a.amounts,
      cells: list.map(([key, , source = key]) => {
        const found = a.meters.find(m => m.key === source);
        return found ? reading(a, found) : blank;
      }),
    })),
  })),
  cards: accounts.filter(a => !columns[a.provider]).map(a => ({
    id: a.id, accountId: a.id, provider: a.provider, label: a.provider, identity: a.owner, plan: a.plan, status: a.status,
    note: a.meters.length ? '' : 'Usage unavailable', meters: a.meters.map(m => reading(a, m)), amounts: [],
  })),
});

export const quotaOf = accounts => ({
  id: 'quota', label: 'Quota', kind: 'columns', unit: '%', max: Math.max(...accounts.flatMap(a => a.meters.map(m => m.used))),
  items: accounts.filter(a => a.meters.length).map(a => {
    const { used } = a.meters.reduce((most, m) => m.used > most.used ? m : most);
    return { id: 'quota-' + a.id, accountId: a.id, label: a.provider + ' · ' + a.owner, value: used, text: used + '%', state: used > 100 ? 'over' : 'measured' };
  }),
});
