import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { offlinePage } from './fixtures/sw-runtime.mjs';

const publicDir = new URL('../public/', import.meta.url);
const read = (name) => readFileSync(new URL(name, publicDir), 'utf8');
const frame = () => readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');

test('the frame page paints the cover colour of each scheme first; the frame follows the chosen theme', () => {
  const html = frame();
  // One meta per scheme, with the cover colours lib.rs holds; sync_theme_color points both at the chosen
  // theme's colour once it is known (an explicit Light or Dark wins over the scheme).
  assert.match(html, /<meta name="theme-color" content="#ECF0F3" media="\(prefers-color-scheme: light\)" \/>/);
  assert.match(html, /<meta name="theme-color" content="#0C1217" media="\(prefers-color-scheme: dark\)" \/>/);
  const lib = readFileSync(new URL('../leptos/src/lib.rs', import.meta.url), 'utf8');
  assert.match(lib, /const THEME_COLOR_LIGHT: &str = "#ECF0F3";/);
  assert.match(lib, /const THEME_COLOR_DARK: &str = "#0C1217";/);
});

test('the service-worker offline page follows the OS theme', () => {
  const sw = offlinePage();
  assert.match(
    sw,
    /<meta name="theme-color" media="\(prefers-color-scheme: light\)" content="#ECF0F3">/
  );
  assert.match(
    sw,
    /<meta name="theme-color" media="\(prefers-color-scheme: dark\)" content="#0C1217">/
  );
  assert.doesNotMatch(sw, /<meta name="theme-color" content="/);
});

test('the frame page opts into the measured standalone status-strip viewport', () => {
  const html = frame();
  assert.match(
    html,
    /<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent" \/>/
  );
  assert.doesNotMatch(html, /name="apple-mobile-web-app-status-bar-style" content="default"/);
});

test('the frame page, the start page now, names the Home Screen icon as the classic page did', () => {
  const html = frame();
  assert.match(html, /<link rel="apple-touch-icon" sizes="180x180" href="\/icons\/apple-touch-icon-180-v2.png" \/>/);
  assert.match(html, /<link rel="apple-touch-icon" href="\/icons\/apple-touch-icon-180-v2.png" \/>/);
  assert.ok(readFileSync(new URL('icons/apple-touch-icon-180-v2.png', publicDir)).length > 0);
});
