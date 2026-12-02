// browser-check 2.0.78 URL rules match HTTP failures and transport errors alike (gap 85b2da).
// Keep the runner's navigation-cancellation handling. Only allow a URL if every
// failure at that exact URL in the check's window is the expected transport error.
export function checkRequestFailures(expectedError, paths) {
  return (t) => {
    const expectedUrls = new Set(paths.map((path) => new URL(path, t.run.baseURL).href));
    const check = t.noFailedRequests.bind(t);
    t.noFailedRequests = (name, opts = {}) => {
      const start = t.requestStart;
      const deferred = t.deferredRequests ?? [];
      // The runner calls RegExp.test with the URL, including again after it refreshes
      // request identity. Read the current events each time so a late HTTP error counts.
      // The pattern itself never matches if a runner version copies it.
      const rule = /(?!)/;
      rule.test = (url) => expectedUrls.has(url) &&
        [...deferred, ...t.run.events.failedRequests.slice(start)].every((request) =>
          request.url !== url || (request.status === undefined && request.error === expectedError)
        );
      return check(name, { ...opts, allow: [...(opts.allow ?? []), rule] });
    };
  };
}
