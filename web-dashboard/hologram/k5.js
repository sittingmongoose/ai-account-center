const prefix = 'LANDSCAPE_K5_';
export const runtimeSwitches = Object.freeze(['PCMREUSE', 'WEBCACHE', 'VISIONCTX', 'STORMCOLUMNS', 'HANDREGION']);
const names = new Set([...runtimeSwitches, 'COVEBED', 'COVESEA']);

function webSettings() {
  const query = typeof location === 'undefined' ? null : new URLSearchParams(location.search);
  return Object.fromEntries([...names].map(name => [name, query?.get(prefix + name) === '1']));
}

function launchSettings(input) {
  if (input === undefined) return Object.freeze(webSettings());
  if (input === null || typeof input !== 'object' || Array.isArray(input) ||
      !Object.entries(input).every(([name, value]) => /^[A-Z0-9_]+$/.test(name) && typeof value === 'boolean')) {
    throw Error('Invalid K5 launch snapshot: expected short names and boolean values');
  }
  return Object.isFrozen(input) ? input : Object.freeze({ ...input });
}

const launch = launchSettings(globalThis.__aacK5);
let override;

export function k5Enabled(name) {
  if (!names.has(name)) return false;
  const value = (override ?? launch)[name];
  if (value !== undefined && typeof value !== 'boolean') throw Error('Invalid K5 switch value for ' + name);
  return value === true;
}

export function withK5Settings(values, run) {
  const previous = override;
  override = values;
  try {
    return run();
  } finally {
    override = previous;
  }
}

export function publishWebK5() {
  globalThis.__aacK5 = launch;
}
