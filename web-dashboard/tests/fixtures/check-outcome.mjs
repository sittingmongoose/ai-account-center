const working = new Error('The check started its work.');

export async function attempt(run, args, page) {
  const notes = [];
  const record = async (name, ok, detail, options) => { notes.push(options); };
  const t = new Proxy({ args, record, ...page && { page, goto: async () => {} } }, {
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
  const asked = /--set (\w+)=([\w-]+)/.exec(said.note);
  return { outcome: 'says that it did not run', hint: asked && { [asked[1]]: asked[2] } };
}
