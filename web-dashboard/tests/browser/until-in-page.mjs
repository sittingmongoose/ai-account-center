export async function untilInPage(t, name, predicate, arg, { timeout = 10000, hard = false, ...opts } = {}) {
  const outcome = await t.root.evaluate(
    async ({ source, value, limit }) => {
      const condition = new Function(`return (${source})`)();
      const met = (seen) => (seen !== null && typeof seen === 'object' ? seen.met === true : !!seen);
      const deadline = Date.now() + limit;
      const outOfTime = new Promise((resolve) => {
        setTimeout(resolve, limit, { met: false, error: 'the condition did not answer' });
      });
      let last;
      for (;;) {
        try {
          last = await Promise.race([condition(value), outOfTime]);
        } catch (error) {
          last = { met: false, error: String(error?.message ?? error) };
        }
        if (met(last)) return { met: true, last };
        await new Promise((resolve) => {
          const timer = setTimeout(resolve, 100);
          if (typeof requestAnimationFrame === 'function') requestAnimationFrame(() => { clearTimeout(timer); resolve(); });
        });
        if (Date.now() >= deadline) return { met: false, last };
      }
    },
    { source: predicate.toString(), value: arg ?? null, limit: timeout }
  );
  const seen = outcome.last === undefined ? 'undefined' : JSON.stringify(outcome.last);
  return t.record(name, outcome.met, `not met within ${timeout} ms; last value: ${seen}`, { ...opts, hard });
}
