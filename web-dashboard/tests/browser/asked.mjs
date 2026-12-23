export async function notRun(t, argument) {
  await t.record('asked for', true, '', { notice: true, note: `Not run. Ask for it with --set ${argument}.` });
}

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
