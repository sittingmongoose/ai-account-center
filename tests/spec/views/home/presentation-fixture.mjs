// The Home subset of the retired rustReadInput recorder. Bun supplies independent
// engine facts for new fixtures. Existing parity cases retain their recorded facts.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

function presentation({ ctx, dashboard, profiles, antigravity }) {
  const times = new Set();
  const epochs = {};
  function visit(value) {
    if (typeof value === 'string' && /^\d{4}-\d{2}-\d{2}T/.test(value)) {
      const ms = Date.parse(value);
      if (Number.isFinite(ms)) {
        epochs[value] = ms;
        times.add(ms);
      }
    } else if (Number.isSafeInteger(value) && value >= 100_000_000_000 && value <= 8_640_000_000_000_000) {
      times.add(value);
    } else if (value && typeof value === 'object') {
      Object.values(value).forEach(visit);
    }
  }
  visit({ ctx, dashboard, profiles, antigravity });

  const dateFormat = (options) => {
    try {
      return new Intl.DateTimeFormat('en-US', { timeZone: ctx.timeZone, ...options });
    } catch {
      return new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', ...options });
    }
  };
  const clock = dateFormat({ hour: 'numeric', minute: '2-digit' });
  const day = dateFormat({ month: 'short', day: 'numeric' });
  const cleanSpace = (text) => text.replace(/[\u202f\u00a0]/g, ' ');
  const dates = Object.fromEntries([...times].map((ms) => [String(ms), {
    iso: new Date(ms).toISOString(),
    clock: cleanSpace(clock.format(ms)),
    day: cleanSpace(day.format(ms)),
  }]));

  const accounts = Array.isArray(dashboard?.accounts) ? dashboard.accounts : [];
  const signIns = Array.isArray(dashboard?.claudeSignIns?.signIns) ? dashboard.claudeSignIns.signIns : [];
  const words = new Set([
    ...accounts.map((account) => typeof account?.id === 'string' ? account.id : ''),
    ...signIns.map((row) => String(row?.profile)),
  ]);
  const ordered = [...words].sort((a, b) => a.localeCompare(b));
  let rank = 0;
  const order = Object.fromEntries(ordered.map((word, index) => {
    if (index > 0 && ordered[index - 1].localeCompare(word) !== 0) rank++;
    return [word, rank];
  }));
  return { dates, epochs, order };
}

/** Record independent envelope facts for fixtures with no pinned presentation. */
export function presentations(inputs) {
  const run = spawnSync('bun', [fileURLToPath(import.meta.url)], {
    encoding: 'utf8',
    input: JSON.stringify(inputs),
    maxBuffer: 32 * 1024 * 1024,
  });
  if (run.error) throw run.error;
  if (run.status !== 0) throw new Error(`Home presentation recorder failed: ${run.stderr}`);
  const facts = JSON.parse(run.stdout);
  if (!Array.isArray(facts) || facts.length !== inputs.length) {
    throw new Error(`Expected ${inputs.length} Home presentations from the recorder`);
  }
  return facts;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.env.TZ = 'UTC';
  const inputs = JSON.parse(readFileSync(0, 'utf8'));
  process.stdout.write(JSON.stringify(inputs.map(presentation)));
}
