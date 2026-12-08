import { readFileSync } from 'node:fs';

const OWNERS = {
  pageActionsJson: 'web-dashboard/leptos/src/page_actions.rs',
  antigravityColumnsJson: 'config/tables/antigravity-columns.json',
  cursorPlansJson: 'config/tables/cursor-plans.json',
  modelRatesJson: 'crates/aac-views/src/pricing/data.json',
};

export function installWasmSeam(extra = {}) {
  const exports = {
    pageActionsJson: () =>
      JSON.stringify(
        [...read(OWNERS.pageActionsJson)
          .split('FRAME_COMMANDS')[0]
          .matchAll(/^\s{4}"([a-z0-9-]+)",?$/gm)].map((m) => m[1])
      ),
    frameCommandsJson: () =>
      JSON.stringify(
        [
          ...(read(OWNERS.pageActionsJson).match(/FRAME_COMMANDS: &\[&str\] = &\[([^\]]+)\]/) ?? [])[1]
            .matchAll(/"([a-z0-9-]+)"/g),
        ].map((m) => m[1])
      ),
    hostLabels: () => {
      const registry = JSON.parse(read('web-dashboard/public/computers.json'));
      return Object.fromEntries(
        Object.entries(registry)
          .map(([id, row]) => [id, row.label])
          .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      );
    },
    chromeView: (dataJson, ctxJson, refreshing) => {
      const data = JSON.parse(dataJson || 'null');
      let ctx = {};
      try { ctx = JSON.parse(ctxJson || '{}'); } catch {}
      const accounts = Array.isArray(data?.accounts) ? data.accounts : null;
      if (refreshing === true) {
        return JSON.stringify({ statusLead: 'Refreshing', statusStrong: accounts ? `${accounts.length} accounts` : '',
          statusMore: '', statusTip: 'Asking every provider for fresh readings', refreshing: true,
          username: ctx.username ?? '', host: ctx.host ?? '' });
      }
      const settings = data?.settings ?? {};
      const listed = (list, value) => Array.isArray(list) && list.includes(value);
      const shown = (a) => a?.hidden !== true && !listed(settings.hiddenAccountIds, a?.id) && !listed(settings.hiddenProviders, a?.provider);
      const cached = (accounts ?? []).some((a) => shown(a) && a?.status === 'cached');
      const updated = typeof data?.updatedAt === 'string' && Number.isFinite(Date.parse(data.updatedAt)) ? Date.parse(data.updatedAt) : null;
      const base = { refreshing: false, username: ctx.username ?? '', host: ctx.host ?? '' };
      if (updated === null) return JSON.stringify({ statusLead: 'Account data unavailable', statusStrong: '', statusMore: '', statusTip: '', ...base });
      const ms = Math.max(0, (ctx.now ?? Date.now()) - updated);
      const m = Math.floor(ms / 60000), h = Math.floor(m / 60), d = Math.floor(h / 24);
      const ago = d >= 1 ? `${d}d ${h % 24}h` : h >= 1 ? `${h}h ${m % 60}m` : `${Math.max(1, m)}m`;
      const strong = ms < 10_000 ? 'just now' : `${ago} ago`;
      const more = cached ? 'cached readings' : 'live';
      const seconds = ctx.intervalSeconds ?? 60;
      const every = seconds < 60 ? `${seconds} s` : seconds % 60 === 0 ? `${seconds / 60} min` : `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
      const when = new Intl.DateTimeFormat('en-US', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }).format(new Date(updated));
      return JSON.stringify({ statusLead: 'Updated', statusStrong: strong, statusMore: more,
        statusTip: `Last refresh ${when} · ${more} · every ${every}`, ...base });
    },
    labelAt: (value, prefix, zone) => {
      if (typeof value !== 'string' || !value) return '';
      const at = new Date(value);
      if (!Number.isFinite(at.getTime())) return '';
      const options = { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZone: zone };
      if (prefix === 'Resets') options.timeZoneName = 'short';
      return `${prefix} ${new Intl.DateTimeFormat('en-US', options).format(at)}`;
    },
    homeContext: (json, module) => {
      if (!module || typeof module !== 'object') return '';
      let input = {};
      try { input = JSON.parse(json || '{}'); } catch { return ''; }
      const timeZone = module.getDisplayTimeZone();
      return JSON.stringify({
        now: input.now, timeZone, platform: input.platform, intervalSeconds: input.intervalSeconds,
        username: input.username, host: input.host,
        formatProbe: module.homeFormatProbe(), zone: module.homeZoneFacts(timeZone, input.now),
      });
    },
    ...Object.fromEntries(Object.entries(OWNERS).filter(([name]) => name !== 'pageActionsJson').map(([name, path]) => [name, () => read(path)])),
    ...extra,
  };
  const seam = { exports, ready: Promise.resolve({ exports }) };
  globalThis.aacWasm = Object.freeze(seam);
  return seam;
}

export function removeWasmSeam() {
  delete globalThis.aacWasm;
}

function read(path) {
  return readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
}
