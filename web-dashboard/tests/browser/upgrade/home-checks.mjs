export function renderedHome(address) {
  const visible = (element) => element?.getClientRects().length > 0 && element.checkVisibility();
  const home = document.querySelector('.shell .route:not([hidden]) .home');
  if (window.__aacFrame !== true || location.pathname !== '/app/home' ||
      (address && location.pathname + location.search + location.hash !== address) ||
      !visible(home) || document.querySelector('#aac-boot,.boot-splash,.start-message') ||
      visible(document.querySelector('.signin-page')) ||
      [...home.querySelectorAll('.page-splash,.hstate.w-crit,[role="alert"]')].some(visible)) {
    return false;
  }
  const sections = home.querySelectorAll('.hrow[data-row],.hcard,.hempty');
  const empty = home.querySelector('.hstate > b');
  return [...sections].some((item) => visible(item) && item.innerText.trim().length > 0) ||
    (visible(empty) && empty.innerText.trim() === 'No accounts are reported yet.');
}

export async function checkRenderedHome(t, name, { address, timeout = 15000, hard = false } = {}) {
  let rendered;
  try {
    await t.page.waitForFunction(renderedHome, address, { timeout });
    rendered = true;
  } catch (error) {
    if (error.name !== 'TimeoutError') throw error;
    rendered = false;
  }
  const detail = rendered ? '' : await t.page.evaluate(() => ({
    path: location.pathname + location.search + location.hash,
    refusal: document.querySelector('.shell .route:not([hidden]) .home .hstate.w-crit')?.innerText.trim(),
    signIn: document.querySelector('.signin-title')?.innerText.trim(),
    startupError: document.querySelector('.start-message')?.innerText.trim(),
  }));
  return t.check(name, rendered, JSON.stringify(detail), { hard });
}

export const offlineSignIn = (page, timeout = 15000) => page.waitForFunction(() => {
  const signIn = document.querySelector('.signin-page');
  return window.__aacFrame === true && !!signIn?.getClientRects().length &&
    !document.querySelector('#aac-boot,.boot-splash,.start-message') &&
    signIn.querySelector('.signin-title')?.innerText.trim() === 'Sign in' &&
    [...signIn.querySelectorAll('.signin-banner')].some((banner) =>
      banner.getClientRects().length > 0 && banner.innerText.includes("Can't reach the dashboard"));
}, null, { timeout });
