const skipped = (t, name, why) => t.record(name, true, '', { notice: true, note: 'Not run. ' + why });

export const notRun = (t, argument) => skipped(t, 'asked for', `Ask for it with --set ${argument}.`);
export const notPossible = (t, missing) => skipped(t, 'possible here', missing);

export function askedBy(key, names, standard = '') {
  return async (t, name) => {
    const wanted = String(t.args[key] || standard).split(',').filter(Boolean);
    const unknown = wanted.filter(entry => entry !== 'all' && !names.includes(entry));
    if (unknown.length) throw new Error(`--set ${key}=${unknown} names nothing here. Known: all, ${names.join(', ')}.`);
    if (wanted.includes('all') || wanted.includes(name)) return true;
    await notRun(t, `${key}=all or --set ${key}=<names>`);
    return false;
  };
}
