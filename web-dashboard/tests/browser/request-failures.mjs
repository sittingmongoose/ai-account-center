// browser-check 2.0.78 URL rules match HTTP failures and transport errors alike (gap 85b2da).
// Keep the runner's navigation-cancellation handling. A document navigation cancels whatever the
// previous one still had in flight, and the runner records that as a `net::ERR_ABORTED` failure at the
// same URL; it is not a failure of this check. Match the expected error per event, after dropping those
// cancellations, so one cancelled fetch at an allowed URL cannot veto the expected failure at another
// (TOOL-ISSUES r64-share-cancelled-probe).
const NAVIGATION_CANCELLED = 'net::ERR_ABORTED';
const cancelled = (request) => request.status === undefined && request.error === NAVIGATION_CANCELLED;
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
          request.url !== url || cancelled(request) || (request.status === undefined && request.error === expectedError)
        );
      return check(name, { ...opts, allow: [...(opts.allow ?? []), rule] });
    };
  };
}
