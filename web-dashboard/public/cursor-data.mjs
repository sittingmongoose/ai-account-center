// Cursor's reported plan codes distinguish the X subscriptions from the legacy Cursor plans.
// Display names do not supply quota limits, periods or resets; those come from the usage windows.
// The code/name pairs are the canonical table's (config/tables/cursor-plans.json), read from the
// runtime through the page seam, so the words are not carried here.
import { pageTable } from './page-tables.mjs';

const codes = rows => Object.fromEntries(rows.map(({ code, label }) => [code, label]));
let plans;
/** Read in a function, memoised: a page module's body runs before the wasm instance is bound. */
function cursorPlans() {
  if (!plans) {
    const table = pageTable('cursorPlansJson');
    plans = { x: codes(table.xPlans), legacy: codes(table.legacyPlans) };
  }
  return plans;
}

export function cursorPlanLabel(plan) {
  const table = cursorPlans();
  return Object.hasOwn(table.x, plan)
    ? table.x[plan]
    : Object.hasOwn(table.legacy, plan)
      ? table.legacy[plan]
      : plan || '';
}

export function cursorPlanNote(account) {
  if (account?.provider !== 'cursor' || !Object.hasOwn(cursorPlans().x, account.plan)) return '';
  const pool = (Array.isArray(account.windows) ? account.windows : []).find(
    (window) =>
      typeof window?.key === 'string' &&
      window.key.startsWith('grok-shared-') &&
      window.kind !== 'spend' &&
      window.kind !== 'balance'
  );
  const cadence = pool?.windowMinutes === 10080 ? 'Weekly ' : '';
  const models = account.plan === 'plus' ? 'Grok' : 'Grok and Composer';
  const topUps = account.plan === 'plus' ? '' : ' Other models use separately purchased top-ups.';
  return `${cadence}${models} usage is shared across Cursor, Grok and X.${topUps}`;
}
