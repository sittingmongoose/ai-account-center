const expectedEvents = new WeakSet();

function eventRule(t, accepts) {
  const start = t.requestStart;
  const deferred = t.deferredRequests ?? [];
  const rule = /(?!)/;
  rule.test = (url) => {
    const sameUrl = [...deferred, ...t.run.events.failedRequests.slice(start)]
      .filter((event) => event.url === url);
    return sameUrl.some(accepts) && sameUrl.every((event) => event.cancelledBy || accepts(event));
  };
  return rule;
}

function allowRequestEvents(t, accepts) {
  const check = t.noFailedRequests.bind(t);
  t.noFailedRequests = (name, opts = {}) => check(name, {
    ...opts,
    allow: [...(opts.allow ?? []), eventRule(t, accepts)],
  });
}

export function checkRequestFailures(expectedError, paths) {
  return (t) => {
    const expectedUrls = new Set(paths.map((path) => new URL(path, t.run.baseURL).href));
    allowRequestEvents(t, (event) =>
      expectedUrls.has(event.url) && event.status === undefined && event.error === expectedError
    );
  };
}

export function allowRecordedRequestFailures(t) {
  allowRequestEvents(t, (event) => expectedEvents.has(event));
}

export async function recordRequestFailures(t, action, accepts, page = t.page) {
  const events = t.run.events.failedRequests;
  let index;
  const beforeRecord = () => { index = events.length; };
  const afterRecord = (request) => {
    const event = events[index];
    if (events.length === index + 1 && event.url === request.url() &&
        event.error === request.failure()?.errorText && accepts(request, event)) {
      expectedEvents.add(event);
    }
  };
  page.prependListener('requestfailed', beforeRecord);
  page.on('requestfailed', afterRecord);
  try {
    return await action();
  } finally {
    page.off('requestfailed', beforeRecord);
    page.off('requestfailed', afterRecord);
  }
}

export function checkRecordedRequestFailures(t, name, allowed = []) {
  return t.noFailedRequests(name, {
    allow: [eventRule(t, (event) => expectedEvents.has(event) || allowed.includes(event))],
  });
}
