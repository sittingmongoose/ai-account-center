// Device environment for the responsive dashboard (DESIGN-MOBILE.md 6.6).
//
// The two pure helpers the app frame still reads: frame-dashboard.mjs uses installRow and isAppleMobile
// for Settings' "Home screen app" row. The rest of this module (safe-area insets, keyboard height,
// layout viewport, theme colours) described the retired Slint canvas, whose bridge.js published them
// into its Device global; the frame reads them itself, in leptos/src/ui/device.rs (insets, chrome,
// keyboard and layout changes) and leptos/src/lib.rs (the theme-colour pair).

/** iOS or iPadOS (including iPadOS reporting as desktop Safari), never trusted for more than UI copy. */
export function isAppleMobile(ua, { standalone = false, touchPoints = 0 } = {}) {
  const agent = typeof ua === 'string' ? ua : '';
  if (/iPhone|iPad|iPod/i.test(agent)) return true;
  // iPadOS 13+ reports "Macintosh" but has touch points; iPhones never report Macintosh.
  if (/Macintosh/i.test(agent) && touchPoints > 1) return true;
  void standalone;
  return false;
}

/**
 * Which "Home screen app" row Settings shows (DESIGN-MOBILE.md 6.6): 'chromium' (Install button),
 * 'ios' (Share-menu guidance) or 'hidden' (standalone already, or no install path).
 */
export function installRow({ standalone = false, deferredPrompt = false, appleMobile = false } = {}) {
  if (standalone) return 'hidden';
  if (deferredPrompt) return 'chromium';
  if (appleMobile) return 'ios';
  return 'hidden';
}
