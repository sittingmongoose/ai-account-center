import { catalog, configurations } from './catalog.mjs';
import { runtimeSwitches, withK5Settings } from '../../../web-dashboard/hologram/k5.js';

function* settings(names, values = {}, index = 0) {
  if (index === names.length) {
    yield values;
    return;
  }
  const name = names[index];
  yield* settings(names, { ...values, [name]: true }, index + 1);
  yield* settings(names, { ...values, [name]: false }, index + 1);
}

export function surveySwitches(survey, collect) {
  const read = new Set();
  let names = [];
  do {
    names = [...read].sort();
    for (const values of settings(names)) {
      const scope = new Proxy(values, {
        get(target, name) {
          if (!runtimeSwitches.includes(name)) read.add(name);
          return target[name];
        },
      });
      collect(withK5Settings(scope, survey), values);
    }
  } while (read.size !== names.length);
}

export function catalogEvery() {
  const found = new Map();
  surveySwitches(catalog, programs => {
    for (const program of programs) {
      const previous = found.get(program.key);
      if (previous && JSON.stringify(previous) !== JSON.stringify(program)) throw Error('Metal program collision ' + program.key);
      found.set(program.key, program);
    }
  });
  return [...found.values()].sort((a, b) => a.key < b.key ? -1 : 1);
}

export function stylesEvery(layouts) {
  const styles = new Set();
  surveySwitches(() => configurations(layouts), found => {
    for (const style of found) styles.add(JSON.stringify(style));
  });
  return [...styles].sort().map(value => JSON.parse(value));
}
