import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = name => readFileSync(new URL('../../ios-app/AAC/' + name, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
const dashboard = read('Dashboard.swift');
const lines = text => text.split('\n').map(line => line.trim());
const body = opening => {
  const start = dashboard.indexOf(opening);
  return start < 0 ? '' : dashboard.slice(start, dashboard.indexOf('\n    }\n', start));
};
const windows = body('private func openWindow(');

test('a script gets its new window from the same place as a link', () => {
  const asks = /openWindow\(url, askedBy: action\.sourceFrame\)/;
  assert.match(body('func webView(_ webView: WKWebView, createWebViewWith configuration'), asks, 'window.open reaches nobody');
  assert.match(body('func webView(_ webView: WKWebView, decidePolicyFor action'), asks);
  assert.deepEqual(lines(dashboard).filter(line => /prompt = \.external/.test(line)), ['case .browser: prompt = .external(url)']);
  assert.match(windows, /guard trusted, source\.isMainFrame, source\.webView === browser, prompt == nil/);
});

test('an address of the dashboard opens inside the app, signed in, without the native part and with a way back', () => {
  const app = read('AccountCenterApp.swift');
  assert.match(windows, /case \.dashboard: window = DashboardWindow\(address: url\)/, 'the file goes to a browser without the session');
  assert.match(windows, /window == nil else \{ return \}/);
  assert.match(app, /\.fullScreenCover\(item: \$dashboard\.window\) \{ window in\n +DashboardView\(origin: dashboard\.origin, opened: window, cameraAllowed: \.constant\(false\)\) \{ dashboard\.window = nil \}\n/);
  assert.match(app, /private var wayOut: String \{ isWindow \? "Close" : "Change address" \}/);
  assert.match(app, /private var showsBar: Bool \{ \(isWindow \|\| /);
  assert.deepEqual(lines(dashboard).filter(line => line.includes('websiteDataStore')), ['configuration.websiteDataStore = DashboardData.store(for: origin)']);
  assert.deepEqual(lines(dashboard).filter(line => line.includes('.userContentController.add(')), ['if opened == nil { configuration.userContentController.add(self, name: Self.handler) }']);
  assert.match(dashboard, /DashboardSurface\(browser: view, showsScenes: opened == nil\)/);
});

test('an unencrypted link is offered to the browser like any other', () => {
  assert.match(read('DashboardOrigin.swift'), /let isWeb = \["https", "http"\]\.contains\(url\.scheme\?\.lowercased\(\)\)/, 'an http link is refused');
  assert.match(windows, /case \.nowhere: prompt = \.notice\(/);
});

test('the reason the app gives for a refused address stays on the screen', () => {
  const failed = body('private func navigationFailed(');
  assert.ok(failed.indexOf('guard failure == nil') >= 0, 'WebKit\'s "Frame load interrupted" replaces the reason');
  assert.ok(failed.indexOf('guard failure == nil') < failed.indexOf('fail(error.localizedDescription)'));
  assert.match(body('func webView(_ webView: WKWebView, didStartProvisionalNavigation'), /failure = nil/);
  assert.match(body('func reload()'), /failure = nil/);
});

test('the screen stays awake exactly as long as the camera steers the scene', () => {
  const awake = lines(dashboard).filter(line => line.includes('isIdleTimerDisabled'));
  assert.match(dashboard, /@Published private\(set\) var cameraOn = false \{\n +didSet \{/, 'nothing keeps the screen awake');
  assert.deepEqual(awake, ['didSet { if cameraOn != oldValue { UIApplication.shared.isIdleTimerDisabled = cameraOn } }'],
    'a file window that closes lets the screen sleep while the page tracks');
  assert.deepEqual(lines(dashboard).filter(line => /\bcameraOn = (true|false)$/.test(line)), ['cameraOn = false', 'cameraOn = true']);
  assert.match(body('private func startIfReady('), /cameraOn = true/);
  assert.match(body('private func end('), /cameraOn = false/);
});
