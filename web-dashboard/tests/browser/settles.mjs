export async function settles(t, name, condition, arg, { page = t.page, timeout = 15000, hard = false } = {}) {
  const deadline = Date.now() + timeout;
  let settled = await page.evaluate(condition, arg);
  while (!settled && Date.now() < deadline) {
    await page.waitForTimeout(50);
    settled = await page.evaluate(condition, arg);
  }
  return t.check(name, settled, `not true within ${timeout} ms`, { hard });
}
