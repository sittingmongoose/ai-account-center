export async function untilInPage(t, name, predicate, arg, { timeout = 10000, hard = false, root = t.root, ...opts } = {}) {
  const outcome = await root.evaluate(
    async ({ source, value, limit }) => {
      const condition = new Function(`return (${source})`)();
      const met = (seen) => (seen !== null && typeof seen === 'object' ? seen.met === true : !!seen);
      const deadline = Date.now() + limit;
      const outOfTimeMark = Symbol('out of time');
      const outOfTime = new Promise((resolve) => {
        setTimeout(resolve, limit, outOfTimeMark);
      });
      let last = { met: false, error: 'the condition did not answer' };
      for (;;) {
        try {
          const answer = await Promise.race([condition(value), outOfTime]);
          if (answer === outOfTimeMark) return { met: false, last };
          last = answer;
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
