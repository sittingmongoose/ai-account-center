const working = new Error('The check started its work.');

export async function attempt(run, args) {
  const notes = [];
  const t = new Proxy({ args, record: async (name, ok, detail, options) => { notes.push(options); } }, {
    get(own, key) {
      if (key in own) return own[key];
      throw working;
    },
  });
  try {
    await run(t);
  } catch (error) {
    return { outcome: error === working ? 'measures' : error.message };
  }
  const said = notes.find(({ notice, note }) => notice && /^Not run\./.test(note));
  if (!said) return { outcome: 'ends without a word' };
  const [, key, value] = /--set (\w+)=([\w-]+)/.exec(said.note);
  return { outcome: 'says that it did not run', hint: { [key]: value } };
}
